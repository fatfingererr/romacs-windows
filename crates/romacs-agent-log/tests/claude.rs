//! Claude transcripts read in pages: the end first, holes filled from
//! either side, the conversation's own lines only.  Every log here is made
//! by the test, in Claude Code's line shapes.

use std::path::{Path, PathBuf};

use romacs_agent_log::{Budget, Direction, Error, Item, Log, Page, Transcript};
use serde_json::{Value, json};

const WIDE: Budget = Budget { lines: usize::MAX / 4, bytes: u64::MAX / 8, scan: u64::MAX / 8 };

fn line(kind: &str, uuid: &str, parent: Option<&str>, message: &Value) -> Value {
    json!({"type": kind, "uuid": uuid, "parentUuid": parent, "isSidechain": false,
           "sessionId": "s", "timestamp": "2026-12-01T10:00:00.000Z", "message": message})
}

fn prompt(uuid: &str, parent: Option<&str>) -> Value {
    line("user", uuid, parent, &json!({"role": "user", "content": format!("prompt {uuid}")}))
}

fn reply(uuid: &str, parent: &str, message: &str, calls: &[&str]) -> Value {
    let mut content = vec![json!({"type": "text", "text": format!("reply {uuid}")})];
    content.extend(calls.iter().map(|id| json!({"type": "tool_use", "id": id, "name": "Bash", "input": {}})));
    line("assistant", uuid, Some(parent), &json!({"id": message, "role": "assistant", "content": content}))
}

fn result(uuid: &str, parent: &str, call: &str, output: &str) -> Value {
    let content = json!([{"type": "tool_result", "tool_use_id": call, "content": output}]);
    line("user", uuid, Some(parent), &json!({"role": "user", "content": content}))
}

fn with(mut value: Value, extra: &Value) -> Value {
    value.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    value
}

fn write(dir: &Path, name: &str, lines: &[Value]) -> PathBuf {
    let path = dir.join(name);
    let text: String = lines.iter().map(|l| l.to_string() + "\n").collect();
    std::fs::write(&path, text).unwrap();
    path
}

fn open(paths: &[PathBuf]) -> (Transcript, u64) {
    let logs: Vec<Log> = paths.iter().map(|path| Log { path: path.clone(), end: None }).collect();
    let (transcript, token) = Transcript::open(&logs).unwrap();
    (transcript, token.unwrap())
}

fn uuids(page: &Page) -> Vec<String> {
    page.items
        .iter()
        .filter_map(|item| match item {
            Item::Line(line) => {
                let value: Value = serde_json::from_str(&line.text).unwrap();
                Some(value["uuid"].as_str().unwrap().to_owned())
            }
            Item::Hole(_) => None,
        })
        .collect()
}

fn hole(page: &Page) -> Option<u64> {
    page.items.iter().find_map(|item| if let Item::Hole(t) = item { Some(*t) } else { None })
}

/// Every shown line, read up a page at a time; and the last page read.
fn read_up(transcript: &mut Transcript, token: u64, budget: Budget) -> (Vec<String>, Page) {
    let mut shown = Vec::new();
    let mut next = Some(token);
    let mut last = Page::default();
    while let Some(token) = next {
        let page = transcript.fill(token, Direction::Up, budget).unwrap();
        assert!(page.scanned > 0, "a page reads a line");
        let mut lines = uuids(&page);
        lines.extend(shown);
        shown = lines;
        next = hole(&page);
        last = page;
    }
    (shown, last)
}

fn whole(paths: &[PathBuf]) -> (Vec<String>, Page) {
    let (mut transcript, token) = open(paths);
    read_up(&mut transcript, token, WIDE)
}

