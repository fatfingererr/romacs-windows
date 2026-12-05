use super::*;
use crate::reconnect::id::ID_LIMIT;
use Stage::{Fresh, Initializing, Ready};
use Tag::{Call, Replay};

fn meta(version: &str) -> Json {
    json!({"_meta": {"io.modelcontextprotocol/protocolVersion": version,
                     "io.modelcontextprotocol/clientCapabilities": {}}})
}

fn code(answer: Option<Result<Json, Json>>) -> i64 {
    let Some(Err(mut error)) = answer else { panic!("not an error") };
    error["code"].take().as_i64().unwrap()
}

fn offer(id: i64, params: &Json) -> Json { json!({"jsonrpc": "2.0", "id": id, "method": "initialize", "params": params}) }

fn valid(id: i64) -> Json { offer(id, &json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {}})) }

const INITIALIZED: &str = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;

fn initialized(handshake: &mut Handshake, line: &str, queued: bool) {
    handshake.initialized(line, &serde_json::from_str(line).unwrap(), queued);
}

fn replay(handshake: &mut Handshake, number: u64) -> Vec<String> {
    handshake.replay(&Id::name(&format!("romacs-relay-initialize-{number}")))
}

/// A handshake on a connection the editor answers, fresh.
fn connected() -> Handshake {
    let mut handshake = Handshake::default();
    assert!(replay(&mut handshake, 1).is_empty());
    handshake
}

impl Handshake {
    fn offer(&mut self, id: u64, message: &Json) { self.offered(id, &wire(id), &message.to_string(), message, true); }
}

fn wire(admission: u64) -> Id { Id::token(&admission.to_string()) }

impl Handshake {
}

/// Initializing: offer 2 taken.
fn initializing() -> Handshake {
    let mut handshake = connected();
    handshake.offer(2, &valid(2));
    handshake.answered(Call(2), true);
    handshake
}

fn replayed_version(lines: &[String]) -> Json {
    let offer: Json = serde_json::from_str(&lines[0]).unwrap();
    offer["params"]["clientInfo"].clone()
}

