//! Typed condition identities and ancestry, with a mutable Lisp property projection.
//! Symbol IDs never move. Projection graphs are strong, forwarding GC edges;
//! ancestry is derived only while no Lisp list projects it (`put` drops it).
use super::*;
#[path = "conditions_builtin.rs"]
mod builtins;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, romacs_snapshot::Snapshot)]
pub(super) struct SymbolId(u64);
impl SymbolId {
    pub(super) fn new(v: Value) -> Option<Self> {
        (v == Value::NIL || v == Value::TRUE || v.tag() == 7 && v != Value::UNBOUND)
            .then_some(Self(v.0))
    }
    pub(super) fn value(self) -> Value {
        Value(self.0)
    }
}
#[derive(Default, romacs_snapshot::Snapshot)]
pub(super) struct Entry {
    pub(super) properties: Vec<(Value, Value)>,
    ancestry: Option<Vec<SymbolId>>,
    /// A built-in condition's ancestry as declared; its message is found
    /// by the condition's name (`builtin_message`), so the entry holds no
    /// reference into the executable.
    builtin: Option<Vec<SymbolId>>,
    /// Put into since the last collection: listed in `Registry::changed`.
    changed: bool,
}
#[derive(Default, romacs_snapshot::Snapshot)]
pub(super) struct Registry {
    pub(super) entries: HashMap<SymbolId, Entry>,
    /// The conditions put into since the last collection (`put`), each
    /// once: all a minor reads of the registry, whose other values are old.
    changed: Vec<SymbolId>,
}
impl Registry {
    /// Each key and value, as they are now, of the conditions put into
    /// since the last collection.
    pub(super) fn changed_values(&self) -> impl Iterator<Item = Value> + '_ {
        self.changed.iter().filter_map(|id| self.entries.get(id))
            .flat_map(|entry| entry.properties.iter().flat_map(|&(key, value)| [key, value]))
    }
    /// A collection ended: every value put is old.
    pub(super) fn settle(&mut self) {
        for id in std::mem::take(&mut self.changed) {
            if let Some(entry) = self.entries.get_mut(&id) { entry.changed = false; }
        }
    }
    pub(super) fn visit_values(&mut self, visit: &mut impl FnMut(&mut Value)) {
        for entry in self.entries.values_mut() {
            for (key, value) in &mut entry.properties {
                visit(key);
                visit(value);
            }
        }
    }
    pub(super) fn put(&mut self, symbol: SymbolId, property: Value, value: Value) {
        let entry = self.entries.entry(symbol).or_default();
        if !std::mem::replace(&mut entry.changed, true) { self.changed.push(symbol); }
        entry.ancestry = None;
        if let Some((_, old)) = entry
            .properties
            .iter_mut()
            .find(|(key, _)| *key == property)
        {
            *old = value;
        } else {
            entry.properties.push((property, value));
        }
    }
}
pub(super) struct Fault {
    condition: &'static str,
    values: Vec<Value>,
}
impl Fault {
    fn wrong(predicate: Value, value: Value) -> Self {
        Self {
            condition: "wrong-type-argument",
            values: vec![predicate, value],
        }
    }
}
type Checked<T> = std::result::Result<T, Fault>;

/// Romacs's own built-in conditions, beside GNU's catalog (`builtins`):
/// name, ancestry and message.
const ROMACS_BUILTINS: &[(&str, &[&str], &str)] = &[
    ("not-unicode-string", &["not-unicode-string", "error"], "String is not Unicode text"),
];

/// Every built-in condition: Romacs's own, then GNU's.
fn all_builtins() -> impl Iterator<Item = &'static (&'static str, &'static [&'static str], &'static str)> {
    ROMACS_BUILTINS.iter().chain(builtins::BUILTINS)
}

/// The message of the built-in condition NAME.
fn builtin_message(name: &str) -> Option<&'static str> {
    all_builtins().find(|(builtin, _, _)| *builtin == name).map(|&(_, _, text)| text)
}