/// N turns of a prompt, a reply with a call, and its result, their ids
/// led by PREFIX, the first prompt's parent PARENT: the lines and uuids.
fn turns(prefix: &str, n: usize, parent: Option<&str>) -> (Vec<Value>, Vec<String>) {
    let mut lines = Vec::new();
    let mut parent = parent.map(str::to_owned);
    for i in 0..n {
        let id = |kind: &str| format!("{prefix}{kind}{i}");
        lines.push(prompt(&id("p"), parent.as_deref()));
        lines.push(reply(&id("a"), &id("p"), &id("m"), &[&id("t")]));
        lines.push(result(&id("r"), &id("a"), &id("t"), &"output ".repeat(20)));
        parent = Some(id("r"));
    }
    let ids = lines.iter().map(|l| l["uuid"].as_str().unwrap().to_owned()).collect();
    (lines, ids)
}

#[test]
fn the_end_comes_first_from_a_turn_start() {
    let dir = tempfile::tempdir().unwrap();
    let (lines, ids) = turns("", 30, None);
    let path = write(dir.path(), "s.jsonl", &lines);
    let (mut transcript, token) = open(std::slice::from_ref(&path));
    let page = transcript.fill(token, Direction::Up, Budget { lines: 5, bytes: 1 << 20, scan: 1 << 20 }).unwrap();
    assert!(matches!(page.items[0], Item::Hole(_)));
    assert_eq!(uuids(&page), ["p28", "a28", "r28", "p29", "a29", "r29"]);
    assert_eq!(transcript.holes(), vec![hole(&page).unwrap()]);
    let (rest, last) = read_up(&mut transcript, hole(&page).unwrap(), Budget { lines: 4, bytes: 600, scan: 600 });
    assert_eq!([rest, uuids(&page)].concat(), ids);
    assert_eq!((last.off_chain, last.lost, last.unpaired), (0, false, 0));
    assert!(transcript.holes().is_empty());
}

#[test]
fn a_rewound_branch_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let lines = [
        prompt("p1", None),
        reply("a1", "p1", "m1", &[]),
        prompt("p2", Some("a1")),
        reply("a2", "p2", "m2", &[]),
        prompt("p2b", Some("a1")),
        reply("a2b", "p2b", "m3", &[]),
    ];
    let (shown, last) = whole(&[write(dir.path(), "s.jsonl", &lines)]);
    assert_eq!(shown, ["p1", "a1", "p2b", "a2b"]);
    assert_eq!((last.off_chain, last.lost), (2, false));
}

#[test]
fn compaction_meta_and_system_lines_are_walked_through() {
    let dir = tempfile::tempdir().unwrap();
    let boundary = json!({"type": "system", "subtype": "compact_boundary", "uuid": "b", "parentUuid": null,
                          "logicalParentUuid": "a1", "content": "Conversation compacted"});
    let summary = with(line("user", "sum", Some("b"), &json!({"role": "user", "content": "Summary of before"})),
                       &json!({"isCompactSummary": true}));
    let meta = with(line("user", "meta", Some("p2"), &json!({"role": "user", "content": "<system-reminder>x"})),
                    &json!({"isMeta": true}));
    let system = json!({"type": "system", "subtype": "local_command", "uuid": "sys", "parentUuid": "meta"});
    let lines = [prompt("p1", None), reply("a1", "p1", "m1", &[]), boundary, summary, prompt("p2", Some("sum")),
                 meta, system, reply("a2", "sys", "m2", &[])];
    let (shown, last) = whole(&[write(dir.path(), "s.jsonl", &lines)]);
    assert_eq!(shown, ["p1", "a1", "sum", "p2", "a2"]);
    assert_eq!((last.off_chain, last.lost), (0, false));
}

#[test]
fn sidechains_are_not_the_conversation() {
    let dir = tempfile::tempdir().unwrap();
    let side = |uuid: &str, parent: Option<&str>| with(prompt(uuid, parent), &json!({"isSidechain": true}));
    let lines = [prompt("p1", None), side("s1", None), side("s2", Some("s1")), reply("a1", "p1", "m1", &[]), side("s3", Some("s2"))];
    let (shown, last) = whole(&[write(dir.path(), "s.jsonl", &lines)]);
    assert_eq!(shown, ["p1", "a1"]);
    assert_eq!(last.off_chain, 0);
}

