//! The debugging protocol (CDP) messages a `Call` becomes, and the reply
//! it gets back.
//!
//! The helper speaks CDP in process, through CEF's `SendDevToolsMessage` and
//! a `DevTools` message observer: no port. CEF hands the observer a method's
//! result (or its error) apart from the message's id.

use serde_json::{Map, Value};

/// The message calling METHOD with PARAMS (a JSON object, or empty for
/// none) as message ID.
///
/// # Errors
/// PARAMS is not a JSON object.
pub fn message(id: i32, method: &str, params: &str) -> Result<String, String> {
    let params = if params.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        match serde_json::from_str::<Value>(params) {
            Ok(value @ Value::Object(_)) => value,
            Ok(_) => return Err(format!("{method}: the parameters are not a JSON object")),
            Err(error) => return Err(format!("{method}: the parameters are not JSON: {error}")),
        }
    };
    Ok(serde_json::json!({ "id": id, "method": method, "params": params }).to_string())
}

/// The reply to a call that ended with SUCCESS and BODY: the result
/// object's JSON, or the error's message.
#[must_use]
pub fn reply(success: bool, body: &[u8]) -> (bool, String) {
    let text = String::from_utf8_lossy(body).into_owned();
    if success {
        return (true, text);
    }
    let message = serde_json::from_slice::<Value>(body).ok()
        .and_then(|error| error.get("message").and_then(Value::as_str).map(str::to_owned));
    (false, message.unwrap_or(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_becomes_one_message() {
        let text = message(7, "Runtime.evaluate", r#"{"expression":"1+1"}"#).expect("framed");
        let value: Value = serde_json::from_str(&text).expect("json");
        assert_eq!(value, serde_json::json!({"id":7,"method":"Runtime.evaluate","params":{"expression":"1+1"}}));
        assert!(message(1, "Page.reload", "").expect("framed").contains(r#""params":{}"#));
    }

    #[test]
    fn parameters_must_be_an_object() {
        assert!(message(1, "M", "[1]").is_err());
        assert!(message(1, "M", "{").is_err());
    }

    #[test]
    fn an_error_reply_is_its_message() {
        assert_eq!(reply(false, br#"{"code":-32601,"message":"'X' wasn't found"}"#), (false, "'X' wasn't found".into()));
        assert_eq!(reply(true, br#"{"result":{}}"#), (true, r#"{"result":{}}"#.into()));
    }
}