impl Vm {
    fn intern_symbol(&mut self, name: &str) -> Value {
        match name {
            "nil" => Value::NIL,
            "t" => Value::TRUE,
            _ => Value::reference(self.slot(name) + 1, 7),
        }
    }
    fn symbol_id(&mut self, v: Value) -> Checked<SymbolId> {
        SymbolId::new(v).ok_or_else(|| Fault::wrong(self.intern_symbol("symbolp"), v))
    }
    pub(super) fn initialize_conditions(&mut self) {
        self.intern_symbol("error-conditions");
        self.intern_symbol("error-message");
        for &(name, ancestors, _) in all_builtins() {
            let symbol = self.intern_symbol(name);
            let id = SymbolId::new(symbol).unwrap();
            let ancestors = ancestors
                .iter()
                .map(|name| SymbolId::new(self.intern_symbol(name)).unwrap())
                .collect::<Vec<_>>();
            let entry = self.conditions.entries.entry(id).or_default();
            entry.ancestry = Some(ancestors.clone());
            entry.builtin = Some(ancestors);
        }
    }
    fn get_property(&mut self, id: SymbolId, property: Value) -> Value {
        if let Some(value) = self.conditions.entries.get(&id).and_then(|e| {
            e.properties
                .iter()
                .find(|(key, _)| *key == property)
                .map(|(_, value)| *value)
        }) {
            return value;
        }
        let Some(ancestors) = self
            .conditions
            .entries
            .get(&id)
            .and_then(|e| e.builtin.clone())
        else {
            return Value::NIL;
        };
        let value = if property == self.intern_symbol("error-conditions") {
            self.list_value(
                &ancestors
                    .into_iter()
                    .map(SymbolId::value)
                    .collect::<Vec<_>>(),
            )
        } else if property == self.intern_symbol("error-message") {
            let Some(text) = self.symbol_name_of(id.value()).as_deref().and_then(builtin_message) else { return Value::NIL };
            self.allocate_object(data::Object::String(Box::new(data::LispString::new(text))))
        } else {
            return Value::NIL;
        };
        self.conditions.put(id, property, value);
        value
    }
    fn unobserved_condition_ancestry(&self, id: SymbolId, property: Value) -> Option<&[SymbolId]> {
        let entry = self.conditions.entries.get(&id)?;
        if entry.properties.iter().any(|(key, _)| *key == property) { return None; }
        entry.builtin.as_deref()
    }
    // Search retains this projection when a returning handler replaces its property.
    pub(super) fn signal_conditions(&mut self, condition: Value) -> Value {
        let Some(id) = SymbolId::new(condition) else { return Value::NIL; };
        let property = self.intern_symbol("error-conditions");
        if let Some(ancestry) = self.unobserved_condition_ancestry(id, property) {
            let values: Vec<_> = ancestry.iter().map(|id| id.value()).collect();
            return self.list_value(&values);
        }
        let conditions = self.get_property(id, property);
        if conditions != Value::NIL { return conditions; }
        let error = self.intern_symbol("error");
        self.list_value(&[error])
    }

    pub(super) fn publish_signal_conditions(&mut self, condition: Value, conditions: Value) {
        let Some(id) = SymbolId::new(condition) else { return; };
        let property = self.intern_symbol("error-conditions");
        if self.unobserved_condition_ancestry(id, property).is_some() {
            // A callback can observe and mutate the list with `get'. Publish
            // the search's own list so subsequent matching sees those edits.
            self.conditions.put(id, property, conditions);
        }
    }