#[test]
fn parallel_results_off_the_walk_are_put_back() {
    let dir = tempfile::tempdir().unwrap();
    // Claude Code names a result's parent by the line that made its call.
    let calls = [prompt("p1", None), reply("a1", "p1", "m", &["A"]), reply("a2", "a1", "m", &["B"])];
    let later = [result("rA", "a1", "A", "a"), result("rB", "a2", "B", "b"), reply("a3", "rB", "n", &[])];
    let (shown, last) = whole(&[write(dir.path(), "one.jsonl", &[&calls[..], &later[..]].concat())]);
    assert_eq!(shown, ["p1", "a1", "a2", "rA", "rB", "a3"]);
    assert_eq!(last.off_chain, 0);
    // The last line written is a result off the others' walk.
    let swapped = [result("rB", "a2", "B", "b"), result("rA", "a1", "A", "a")];
    let (shown, last) = whole(&[write(dir.path(), "two.jsonl", &[&calls[..], &swapped[..]].concat())]);
    assert_eq!(shown, ["p1", "a1", "a2", "rB", "rA"]);
    assert_eq!(last.off_chain, 0);
}

#[test]
fn a_cut_keeps_a_result_with_its_call() {
    let dir = tempfile::tempdir().unwrap();
    let lines = [prompt("p1", None), reply("a1", "p1", "m1", &["A"]), result("r1", "a1", "A", &"x".repeat(2000))];
    let path = write(dir.path(), "s.jsonl", &lines);
    let (mut transcript, token) = open(std::slice::from_ref(&path));
    let page = transcript.fill(token, Direction::Up, Budget { lines: 1, bytes: 100, scan: 100 }).unwrap();
    assert_eq!((uuids(&page), page.unpaired), (vec!["a1".to_owned(), "r1".to_owned()], 0));
    // Far past its bytes a page ends anyway, and says what it cut.
    let long = line("assistant", "big", Some("a1"), &json!({"id": "m2", "content": [{"type": "text", "text": "z".repeat(5000)}]}));
    let lines = [prompt("p1", None), reply("a1", "p1", "m1", &["A"]), long, result("r1", "big", "A", "x")];
    let (mut transcript, token) = open(&[write(dir.path(), "far.jsonl", &lines)]);
    let cut = transcript.fill(token, Direction::Up, Budget { lines: 1, bytes: 10, scan: 10 }).unwrap();
    assert_eq!((uuids(&cut), cut.unpaired), (vec!["big".to_owned(), "r1".to_owned()], 1));
}

#[test]
fn a_line_longer_than_the_budget_still_comes() {
    let dir = tempfile::tempdir().unwrap();
    let huge = "y".repeat(1 << 20);
    let lines = [prompt("p1", None), reply("a1", "p1", "m1", &[]), prompt("p2", Some("a1")),
                 reply("a2", "p2", "m2", &[]), line("user", "big", Some("a2"), &json!({"role": "user", "content": [{"type": "text", "text": huge}]}))];
    let path = write(dir.path(), "s.jsonl", &lines);
    let (mut transcript, token) = open(std::slice::from_ref(&path));
    let page = transcript.fill(token, Direction::Up, Budget { lines: 1, bytes: 1000, scan: 1000 }).unwrap();
    assert_eq!(uuids(&page), ["big"]);
    let (rest, _) = read_up(&mut transcript, hole(&page).unwrap(), Budget { lines: 1, bytes: 1000, scan: 1000 });
    assert_eq!(rest, ["p1", "a1", "p2", "a2"]);
}

#[test]
fn a_line_being_written_and_lines_past_the_end_given_are_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let (lines, ids) = turns("", 2, None);
    let path = write(dir.path(), "s.jsonl", &lines);
    let size = std::fs::metadata(&path).unwrap().len();
    let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
    std::io::Write::write_all(&mut file, br#"{"type":"user","uuid":"torn","parentUuid":"r1","mess"#).unwrap();
    assert_eq!(whole(std::slice::from_ref(&path)).0, ids);
    let first = std::fs::read_to_string(&path).unwrap().lines().take(3).map(|l| l.len() as u64 + 1).sum::<u64>();
    let (mut transcript, token) = Transcript::open(&[Log { path: path.clone(), end: Some(first + 5) }]).unwrap();
    assert_eq!(read_up(&mut transcript, token.unwrap(), WIDE).0, ids[..3]);
    let (_, none) = Transcript::open(&[Log { path, end: Some(0) }]).unwrap();
    assert!(none.is_none() && size > first);
}