fn named(id: i64, name: &str) -> Json {
    offer(id, &json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": name}}))
}

// The vectors of test/romacs/lisp/romacs-mcp-tests.el and
// romacs-mcp-negotiation-tests.el.
#[test]
fn ping_is_the_editor_s_answer_at_a_known_stage() {
    let complete = json!({"resultType": "complete"});
    for stage in [None, Some(Fresh), Some(Initializing), Some(Ready)] {
        assert_eq!(pong(&meta(MODERN), stage), Some(Ok(complete.clone())));
        assert_eq!(code(pong(&meta("1900-01-01"), stage)), -32022);
        for key in ERA_KEYS {
            assert_eq!(code(pong(&json!({"_meta": {key: null}}), stage)), -32602);
        }
    }
    assert_eq!(pong(&json!({}), None), None);
    assert_eq!(pong(&json!({}), Some(Ready)), Some(Ok(json!({}))));
    for meta in [json!({}), json!({"progressToken": "p"}), json!({"example.com/context": "x"})] {
        assert_eq!(pong(&json!({"_meta": meta}), Some(Ready)), Some(Ok(json!({}))));
    }
    assert_eq!(code(pong(&json!({}), Some(Fresh))), -32602);
    assert_eq!(code(pong(&json!({"_meta": "x"}), Some(Fresh))), -32602);
    assert_eq!(pong(&json!({}), Some(Initializing)).unwrap().unwrap_err(),
               json!({"code": -32600, "message": "Legacy initialization is incomplete"}));
    assert_eq!(pong(&meta("1900-01-01"), Some(Ready)).unwrap().unwrap_err(),
               json!({"code": -32022, "message": "Unsupported protocol version",
                      "data": {"supported": ["2026-07-28", "2025-11-25", "2025-06-18"], "requested": "1900-01-01"}}));
}

#[test]
fn only_lines_the_editor_frames_as_requests_are_answered_here() {
    let ping = |id: Json| json!({"jsonrpc": "2.0", "id": id, "method": "ping"});
    let ok = |m: &Json| framed(&m.to_string(), m);
    assert!(ok(&ping(json!(1))) && ok(&ping(json!(""))) && ok(&ping(json!(u64::MAX))));
    // 1024 bytes encoded, quotes in: non-ASCII counts its bytes.
    assert!(ok(&ping(json!("é".repeat(511)))));
    assert!(!ok(&ping(json!(format!("{}x", "é".repeat(511))))));
    assert!(ok(&ping(json!("x".repeat(ID_LIMIT - 2)))));
    for id in [json!(1.5), json!(null), json!(true), json!("x".repeat(ID_LIMIT - 1)), json!("a\nb"), json!("a\"b")] {
        assert!(!ok(&ping(id)));
    }
    assert!(!ok(&json!({"id": 1, "method": "ping"})));
    assert!(!ok(&json!({"jsonrpc": "2.0", "id": 1, "method": "ping", "params": []})));
    let long = json!({"jsonrpc": "2.0", "id": 1, "method": "ping", "params": {"pad": "x".repeat(FRAME_LIMIT)}});
    assert!(!ok(&long));
    let line = ping(json!(1)).to_string();
    let padded = |width: usize| format!("{line}{}", " ".repeat(width - line.len()));
    assert!(framed(&padded(FRAME_LIMIT), &ping(json!(1))));
    assert!(!framed(&padded(FRAME_LIMIT + 1), &ping(json!(1))));
}

#[test]
fn the_stage_follows_the_editor_s_answers_never_ahead_of_them() {
    let mut handshake = connected();
    assert_eq!(handshake.stage(), Some(Fresh));
    for params in [json!({"protocolVersion": null, "capabilities": {}, "clientInfo": {}}), json!({}),
                   json!({"protocolVersion": "", "capabilities": {}, "clientInfo": {}}), json!({"protocolVersion": "v"})] {
        handshake.offer(1, &offer(1, &params));
        assert_eq!(handshake.stage(), Some(Fresh));
    }
    handshake.offer(2, &valid(2));
    assert_eq!(handshake.stage(), None);
    handshake.answered(Call(2), true);
    assert_eq!(handshake.stage(), Some(Initializing));
    // Sol's MCP3-01a: queued is not taken (a `notifications/cancelled'
    // naming no request retires it), so only a later result says ready.
    initialized(&mut handshake, INITIALIZED, true);
    assert_eq!(handshake.stage(), None);
    handshake.confirmed();
    assert_eq!(handshake.stage(), Some(Ready));
}

#[test]
fn a_refused_offer_leaves_the_stage_it_found() {
    let mut handshake = connected();
    handshake.offer(2, &valid(2));
    handshake.answered(Call(2), false);
    assert_eq!(handshake.stage(), Some(Fresh));
    let mut handshake = initializing();
    handshake.offer(3, &valid(3));
    handshake.answered(Call(3), false);
    assert_eq!(handshake.stage(), Some(Initializing));
}

#[test]
fn initialized_sent_before_the_offer_is_answered_waits_for_a_result() {
    let mut handshake = connected();
    handshake.offer(2, &valid(2));
    initialized(&mut handshake, INITIALIZED, true);
    handshake.answered(Call(9), true);
    handshake.answered(Replay, true);
    assert_eq!(handshake.stage(), None);
    handshake.answered(Call(2), true);
    assert_eq!(handshake.stage(), None);
    handshake.confirmed();
    assert_eq!(handshake.stage(), Some(Ready));
}

#[test]
fn ready_outlasts_a_later_offer_s_answer() {
    // Offer A, initialized, a list, offer B: A taken, the list's result,
    // B refused.
    let mut handshake = connected();
    handshake.offer(2, &valid(2));
    initialized(&mut handshake, INITIALIZED, true);
    handshake.offer(3, &valid(3));
    handshake.answered(Call(2), true);
    handshake.confirmed();
    handshake.answered(Call(3), false);
    assert_eq!(handshake.stage(), Some(Ready));
    handshake.offer(4, &valid(4));
    handshake.unsure();
    handshake.answered(Call(4), false);
    assert_eq!(handshake.stage(), Some(Ready));
}

#[test]
fn initialized_the_editor_refuses_changes_nothing() {
    // Sol's MCP3-01: an unsupported explicit version keeps it initializing.
    let mut handshake = initializing();
    let explicit = json!({"jsonrpc": "2.0", "method": "notifications/initialized", "params": meta("1900-01-01")}).to_string();
    initialized(&mut handshake, &explicit, true);
    initialized(&mut handshake, r#"{"jsonrpc":"2.0","id":3,"method":"notifications/initialized"}"#, true);
    assert_eq!(handshake.stage(), Some(Initializing));
    assert_eq!(code(pong(&json!({}), handshake.stage())), -32600);
    let replayed = replay(&mut handshake, 2);
    assert_eq!(replayed.len(), 1, "{replayed:?}");
    handshake.answered(Replay, true);
    assert_eq!(handshake.stage(), Some(Initializing));
}

#[test]
fn a_dropped_initialized_leaves_it_initializing() {
    let mut handshake = initializing();
    initialized(&mut handshake, INITIALIZED, false);
    assert_eq!(handshake.stage(), Some(Initializing));
}

#[test]
fn overlapping_offers_replay_the_one_taken() {
    // Sol's MCP3-01b: B neither erases A's record nor takes its place.
    let mut handshake = connected();
    handshake.offer(2, &named(2, "A"));
    handshake.offer(3, &named(3, "B"));
    initialized(&mut handshake, INITIALIZED, true);
    handshake.answered(Call(2), true);
    assert_eq!(handshake.stage(), None, "B unanswered");
    handshake.answered(Call(3), false);
    assert_eq!(handshake.stage(), None, "initialized not confirmed");
    handshake.offer(4, &named(4, "C"));
    handshake.lost();
    let lines = replay(&mut handshake, 2);
    assert_eq!(replayed_version(&lines), json!({"name": "A"}));
    assert_eq!(lines[1], INITIALIZED);
    assert_eq!(handshake.stage(), None, "unknown until the replay is answered");
    handshake.answered(Replay, true);
    assert_eq!(handshake.stage(), None, "the replayed initialized not confirmed");
    handshake.confirmed();
    assert_eq!(handshake.stage(), Some(Ready));
}

#[test]
fn with_none_taken_the_first_offer_not_refused_is_replayed() {
    let mut handshake = connected();
    handshake.offer(2, &named(2, "A"));
    handshake.offer(3, &named(3, "B"));
    handshake.answered(Call(2), false);
    handshake.lost();
    assert_eq!(replayed_version(&replay(&mut handshake, 2)), json!({"name": "B"}));
    let mut handshake = Handshake::default();
    handshake.offered(2, &wire(2), &named(2, "A").to_string(), &named(2, "A"), false);
    handshake.offered(3, &wire(3), &named(3, "B").to_string(), &named(3, "B"), false);
    assert_eq!(replayed_version(&replay(&mut handshake, 1)), json!({"name": "A"}));
}

#[test]
fn an_offer_made_with_no_editor_is_replayed_and_known_once_answered() {
    let mut handshake = Handshake::default();
    handshake.offered(2, &wire(2), &valid(2).to_string(), &valid(2), false);
    initialized(&mut handshake, INITIALIZED, false);
    assert_eq!(handshake.stage(), None);
    assert_eq!(replay(&mut handshake, 1).len(), 2);
    handshake.answered(Replay, false);
    assert_eq!(handshake.stage(), None, "its initialized went after it");
    let mut handshake = Handshake::default();
    handshake.offered(2, &wire(2), &valid(2).to_string(), &valid(2), false);
    assert_eq!(replay(&mut handshake, 1).len(), 1);
    handshake.answered(Replay, true);
    assert_eq!(handshake.stage(), Some(Initializing));
}

#[test]
fn an_offer_under_an_id_the_editor_may_take_leaves_the_stage_unknown_and_is_replayed() {
    // An id with an escape, or an integer past u64: the editor frames it.
    let mut handshake = connected();
    handshake.offered(2, &wire(2), &escaped_line(&valid(2)), &valid(2), true);
    initialized(&mut handshake, INITIALIZED, true);
    assert_eq!(handshake.stage(), None);
    assert_eq!(replay(&mut handshake, 2).len(), 2);
    handshake.answered(Replay, true);
    assert_eq!(handshake.stage(), None);
}

#[test]
fn a_cancelled_offer_is_never_replayed_and_a_sent_one_leaves_the_stage_unknown() {
    // Sol's Round 3: cancelled before the writer took it.
    let mut handshake = connected();
    handshake.offer(2, &named(2, "A"));
    handshake.offer(3, &named(3, "B"));
    handshake.cancelled(2, false);
    assert_eq!(handshake.stage(), None, "B unanswered");
    handshake.cancelled(3, false);
    assert_eq!(handshake.stage(), Some(Fresh));
    assert!(replay(&mut handshake, 2).is_empty());
    let mut handshake = connected();
    handshake.offer(2, &valid(2));
    handshake.cancelled(2, true);
    assert_eq!(handshake.stage(), None);
    handshake.answered(Call(2), true);
    assert_eq!(handshake.stage(), None);
}

#[test]
fn offers_with_no_editor_keep_one_slot() {
    // Sol's Round 3: the first is replayed, the rest kept nowhere.
    let mut handshake = Handshake::default();
    for admission in 1..=1000 {
        let offer = named(1, &admission.to_string());
        handshake.offered(admission, &wire(admission), &offer.to_string(), &offer, false);
    }
    assert!(handshake.pending.is_empty() && handshake.replay.is_none());
    assert_eq!(handshake.provisional.as_ref().map(|(admission, _)| *admission), Some(1));
}

#[test]
fn a_refused_replay_is_never_replayed_again() {
    let mut handshake = Handshake::default();
    handshake.offered(2, &wire(2), &valid(2).to_string(), &valid(2), false);
    assert_eq!(replay(&mut handshake, 1).len(), 1);
    handshake.answered(Replay, false);
    assert_eq!(handshake.stage(), Some(Fresh));
    handshake.lost();
    assert!(replay(&mut handshake, 2).is_empty());
    let mut handshake = initializing();
    handshake.lost();
    assert_eq!(replay(&mut handshake, 2).len(), 1);
    handshake.answered(Call(2), false);
    handshake.answered(Replay, false);
    handshake.lost();
    assert!(replay(&mut handshake, 3).is_empty());
}

#[test]
fn a_line_read_otherwise_leaves_the_stage_unknown() {
    let mut handshake = connected();
    handshake.unsure();
    assert_eq!(handshake.stage(), None);
    assert!(replay(&mut handshake, 2).is_empty());
    assert_eq!(handshake.stage(), Some(Fresh));
    let mut handshake = initializing();
    handshake.offer(3, &valid(3));
    handshake.unsure();
    handshake.answered(Call(3), false);
    assert_eq!(handshake.stage(), None, "the line may have been initialized");
}

#[test]
fn initialized_after_an_offer_the_editor_never_got_is_replayed() {
    // A full queue: neither reached this connection's editor.
    let mut handshake = connected();
    handshake.offered(2, &wire(2), &valid(2).to_string(), &valid(2), false);
    initialized(&mut handshake, INITIALIZED, false);
    assert_eq!(handshake.stage(), Some(Fresh));
    assert_eq!(replay(&mut handshake, 2).len(), 2);
}

#[test]
fn only_plain_requests_of_the_three_methods_confirm() {
    let request = |method: &str, params: Json| json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    for method in ["ping", "tools/list", "tools/call"] {
        assert!(legacy(&request(method, json!({}))));
        assert!(legacy(&request(method, json!({"_meta": {"progressToken": 1}}))));
        assert!(!legacy(&request(method, meta(MODERN))));
    }
    for method in ["initialize", "romacs/hello", "server/discover", "notifications/foo"] {
        assert!(!legacy(&request(method, json!({}))));
    }
}

#[test]
fn a_line_with_a_cr_is_the_editor_s() {
    // Sol's MCP3-05, and the editor's UTF-8 check: a CR anywhere, its
    // frame's length aside, is a parse error there.
    let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});
    let line = ping.to_string();
    assert!(framed(&format!("{line} "), &ping));
    for text in [format!("{line}\r"), format!(" \r{line}"), format!("{}\r", " ".repeat(FRAME_LIMIT - line.len() - 1))] {
        assert!(!framed(&text, &ping));
    }
}

