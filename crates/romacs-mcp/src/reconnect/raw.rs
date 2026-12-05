//! Lines as written. The editor reads any integer whole, and a
//! `serde_json::Value` fails on a number past a float's range anywhere in
//! a line: so a line is `read` for what the relay looks at, and every line
//! out is the harness's or the editor's as written, a field `put` into it,
//! or the relay's own, never one written anew from what was read.
use romacs_json::scanner::{EventKind, NumberKind, Scanner};
use serde_json::value::RawValue;
use serde_json::{Map, Value as Json};
use std::collections::BTreeMap;

/// The editor reads TEXT as JSON: its scan (romacs-vm's JSON parser, at
/// its depth) takes every token, a duplicate key's value included, and
/// every float is finite. Anything else is its parse error.
pub(super) fn editor_reads(text: &str) -> bool {
    let mut scanner = Scanner::new(10_000);
    loop {
        match scanner.next(text.as_bytes()) {
            Ok(Some(event)) if event.kind == EventKind::Number(NumberKind::Float) => {
                if !text[event.start..event.end].parse::<f64>().is_ok_and(f64::is_finite) { return false; }
            }
            Ok(Some(_)) => {}
            Ok(None) => return scanner.finish(text.as_bytes()).is_ok(),
            Err(_) => return false,
        }
    }
}

/// TEXT, JSON, for the relay to look at: an integer past a float's range,
/// whose value the relay never reads, read as 0. A line the editor
/// refuses as a parse error, so does this.
pub(super) fn read(text: &str) -> Option<Json> {
    if let Ok(value) = serde_json::from_str(text) { return Some(value); }
    if !editor_reads(text) { return None; }
    lenient(text)
}

/// TEXT, which the editor reads, read with its integers past a float's
/// range as 0.
fn lenient(text: &str) -> Option<Json> {
    if let Ok(value) = serde_json::from_str(text) { return Some(value); }
    if let Ok(object) = serde_json::from_str::<BTreeMap<String, &RawValue>>(text) {
        return object.into_iter().map(|(name, value)| Some((name, lenient(value.get())?))).collect::<Option<Map<_, _>>>()
            .map(Json::Object);
    }
    if let Ok(items) = serde_json::from_str::<Vec<&RawValue>>(text) {
        return items.into_iter().map(|item| lenient(item.get())).collect::<Option<Vec<_>>>().map(Json::Array);
    }
    let token = serde_json::from_str::<&RawValue>(text).ok()?.get();
    let integer = token.starts_with(|c: char| c == '-' || c.is_ascii_digit()) && !token.contains(['.', 'e', 'E']);
    integer.then(|| Json::from(0))
}

/// The field NAME of TEXT, a JSON object, as written: its last, as the
/// editor reads duplicate keys.
pub(super) fn field<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let object: BTreeMap<String, &'a RawValue> = serde_json::from_str(text).ok()?;
    object.get(name).map(|value| value.get())
}

/// TEXT, a JSON object, with the field at PATH set to VALUE, JSON text,
/// every other field as written.
pub(super) fn put(text: &str, path: &[&str], value: &str) -> Option<String> {
    let (name, rest) = path.split_first()?;
    let mut object: BTreeMap<String, Box<RawValue>> = serde_json::from_str(text).ok()?;
    let value = if rest.is_empty() { value.to_owned() } else { put(object.get(*name)?.get(), rest, value)? };
    object.insert((*name).to_owned(), RawValue::from_string(value).ok()?);
    serde_json::to_string(&object).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 10^309: past a float's range.
    fn huge() -> String { format!("1{}", "0".repeat(309)) }

    #[test]
    fn a_line_with_a_number_past_a_float_s_range_is_read() {
        // Sol's Round 8: anywhere in it, its id, params or result.
        let line = format!(r#"{{"jsonrpc":"2.0","id":{0},"method":"m","params":{{"requestId":{0},"a":[{0}]}}}}"#, huge());
        assert!(serde_json::from_str::<Json>(&line).is_err());
        let message = read(&line).unwrap();
        assert_eq!((&message["method"], &message["params"]["a"][0]), (&Json::from("m"), &Json::from(0)));
        assert!(read(r#"{"a":1,}"#).is_none());
        // Sol's Round 9: a float past it is the editor's parse error.
        for float in ["1e400", "-1e400", "1.5e400", "1E400"] {
            assert!(read(&format!(r#"{{"jsonrpc":"2.0","method":"ping","params":{{"n":{float}}}}}"#)).is_none(), "{float}");
        }
        // Sol's Round 10: every occurrence of a duplicate key, the last
        // aside, too, with an integer past a float's range beside it.
        for params in [r#"{"n":1e400,"n":0}"#, &format!(r#"{{"m":{},"n":1e400,"n":0}}"#, huge())] {
            let line = format!(r#"{{"jsonrpc":"2.0","method":"ping","params":{params}}}"#);
            assert!(read(&line).is_none() && !editor_reads(&line), "{line}");
        }
        assert!(editor_reads(&format!(r#"{{"n":1e3,"n":{}}}"#, huge())) && !editor_reads(r#"{"n":1"#));
        assert!(!editor_reads(r#"{"n":1} {}"#) && editor_reads("[1e-400] "));
    }

    #[test]
    fn a_field_put_leaves_the_others_as_written() {
        let line = format!(r#"{{"id":1,"params":{{"n":{},"requestId":2}}}}"#, huge());
        let put = put(&line, &["params", "requestId"], r#""x""#).unwrap();
        assert_eq!(put, format!(r#"{{"id":1,"params":{{"n":{},"requestId":"x"}}}}"#, huge()));
        assert_eq!(field(&line, "id"), Some("1"));
        assert_eq!(field(r#"{"id":1,"id":2}"#, "id"), Some("2"));
    }
}
