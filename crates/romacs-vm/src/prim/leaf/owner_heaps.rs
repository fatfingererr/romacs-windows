//! Owner turns from Lisp (`crate::owner_heaps`).
use super::{Fault, Leaf};
use crate::Value;

type Out = std::result::Result<Value, Fault>;

impl Leaf<'_> {
    /// The command loop's boundary at EDGE (`command_loop::boundary`), for
    /// a unit no command step brackets: the open turn's heap after it, or nil.
    pub(crate) fn owner_boundary(&mut self, edge: crate::command_loop::Edge) -> Out {
        crate::command_loop::boundary(self.vm, edge);
        match self.vm.owner_open_heap() {
            Some(heap) => Value::integer(i64::from(heap)).map_err(Fault::Error),
            None => Ok(Value::NIL),
        }
    }
    /// (HEAP . INDEX) of OBJECT, an entry of the objects table, or nil.
    pub(crate) fn owner_heap_of(&mut self, object: Value) -> Out {
        let Some(i) = object.index_if(0).filter(|&raw| raw & crate::image::IMAGE == 0)
            .and_then(|raw| raw.checked_sub(1)).filter(|&i| i < self.vm.objects.len()) else {
            return Ok(Value::NIL);
        };
        let heap = Value::integer(i64::from(self.vm.objects.heap_of(i))).map_err(Fault::Error)?;
        let index = Value::integer(i64::try_from(i).unwrap_or(i64::MAX)).map_err(Fault::Error)?;
        Ok(self.vm.alloc_cons(heap, index))
    }
    /// Shared mode on, CARDS cards claimed for the home first, and with RECORD
    /// a file name the refusals recorded there (`Vm::start_recording`).
    pub(crate) fn owner_shared_begin(&mut self, record: Value, cards: Value, thread_owner: bool, diagnostic: Value) -> Out {
        let cards = usize::try_from(cards.integer_value().ok_or_else(|| Fault::Wrong("natnump", cards))?).map_err(|_| Fault::Wrong("natnump", cards))?;
        if self.vm.shared() { return Err(Fault::Error("shared mode is on already".into())); }
        if self.vm.home_buffer().is_none() { return Err(Fault::Error("shared mode needs an open turn of an owner's heap".into())); }
        // The failure path, armed before the phase: the hook the embedder
        // installed at its start, and the one diagnostic file, which a phase
        // that refuses (no RECORD) must name.
        if !crate::owner_thread::abort_hook_installed() {
            return Err(Fault::Error("shared mode needs the panic hook the embedder installs at its start".into()));
        }
        if diagnostic == Value::NIL && record == Value::NIL {
            return Err(Fault::Error("a refusing shared mode needs a DIAGNOSTIC file".into()));
        }
        if diagnostic != Value::NIL {
            let path = self.file_name_text(diagnostic)?;
            crate::owner_thread::open_diagnostic(&path).map_err(|e| Fault::Error(format!("diagnostic {}: {e}", path.display())))?;
        }
        let record = if record == Value::NIL { None } else { Some(self.file_name_text(record)?) };
        self.vm.preclaim_home(cards);
        self.vm.set_implicit_debug_off(true);
        self.vm.enter_shared();
        // The recording is the phase's own, so it begins inside it.
        if let Some(path) = record
            && let Err(e) = self.vm.start_recording(&path)
        {
            self.vm.leave_shared();
            self.vm.set_implicit_debug_off(false);
            return Err(Fault::Error(format!("recording {}: {e}", path.display())));
        }
        if thread_owner { self.vm.mark_thread_owner(); }
        Ok(Value::NIL)
    }
    /// The file NAME, a string, names.
    fn file_name_text(&self, name: Value) -> std::result::Result<std::path::PathBuf, Fault> {
        let view = self.vm.str_view(name).ok_or_else(|| Fault::Wrong("stringp", name))?;
        Ok(std::path::PathBuf::from(String::from_utf8_lossy(view.bytes()).into_owned()))
    }
    /// Shared mode off, and any recording stopped: its refusals' count, or nil.
    pub(crate) fn owner_shared_end(&mut self) -> Out {
        if !self.vm.shared() { return Ok(Value::NIL); }
        let recorded = self.vm.stop_recording();
        self.vm.unmark_thread_owner();
        self.vm.leave_shared();
        self.vm.set_implicit_debug_off(false);
        match recorded {
            0 => Ok(Value::NIL),
            n => Value::integer(i64::try_from(n).unwrap_or(i64::MAX)).map_err(Fault::Error),
        }
    }
    /// `Vm::owner_heaps_totals`, as a list.
    pub(crate) fn owner_heaps_totals(&mut self) -> Out {
        let mut list = Value::NIL;
        for n in self.vm.owner_heaps_totals().into_iter().rev() {
            let n = Value::integer(i64::try_from(n).unwrap_or(i64::MAX)).map_err(Fault::Error)?;
            list = self.vm.alloc_cons(n, list);
        }
        Ok(list)
    }
}