/// MESSAGE's line under an id the editor echoes otherwise than serde.
fn escaped_line(message: &Json) -> String {
    let mut message = message.clone();
    message["id"] = json!("a\"b");
    message.to_string()
}

#[test]
fn an_offer_the_editor_refuses_as_framed_is_never_saved() {
    // Sol's Round 5: a CR, or a line over the limit.
    let mut handshake = connected();
    let line = valid(2).to_string();
    handshake.offered(2, &wire(2), &format!("{line}\r"), &valid(2), true);
    handshake.offered(3, &wire(3), &format!("{line}{}", " ".repeat(FRAME_LIMIT)), &valid(3), true);
    assert_eq!(handshake.stage(), Some(Fresh));
    handshake.lost();
    assert!(replay(&mut handshake, 2).is_empty());
}

#[test]
fn ids_the_editor_refuses_are_refused_with_their_lines() {
    // Sol's Rounds 6 and 7, after romacs-mcp--frame: an id is read from
    // its token, a float never taken for an integer.
    let ping = |id: &str| format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"ping"}}"#);
    let refused_id = |id: &str| { let line = ping(id); refused(&line, &raw::read(&line).unwrap()) };
    let long = |n: usize| format!(r#""{}""#, "x".repeat(n));
    for id in ["true", "null", "1.5", "1.0", "1e3", "1e30", "-0.0", "[]", "{}", &long(1023), &"9".repeat(1025)] {
        assert!(refused_id(id), "{id}");
    }
    for id in ["1", "-1", "-0", "18446744073709551615", "-9223372036854775808", "18446744073709551617",
               r#""a\"b""#, &long(1022), &"9".repeat(1024)] {
        assert!(!refused_id(id), "{id}");
    }
    // A float past a float's range is a parse error, there as here.
    assert!(raw::read(&ping("1e400")).is_none());
    // The last of duplicate ids, as the editor reads them.
    let line = r#"{"jsonrpc":"2.0","id":1,"id":1e30,"method":"ping"}"#;
    assert!(refused(line, &serde_json::from_str(line).unwrap()));
}

#[test]
fn a_float_offer_is_never_saved() {
    // Sol's Round 7: 1e30 is no integer to the editor.
    let mut handshake = connected();
    let line = valid(2).to_string().replace(r#""id":2"#, r#""id":1e30"#);
    handshake.offered(2, &Id::token("1e30"), &line, &serde_json::from_str(&line).unwrap(), true);
    handshake.lost();
    assert!(replay(&mut handshake, 2).is_empty());
}

#[test]
fn an_offer_under_an_id_the_editor_refuses_is_never_saved() {
    let mut handshake = connected();
    let mut offer = valid(2);
    offer["id"] = json!(true);
    handshake.offered(2, &Id::token("true"), &offer.to_string(), &offer, true);
    handshake.lost();
    assert!(replay(&mut handshake, 2).is_empty());
}