#[test]
fn reading_down_from_the_start_meets_reading_up() {
    let dir = tempfile::tempdir().unwrap();
    let (lines, ids) = turns("", 20, None);
    let path = write(dir.path(), "s.jsonl", &lines);
    let (mut transcript, token) = open(std::slice::from_ref(&path));
    let head = transcript.fill(token, Direction::Down, Budget { lines: 5, bytes: 1 << 20, scan: 1 << 20 }).unwrap();
    assert_eq!(uuids(&head), ["p0", "a0", "r0", "p1", "a1", "r1"]);
    assert!(matches!(head.items.last(), Some(Item::Hole(_))) && !head.forked);
    let (rest, _) = read_up(&mut transcript, hole(&head).unwrap(), Budget { lines: 3, bytes: 500, scan: 500 });
    assert_eq!([uuids(&head), rest].concat(), ids);
}

#[test]
fn reading_down_flags_a_rewind() {
    let dir = tempfile::tempdir().unwrap();
    let lines = [prompt("p1", None), reply("a1", "p1", "m1", &[]), prompt("p2", Some("a1")), prompt("p2b", Some("a1"))];
    let (mut transcript, token) = open(&[write(dir.path(), "s.jsonl", &lines)]);
    assert!(transcript.fill(token, Direction::Down, WIDE).unwrap().forked);
}

#[test]
fn logs_follow_one_another() {
    let dir = tempfile::tempdir().unwrap();
    let first = write(dir.path(), "1.jsonl", &[prompt("p1", None), reply("a1", "p1", "m1", &[])]);
    let empty = write(dir.path(), "2.jsonl", &[]);
    // A new root, then a line naming one in the log before.
    let root = write(dir.path(), "3.jsonl", &[prompt("p2", None), reply("a2", "p2", "m2", &[])]);
    let linked = write(dir.path(), "4.jsonl", &[prompt("p2", Some("a1")), reply("a2", "p2", "m2", &[])]);
    for last in [root, linked] {
        let (shown, page) = whole(&[first.clone(), empty.clone(), last]);
        assert_eq!(shown, ["p1", "a1", "p2", "a2"]);
        assert!(!page.lost);
        let (mut transcript, token) = open(&[first.clone(), empty.clone(), write(dir.path(), "5.jsonl", &[prompt("p3", Some("a1"))])]);
        let (shown, _) = read_up(&mut transcript, token, Budget { lines: 1, bytes: 1, scan: 1 });
        assert_eq!(shown, ["p1", "a1", "p3"]);
    }
}

#[test]
fn a_line_naming_itself_ends_the_walk_there() {
    let dir = tempfile::tempdir().unwrap();
    let lines = [prompt("p1", None), reply("a1", "p1", "m1", &[]), prompt("p2", Some("p2")), reply("a2", "p2", "m2", &[])];
    let (shown, last) = whole(&[write(dir.path(), "s.jsonl", &lines)]);
    assert_eq!(shown, ["p1", "a1", "p2", "a2"]);
    assert_eq!((last.lost, last.off_chain), (false, 0));
}

#[test]
fn lines_end_a_page_with_no_turn_start() {
    let dir = tempfile::tempdir().unwrap();
    let mut lines = vec![prompt("p", None)];
    let mut parent = "p".to_owned();
    for i in 0..30 {
        lines.push(reply(&format!("a{i}"), &parent, &format!("m{i}"), &[]));
        parent = format!("a{i}");
    }
    let (mut transcript, token) = open(&[write(dir.path(), "s.jsonl", &lines)]);
    let page = transcript.fill(token, Direction::Up, Budget { lines: 4, bytes: 1 << 20, scan: 1 << 20 }).unwrap();
    assert_eq!(uuids(&page), ["a22", "a23", "a24", "a25", "a26", "a27", "a28", "a29"]);
    let page = transcript.fill(hole(&page).unwrap(), Direction::Up, Budget { lines: 100, bytes: 300, scan: 1 << 20 }).unwrap();
    assert_eq!(uuids(&page).len(), 2, "shown bytes end it");
}