    pub(super) fn condition_matches(&mut self, condition: Value, choice: Value) -> bool {
        if choice == Value::TRUE {
            return true;
        }
        let Some(id) = SymbolId::new(condition) else {
            return false;
        };
        let Some(wanted) = SymbolId::new(choice) else {
            return false;
        };
        if let Some(ancestors) = self
            .conditions
            .entries
            .get(&id)
            .and_then(|e| e.ancestry.as_ref())
        {
            return ancestors.contains(&wanted);
        }
        let property = self.intern_symbol("error-conditions");
        let projection = self.get_property(id, property);
        let ancestors = if projection == Value::NIL {
            // GNU signals undefined conditions through error, not their own name.
            vec![SymbolId::new(self.intern_symbol("error")).unwrap()]
        } else {
            self.list_values(projection)
                .unwrap_or_default()
                .into_iter()
                .filter_map(SymbolId::new)
                .collect()
        };
        // Only unobserved builtin ancestry is cached. Once a projection escapes
        // to Lisp, any cons mutator can edit it, including specialized kernels.
        ancestors.contains(&wanted)
    }
    pub(super) fn condition_call(
        &mut self,
        p: Primitive,
        start: usize,
        n: usize,
        error: &mut Option<String>,
        signal: &mut Option<(Value, Value)>,
    ) -> Option<Value> {
        match self.condition_primitive(p, start, n) {
            Ok(v) => Some(v),
            Err(fault) => {
                let condition = self.intern_symbol(fault.condition);
                let data = self.list_value(&fault.values);
                *signal = Some((condition, data));
                *error = Some(fault.condition.into());
                None
            }
        }
    }
    fn condition_primitive(&mut self, p: Primitive, start: usize, n: usize) -> Checked<Value> {
        use Primitive::*;
        let valid = match p {
            DefineError => (2..=3).contains(&n),
            Get => n == 2,
            Put => n == 3,
            ErrorMessage => n == 1,
            _ => unreachable!(),
        };
        if !valid {
            return Err(Fault {
                condition: "wrong-number-of-arguments",
                values: vec![
                    Value::reference(p as usize, 6),
                    Value::integer(n as i64).unwrap(),
                ],
            });
        }
        let x = self.mutator.stack[start];
        if p == ErrorMessage {
            return self.error_message(x);
        }
        let id = self.symbol_id(x)?;
        let y = self.mutator.stack[start + 1];
        // Every property except the two condition projections lives on the
        // symbol OBJECT's own plist (GNU `u.s.plist`), under any `eq` key.
        // error-conditions and error-message stay in the registry, which
        // caches ancestry; `symbol-plist' does not show them (VM2-PLIST1).
        if matches!(p, Get | Put)
            && y != self.intern_symbol("error-conditions")
            && y != self.intern_symbol("error-message")
        {
            if p == Get {
                if self.tracking.is_some() {
                    self.tracked_property(x, Some(y), world::Access::Read, None);
                }
                return Ok(self.symbol_property(x, y).expect("checked symbol"));
            }
            let value = self.mutator.stack[start + 2];
            return self.put_symbol_property_checked(x, y, value).map_err(|fault| match fault {
                annotations::PlistFault::Symbol(v) => Fault::wrong(self.intern_symbol("symbolp"), v),
                annotations::PlistFault::Plistp(v) => Fault::wrong(self.intern_symbol("plistp"), v),
                annotations::PlistFault::Circular(v) => Fault { condition: "circular-list", values: vec![v] },
            });
        }
        if p == Get {
            return Ok(self.get_property(id, y));
        }
        if p == Put {
            let value = self.mutator.stack[start + 2];
            self.mark_condition_written(id)?;
            self.conditions.put(id, y, value);
            return Ok(value);
        }
        let parents = if n == 2 || self.mutator.stack[start + 2] == Value::NIL {
            self.intern_symbol("error")
        } else {
            self.mutator.stack[start + 2]
        };
        self.define_condition(id, y, parents)
    }
    fn mark_condition_written(&mut self, id: SymbolId) -> Checked<()> {
        let symbol = id.value();
        let slot = self.plist_owner_mut(symbol).map_err(|_| Fault::wrong(self.intern_symbol("symbolp"), symbol))?;
        self.slots.mark_written_since_restore(slot);
        Ok(())
    }
    fn define_condition(&mut self, id: SymbolId, message: Value, parents: Value) -> Checked<Value> {
        let property = self.intern_symbol("error-conditions");
        let mut ancestors = vec![id.value()];
        let parent_list = parents.tag() == 3;
        let parents = if parent_list {
            self.list_values(parents)
                .map_err(|_| Fault::wrong(self.intern_symbol("listp"), parents))?
        } else {
            vec![parents]
        };
        for parent in parents {
            let parent_id = self.symbol_id(parent)?;
            let projection = self.get_property(parent_id, property);
            let inherited = if projection == Value::NIL {
                if parent_list {
                    let name = self.display(parent).unwrap_or_default();
                    let message = self.allocate_object(data::Object::String(Box::new(
                        data::LispString::new(&format!("Unknown signal ‘{name}’")),
                    )));
                    return Err(Fault {
                        condition: "error",
                        values: vec![message],
                    });
                }
                vec![parent]
            } else {
                self.list_values(projection)
                    .map_err(|_| Fault::wrong(self.intern_symbol("listp"), projection))?
            };
            for ancestor in inherited {
                if !ancestors.contains(&ancestor) {
                    ancestors.push(ancestor);
                }
            }
        }
        self.mark_condition_written(id)?;
        let projection = self.list_value(&ancestors);
        self.conditions.put(id, property, projection);
        let property = self.intern_symbol("error-message");
        self.conditions.put(id, property, message);
        Ok(message)
    }
    fn message_string(&self, value: Value) -> Result<&str> {
        if Self::image_string(value) {
            return self.string_value(value);
        }
        match self.object(value)? {
            data::Object::String(s) => Ok(s.as_str()),
            data::Object::Bytes(b) if b.is_ascii() => std::str::from_utf8(b).map_err(|_| "not-unicode-string".into()),
            data::Object::RawString(_) | data::Object::Bytes(_) => Err("not-unicode-string".into()),
            _ => Err("string required".into()),
        }
    }
    /// GNU Ferror_message_string and print_error_message.
    fn error_message(&mut self, error: Value) -> Checked<Value> {
        let listp = self.intern_symbol("listp");
        let (condition, data) = if error == Value::NIL { (Value::NIL, Value::NIL) }
            else { self.cons_pair(error).map_err(|_| Fault::wrong(listp, error))? };
        let error_symbol = self.intern_symbol("error");
        // (error STRING) is its own message.
        if condition == error_symbol && let Ok((message, Value::NIL)) = self.cons_pair(data)
            && self.str_view(message).is_some() {
            return Ok(message);
        }
        let (mut template, mut tail, file_error) = if condition == error_symbol {
            let data = if data.tag() == 3 { data } else { Value::NIL };
            let (template, tail) = self.cons_pair(data).unwrap_or((Value::NIL, Value::NIL));
            (template, tail, false)
        } else {
            let id = self.symbol_id(condition)?;
            let property = self.intern_symbol("error-message");
            let template = self.get_property(id, property);
            // Only the condition's template is quote-substituted, as GNU
            // print_error_message passes it through `substitute-command-keys';
            // an explicit error/file-error message is user data and stays literal.
            let quoted = self.message_string(template).ok().filter(|t| t.contains(['`', '\''])).map(str::to_owned);
            // GNU's safe_call1 keeps the template when substitution fails.
            let style = quoted.as_ref().and_then(|_| crate::prim::text_quoting_style(self).ok());
            let template = match (quoted, style) {
                (Some(text), Some(style)) => {
                    let text: String = text.chars()
                        .map(|c| char::from_u32(crate::productivity::requoted(style, c as u32)).unwrap_or(c))
                        .collect();
                    self.allocate_object(data::Object::String(Box::new(data::LispString::new(&text))))
                }
                _ => template,
            };
            let file_error = self.intern_symbol("file-error");
            (template, data, self.condition_matches(condition, file_error))
        };
        if file_error && let Ok((first, rest)) = self.cons_pair(tail) {
            (template, tail) = (first, rest);
        }
        // user-error, end-of-file and file-error data print with princ.
        let princ = file_error || condition == self.intern_symbol("user-error") || condition == self.intern_symbol("end-of-file");
        let print = |vm: &mut Self, value: Value, quoted: bool| vm.print_render(value, quoted, Value::NIL, true)
            .map_err(|message| Fault { condition: "error", values: vec![vm.allocate_object(data::Object::String(Box::new(data::LispString::new(&message))))] });
        let mut message = String::new();
        let mut separator = Some(": ");
        match self.str_view(template).map(|s| s.bytes().is_empty()) {
            None => message.push_str("peculiar error"),
            Some(false) => message.push_str(&print(self, template, false)?),
            Some(true) => separator = None,
        }
        let mut seen = HashSet::default();
        while let Ok((item, rest)) = self.cons_pair(tail) {
            if !seen.insert(tail.0) { return Err(Fault { condition: "circular-list", values: vec![data] }); }
            message.push_str(separator.unwrap_or(""));
            separator = Some(", ");
            message.push_str(&print(self, item, !princ)?);
            tail = rest;
        }
        Ok(self.printed_value(&message))
    }
}