#[cfg(feature = "owner-heaps-count")]
impl Leaf<'_> {
    /// `owner_census::take`, for Lisp: (SLOTS . WORLD), SLOTS each slot an
    /// owner's turn wrote, as (NAME . WRITES), most written first; WORLD
    /// each kind of world holder its turns stored into, as (KIND HOLDERS
    /// STORES).
    pub(crate) fn owner_census(&mut self) -> Out {
        let (slots, world) = crate::owner_census::take();
        let mut slots: Vec<(String, u64)> = slots.into_iter().map(|(i, n)| (self.vm.symbol_names[i].to_string(), n)).collect();
        slots.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let mut kinds: std::collections::BTreeMap<&'static str, (u64, u64)> = std::collections::BTreeMap::new();
        for ((table, i), n) in world {
            let kind = match table {
                t if t.ends_with("Object") => crate::prim::type_name(self.vm, Value::reference(i + 1, 0)),
                t if t.ends_with("Closure") => "closure",
                t if t.starts_with('(') => "cons",
                _ => "cell",
            };
            let entry = kinds.entry(kind).or_default();
            entry.0 += 1;
            entry.1 += n;
        }
        let number = |n: u64| Value::integer(i64::try_from(n).unwrap_or(i64::MAX)).map_err(Fault::Error);
        let mut world_list = Value::NIL;
        for (kind, (holders, stores)) in kinds.into_iter().rev() {
            let name = self.vm.make_lisp_string(kind.as_bytes().to_vec(), true);
            let row = [name, number(holders)?, number(stores)?].into_iter().rev().fold(Value::NIL, |tail, v| self.vm.alloc_cons(v, tail));
            world_list = self.vm.alloc_cons(row, world_list);
        }
        let mut slot_list = Value::NIL;
        for (name, n) in slots.into_iter().rev() {
            let name = self.vm.make_lisp_string(name.into_bytes(), true);
            let pair = self.vm.alloc_cons(name, number(n)?);
            slot_list = self.vm.alloc_cons(pair, slot_list);
        }
        Ok(self.vm.alloc_cons(slot_list, world_list))
    }
    /// `owner_census::take_holders`, for Lisp: (KIND CLASS BUFFER SLOW
    /// COUNT) a kind of holder test, most made first.
    pub(crate) fn owner_holders(&mut self) -> Out {
        let mut rows: Vec<_> = crate::owner_census::take_holders().into_iter().collect();
        rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let mut list = Value::NIL;
        for ((table, class, buffer, slow), n) in rows.into_iter().rev() {
            let kind = match table {
                t if t.ends_with("Object") => "object",
                t if t.ends_with("Closure") => "closure",
                t if t.starts_with('(') => "cons",
                _ => "cell",
            };
            let kind = self.vm.make_lisp_string(kind.as_bytes().to_vec(), true);
            let class = self.vm.make_lisp_string(class.name().as_bytes().to_vec(), true);
            let n = Value::integer(i64::try_from(n).unwrap_or(i64::MAX)).map_err(Fault::Error)?;
            let flag = |b: bool| if b { Value::TRUE } else { Value::NIL };
            let row = [kind, class, flag(buffer), flag(slow), n]
                .into_iter().rev().fold(Value::NIL, |tail, v| self.vm.alloc_cons(v, tail));
            list = self.vm.alloc_cons(row, list);
        }
        Ok(list)
    }
}