#[test]
fn a_broken_tree_is_said_to_be() {
    let dir = tempfile::tempdir().unwrap();
    let lines = [prompt("p1", None), reply("a1", "p1", "m1", &[]), prompt("p2", Some("gone")), reply("a2", "p2", "m2", &[])];
    let (shown, last) = whole(&[write(dir.path(), "s.jsonl", &lines)]);
    assert_eq!(shown, ["p2", "a2"]);
    assert_eq!((last.lost, last.off_chain), (true, 2));
}

#[test]
fn a_long_abandoned_branch_takes_pages_that_show_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut lines = vec![prompt("p1", None), reply("a1", "p1", "m1", &[]), prompt("old", Some("a1"))];
    let mut parent = "old".to_owned();
    for i in 0..40 {
        lines.push(reply(&format!("x{i}"), &parent, &format!("mx{i}"), &[]));
        parent = format!("x{i}");
    }
    lines.extend([prompt("p2", Some("a1")), reply("a2", "p2", "m2", &[])]);
    let (mut transcript, token) = open(&[write(dir.path(), "s.jsonl", &lines)]);
    let budget = Budget { lines: 1, bytes: 300, scan: 300 };
    let (shown, last) = read_up(&mut transcript, token, budget);
    assert_eq!(shown, ["p1", "a1", "p2", "a2"]);
    assert_eq!(last.off_chain, 41);
}

#[test]
fn a_spent_token_names_no_hole() {
    let dir = tempfile::tempdir().unwrap();
    let (mut transcript, token) = open(&[write(dir.path(), "s.jsonl", &turns("", 3, None).0)]);
    transcript.fill(token, Direction::Up, Budget { lines: 1, bytes: 10, scan: 10 }).unwrap();
    assert_eq!(transcript.fill(token, Direction::Up, WIDE).unwrap_err(), Error::NoHole(token));
    assert_eq!(transcript.fill(77, Direction::Down, WIDE).unwrap_err(), Error::NoHole(77));
}

/// Holes filled from either side in any order show each line of the
/// conversation once, in its order.
#[test]
fn any_order_of_fills_shows_the_same_lines() {
    let dir = tempfile::tempdir().unwrap();
    let mut lines = turns("x", 12, None).0;
    // A parallel pair in the middle, its first result off the walk.
    lines.extend([prompt("q", Some("xr11")), reply("c1", "q", "mc", &["A"]), reply("c2", "c1", "mc", &["B"]),
                  result("cA", "c1", "A", "a"), result("cB", "c2", "B", "b"), reply("c3", "cB", "mc3", &[])]);
    lines.extend(turns("y", 8, Some("c3")).0);
    let path = write(dir.path(), "s.jsonl", &lines);
    let (expected, _) = whole(std::slice::from_ref(&path));
    assert_eq!(expected.len(), lines.len());
    let mut seed: u64 = 7;
    for _ in 0..200 {
        let (mut transcript, token) = open(std::slice::from_ref(&path));
        let mut pages: Vec<Item> = vec![Item::Hole(token)];
        while let Some(i) = pages.iter().position(|item| matches!(item, Item::Hole(_))) {
            let Item::Hole(token) = pages[i] else { unreachable!() };
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let direction = if seed >> 63 == 0 { Direction::Up } else { Direction::Down };
            let budget = Budget { lines: 1 + (seed >> 20) as usize % 6, bytes: 50 + (seed >> 40) % 3000, scan: 50 + (seed >> 30) % 5000 };
            let page = transcript.fill(token, direction, budget).unwrap();
            pages.splice(i..=i, page.items);
        }
        let shown: Vec<String> = uuids(&Page { items: pages, ..Page::default() });
        assert_eq!(shown, expected);
    }
}
