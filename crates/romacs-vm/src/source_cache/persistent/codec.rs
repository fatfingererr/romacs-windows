//! Explicit portable codec; avoids procedural-macro compiler dependencies in
//! the developer build. Decoding is fallible; executable bounds are checked by
//! valid_artifact before installation.
use super::*;
use serde_json::{Value as J, json};
fn num(v: &J) -> Option<usize> {
    usize::try_from(v.as_u64()?).ok()
}
pub(in crate::source_cache) fn form_json(f: &Form) -> J {
    match f {
        // Compiler temporaries and heap objects are never portable source literals.
        Form::Generated(_) | Form::Object(_) => J::Null,
        Form::Int(n) => json!(["i", n]),
        Form::Float(n) => json!(["f", n.to_bits()]),
        Form::Sym(s) => json!(["s", s]),
        Form::String(s) => json!(["t", s]),
        Form::Bytes(bytes) => json!(["b", bytes]),
        Form::List(a) => json!(["l", a.iter().map(form_json).collect::<Vec<_>>()]),
        Form::Vector(a) => json!(["v", a.iter().map(form_json).collect::<Vec<_>>()]),
        Form::Dotted(a, t) => json!([
            "d",
            a.iter().map(form_json).collect::<Vec<_>>(),
            form_json(t)
        ]),
    }
}
fn form(v: &J, depth: usize) -> Option<Form> {
    if depth > 256 {
        return None;
    }
    let a = v.as_array()?;
    let kind = a.first()?.as_str()?;
    if a.len() != if kind == "d" { 3 } else { 2 } {
        return None;
    }
    Some(match kind {
        "i" => Form::Int(a[1].as_i64()?),
        "f" => Form::Float(f64::from_bits(a[1].as_u64()?)),
        "s" => Form::Sym(a[1].as_str()?.into()),
        "t" => Form::String(a[1].as_str()?.into()),
        "b" => Form::Bytes(
            a[1].as_array()?
                .iter()
                .map(|v| u8::try_from(v.as_u64()?).ok())
                .collect::<Option<Vec<_>>>()?,
        ),
        "l" | "v" | "d" => {
            let values = a[1]
                .as_array()?
                .iter()
                .map(|v| form(v, depth + 1))
                .collect::<Option<Vec<_>>>()?;
            match kind {
                "l" => Form::List(values),
                "v" => Form::Vector(values),
                _ => Form::Dotted(values, Box::new(form(&a[2], depth + 1)?)),
            }
        }
        _ => return None,
    })
}
fn op_json(op: Op) -> J {
    crate::code_image::encode_op(op)
}
fn op(v: &J) -> Option<Op> {
    crate::code_image::decode_op(v).ok()
}
fn function_json(f: &Function) -> J {
    json!([
        f.regs,
        f.captures,
        f.arity,
        f.required,
        f.rest,
        f.sites,
        f.code.iter().map(|op| op_json(*op)).collect::<Vec<_>>(),
        f.dynamic,
        params_json(f.params.as_deref()),
        f.key.map(|key| format!("{key:032x}")),
        f.environment.as_ref().map(environment_json)
    ])
}
/// A lambda list holding a generated symbol is not portable: null.
fn params_json(params: Option<&[Form]>) -> J {
    match params {
        Some(params) if !params.iter().any(|p| matches!(p, Form::Generated(_) | Form::Object(_))) => {
            J::Array(params.iter().map(form_json).collect())
        }
        _ => J::Null,
    }
}
/// A layout naming an uninterned symbol is not portable: null, so slot 2
/// refuses rather than answering without that binding.
fn environment_json(layout: &CaptureLayout) -> J {
    if layout.slots.iter().any(|slot| matches!(slot.name, Some(Name::Generated(_)))) {
        return J::Null;
    }
    let slots = layout.slots.iter().map(|slot| {
        let name = slot.name.as_ref().and_then(Name::source);
        match slot.binding {
            CaptureBinding::Lexical => json!([name]),
            CaptureBinding::Late { shadow } => json!([name, shadow]),
        }
    }).collect::<Vec<_>>();
    json!([slots, layout.specials.to_vec(), layout.bare_context])
}
fn environment(v: &J, count: usize) -> Option<CaptureLayout> {
    let slots = v.get(0)?.as_array()?;
    if slots.len() != count {
        return None;
    }
    let slots = slots.iter().map(|slot| {
        let slot = slot.as_array()?;
        let name = slot.first()?.as_str().map(|name| Name::Source(name.to_owned()));
        let binding = match slot.get(1) {
            None => CaptureBinding::Lexical,
            Some(J::Null) => CaptureBinding::Late { shadow: None },
            Some(index) => CaptureBinding::Late { shadow: Some(num(index).filter(|&index| index < count)?) },
        };
        Some(CaptureSlot { name, binding })
    }).collect::<Option<Vec<_>>>()?;
    // The artifact's symbol slots, remapped with its code's (`persistent.rs`).
    let specials = v.get(1)?.as_array()?.iter().map(num).collect::<Option<Arc<[usize]>>>()?;
    let bare_context = v.get(2)?.as_bool()?;
    Some(CaptureLayout { slots, specials, bare_context })
}
fn function(v: &J) -> Option<Function> {
    let a = v.as_array()?;
    // The dialect, lambda list, structural key and capture names are absent
    // from older entries.
    if !(7..=11).contains(&a.len()) {
        return None;
    }
    let sites = a[5]
        .as_array()?
        .iter()
        .map(|s| s.as_array()?.iter().map(num).collect::<Option<Vec<_>>>())
        .collect::<Option<Vec<_>>>()?;
    Some(Function {
        capture_mutations: Vec::new(),
        mapped_code: None,
        regs: num(&a[0])?,
        captures: num(&a[1])?,
        arity: num(&a[2])?,
        required: num(&a[3])?,
        rest: a[4].as_bool()?,
        sites,
        lazy: None,
        pending: None,
        dynamic: a.get(7).and_then(J::as_bool),
        environment: a.get(10).and_then(|layout| environment(layout, num(&a[1])?)),
        params: a.get(8).and_then(J::as_array).and_then(|p| p.iter().map(|v| form(v, 0)).collect::<Option<Vec<_>>>()),
        key: a.get(9).and_then(J::as_str).and_then(|k| u128::from_str_radix(k, 16).ok()),
        macros: Box::default(),
        code: a[6]
            .as_array()?
            .iter()
            .map(op)
            .collect::<Option<Vec<_>>>()?,
    })
}
impl Artifact {
    pub(super) fn encode(&self) -> String {
        json!({"compiler":self.compiler,"source_key":self.source_key,"symbols":self.symbols,"specials":self.specials.iter().map(|(s,k)|json!([s,*k as u8])).collect::<Vec<_>>(),"functions":self.functions.iter().map(function_json).collect::<Vec<_>>(),"constants":self.constants.iter().map(|(f,pc,v)|json!([f,pc,form_json(v)])).collect::<Vec<_>>(),"entry":self.entry,"caches":self.caches}).to_string()
    }
    pub(super) fn decode(data: &str) -> Option<Self> {
        let v: J = serde_json::from_str(data).ok()?;
        let specials = v["specials"]
            .as_array()?
            .iter()
            .map(|a| {
                let kind = match a.get(1)?.as_u64()? {
                    0 => SpecialKind::Lexical,
                    1 => SpecialKind::FileLocal,
                    2 => SpecialKind::Global,
                    _ => return None,
                };
                Some((a.get(0)?.as_str()?.into(), kind))
            })
            .collect::<Option<Vec<_>>>()?;
        let constants = v["constants"]
            .as_array()?
            .iter()
            .map(|a| Some((num(a.get(0)?)?, num(a.get(1)?)?, form(a.get(2)?, 0)?)))
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            compiler: v["compiler"].as_str()?.into(),
            source_key: v["source_key"].as_str()?.into(),
            symbols: v["symbols"]
                .as_array()?
                .iter()
                .map(|v| Some(v.as_str()?.into()))
                .collect::<Option<Vec<_>>>()?,
            specials,
            constants,
            entry: num(&v["entry"])?,
            caches: num(&v["caches"])?,
            functions: v["functions"]
                .as_array()?
                .iter()
                .map(function)
                .collect::<Option<Vec<_>>>()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(name: Option<Name>, binding: CaptureBinding) -> CaptureSlot {
        CaptureSlot { name, binding }
    }

    /// The layout round-trips: names, late bindings with their shadows, the
    /// local specials and the bare context.
    #[test]
    fn a_capture_layout_round_trips() {
        let layout = CaptureLayout {
            slots: vec![
                slot(Some(Name::Source("x".into())), CaptureBinding::Late { shadow: Some(1) }),
                slot(None, CaptureBinding::Lexical),
                slot(Some(Name::Source("y".into())), CaptureBinding::Late { shadow: None }),
            ],
            specials: Arc::from([5]),
            bare_context: false,
        };
        let back = environment(&environment_json(&layout), 3).expect("a layout");
        assert_eq!(format!("{back:?}"), format!("{layout:?}"));
        assert!(environment(&environment_json(&layout), 2).is_none(), "the capture count binds it");
    }

    /// An uninterned name has no spelling: the whole layout is null, so a
    /// warm closure refuses slot 2 instead of answering without it.
    #[test]
    fn a_layout_naming_an_uninterned_symbol_is_not_portable() {
        let layout = CaptureLayout {
            slots: vec![slot(Some(Name::Generated(crate::expand::generated_id())), CaptureBinding::Lexical)],
            specials: Arc::from([]),
            bare_context: false,
        };
        assert_eq!(environment_json(&layout), J::Null);
    }
}
