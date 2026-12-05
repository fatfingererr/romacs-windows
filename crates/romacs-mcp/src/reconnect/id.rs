//! Request ids as JSON tokens, never as `serde_json::Value`, which keeps an
//! integer past 64 bits only as a float: two such ids would be one key, and
//! a float id would pass for an integer. The editor reads an integer id
//! whole and refuses a float one (`romacs-mcp--frame`); so does the relay.
use std::fmt;

/// The longest request id the editor echoes, JSON-encoded
/// (`romacs-mcp--id-limit`).
pub(super) const ID_LIMIT: usize = 1024;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Kind {
    String,
    Integer,
    /// A float, null, a boolean, an array or an object.
    Other,
}

/// A request id: its JSON token, a string as serde encodes it (as the
/// editor's reply does, escapes aside), an integer as written (`-0` as
/// `0`), so one id is one key.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(super) struct Id {
    token: String,
    kind: Kind,
}

impl Id {
    /// The id of JSON TOKEN.
    pub fn token(token: &str) -> Id {
        let token = token.trim();
        let (token, kind) = match token.as_bytes().first() {
            Some(b'"') => match serde_json::from_str::<String>(token).and_then(|text| serde_json::to_string(&text)) {
                Ok(text) => (text, Kind::String),
                Err(_) => (token.to_owned(), Kind::Other),
            },
            Some(b'-' | b'0'..=b'9') if !token.contains(['.', 'e', 'E']) => {
                (if token == "-0" { "0" } else { token }.to_owned(), Kind::Integer)
            }
            _ => (token.to_owned(), Kind::Other),
        };
        Id { token, kind }
    }

    /// The string id NAME.
    pub fn name(name: &str) -> Id { Id { token: serde_json::Value::from(name).to_string(), kind: Kind::String } }

    /// The id of LINE, a JSON object, if it has one: its last `id`, as the
    /// editor reads duplicate keys.
    pub fn of(line: &str) -> Option<Id> { Self::at(line, &["id"]) }

    /// The id at PATH in TEXT, a JSON object.
    pub fn at(text: &str, path: &[&str]) -> Option<Id> {
        let (name, rest) = path.split_first()?;
        let value = super::raw::field(text, name)?;
        if rest.is_empty() { Some(Id::token(value)) } else { Self::at(value, rest) }
    }

    pub fn as_str(&self) -> &str { &self.token }

    pub fn is_null(&self) -> bool { self.token == "null" }

    /// The editor refuses it: neither a string nor an integer, or over
    /// `ID_LIMIT` encoded (serde's encoding is never longer than the
    /// editor's).
    pub fn bad(&self) -> bool { self.kind == Kind::Other || self.token.len() > ID_LIMIT }

    /// The editor echoes it byte for byte as here: an integer, or a string
    /// with nothing JSON escapes.
    pub fn plain(&self) -> bool { !self.bad() && !self.token.contains('\\') }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.token) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers_past_64_bits_are_ids_of_their_own() {
        // Sol's Round 7: as floats, 2^64 and 2^64 + 1 were one key.
        let (a, b) = (Id::token("18446744073709551616"), Id::token("18446744073709551617"));
        assert_ne!(a, b);
        assert!(a.plain() && b.plain());
        assert_eq!(Id::token("-0"), Id::token("0"));
        assert_eq!(Id::of(r#"{"id":1,"id":18446744073709551617}"#), Some(b));
    }

    #[test]
    fn floats_and_others_are_ids_the_editor_refuses() {
        for token in ["1e30", "1E3", "1.0", "-0.0", "1.5", "true", "null", "[]", "{}"] {
            assert!(Id::token(token).bad(), "{token}");
        }
        assert!(!Id::token(&"9".repeat(ID_LIMIT)).bad() && Id::token(&"9".repeat(ID_LIMIT + 1)).bad());
    }

    #[test]
    fn a_string_is_one_id_however_escaped() {
        assert_eq!(Id::token(r#""\u0061b""#), Id::name("ab"));
        assert!(Id::name("ab").plain() && !Id::name("a\"b").plain() && !Id::name("a\"b").bad());
    }
}
