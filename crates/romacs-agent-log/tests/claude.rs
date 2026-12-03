//! Claude transcripts read in pages, in the file's order: the end first,
//! holes filled from either side, rewinds marked.  Every log here is made by
//! the test, in Claude Code's line shapes.

use std::path::{Path, PathBuf};

use romacs_agent_log::{Budget, Direction, Error, Item, Log, Page, Transcript};
use serde_json::{Value, json};

const WIDE: Budget = Budget { lines: usize::MAX / 4, bytes: u64::MAX / 8, scan: u64::MAX / 8 };
const TIGHT: Budget = Budget { lines: 1, bytes: 1, scan: 1 };
/// How `items` writes a rewind's mark.
const REWOUND: &str = "<rewound>";
/// The caller's token for a transcript's hole: the largest fixnum, which
/// the crate hands back as it was given.
const TOKEN: u64 = (1 << 61) - 1;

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

fn progress(uuid: &str, parent: &str) -> Value {
    json!({"type": "progress", "uuid": uuid, "parentUuid": parent, "data": {"type": "hook_progress"}})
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
    let (transcript, token) = Transcript::open(&logs, TOKEN).unwrap();
    assert_eq!(token, Some(TOKEN));
    (transcript, TOKEN)
}

/// A page's lines by uuid (`?` for none) and its rewinds' marks.
fn items(page: &Page) -> Vec<String> {
    page.items
        .iter()
        .filter_map(|item| match item {
            Item::Line(line) => {
                let value: Value = serde_json::from_str(&line.text).unwrap();
                Some(value["uuid"].as_str().unwrap_or("?").to_owned())
            }
            Item::Rewound => Some(REWOUND.to_owned()),
            Item::Hole(_) => None,
        })
        .collect()
}

fn uuids(page: &Page) -> Vec<String> {
    items(page).into_iter().filter(|item| item != REWOUND).collect()
}

fn hole(page: &Page) -> Option<u64> {
    page.items.iter().find_map(|item| if let Item::Hole(t) = item { Some(*t) } else { None })
}

/// Every item, read up a page at a time; and the last page read.
fn read_up(transcript: &mut Transcript, token: u64, budget: Budget) -> (Vec<String>, Page) {
    let mut shown = Vec::new();
    let mut next = Some(token);
    let mut last = Page::default();
    while let Some(token) = next {
        let page = transcript.fill(token, Direction::Up, budget).unwrap();
        assert!(page.scanned > 0, "a page reads");
        shown = [items(&page), shown].concat();
        next = hole(&page);
        last = page;
    }
    (shown, last)
}

/// Every item, read up in one page; and that page.
fn whole(paths: &[PathBuf]) -> (Vec<String>, Page) {
    let (mut transcript, token) = open(paths);
    read_up(&mut transcript, token, WIDE)
}

/// Every item, read down in one page.
fn forward(paths: &[PathBuf]) -> Vec<String> {
    let (mut transcript, token) = open(paths);
    items(&transcript.fill(token, Direction::Down, WIDE).unwrap())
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

fn strings(names: &[&str]) -> Vec<String> {
    names.iter().map(|&name| name.to_owned()).collect()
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
    assert_eq!((transcript.hole(), hole(&page)), (Some(token), Some(token)));
    let (rest, last) = read_up(&mut transcript, hole(&page).unwrap(), Budget { lines: 4, bytes: 600, scan: 600 });
    assert_eq!([rest, uuids(&page)].concat(), ids);
    assert_eq!((last.unpaired, last.torn, last.writing), (0, 0, false));
    assert_eq!(transcript.hole(), None);
}

#[test]
fn a_rewind_is_marked_and_both_branches_are_shown() {
    let dir = tempfile::tempdir().unwrap();
    let lines = [
        prompt("p", None),
        reply("a", "p", "m", &[]),
        prompt("old", Some("a")),
        reply("old-a", "old", "old-m", &[]),
        prompt("new", Some("a")),
        reply("new-a", "new", "new-m", &[]),
    ];
    let path = write(dir.path(), "rewind.jsonl", &lines);
    let expected = strings(&["p", "a", "old", "old-a", REWOUND, "new", "new-a"]);
    assert_eq!(whole(std::slice::from_ref(&path)).0, expected);
    assert_eq!(forward(std::slice::from_ref(&path)), expected);
    // Each turn on a page of its own, down (Sol's LOG-02) and up.
    let budget = Budget { lines: 1, bytes: 1 << 20, scan: 1 << 20 };
    let (mut transcript, token) = open(std::slice::from_ref(&path));
    let head = transcript.fill(token, Direction::Down, budget).unwrap();
    let old = transcript.fill(hole(&head).unwrap(), Direction::Down, budget).unwrap();
    let new = transcript.fill(hole(&old).unwrap(), Direction::Down, budget).unwrap();
    assert_eq!((items(&old), items(&new)), (strings(&["old", "old-a"]), strings(&[REWOUND, "new", "new-a"])));
    let (mut transcript, token) = open(std::slice::from_ref(&path));
    assert_eq!(read_up(&mut transcript, token, budget).0, expected);
}

#[test]
fn compaction_meta_system_and_progress_lines_mark_no_rewind() {
    let dir = tempfile::tempdir().unwrap();
    let boundary = json!({"type": "system", "subtype": "compact_boundary", "uuid": "b", "parentUuid": null,
                          "logicalParentUuid": "a1", "content": "Conversation compacted"});
    let summary = with(line("user", "sum", Some("b"), &json!({"role": "user", "content": "Summary of before"})),
                       &json!({"isCompactSummary": true}));
    let meta = with(line("user", "meta", Some("p2"), &json!({"role": "user", "content": "<system-reminder>x"})),
                    &json!({"isMeta": true}));
    let system = json!({"type": "system", "subtype": "local_command", "uuid": "sys", "parentUuid": "meta"});
    // Progress is never a link: the next prompt names the reply before it.
    let lines = [prompt("p1", None), reply("a1", "p1", "m1", &[]), boundary, summary, prompt("p2", Some("sum")),
                 meta, system, reply("a2", "sys", "m2", &[]), progress("g", "a2"), prompt("p3", Some("a2"))];
    let path = write(dir.path(), "s.jsonl", &lines);
    let expected = strings(&["p1", "a1", "sum", "p2", "a2", "p3"]);
    assert_eq!(whole(std::slice::from_ref(&path)).0, expected);
    assert_eq!(forward(&[path]), expected);
}

#[test]
fn sidechains_are_not_shown_nor_links() {
    let dir = tempfile::tempdir().unwrap();
    let side = |uuid: &str, parent: Option<&str>| with(prompt(uuid, parent), &json!({"isSidechain": true}));
    let lines = [prompt("p1", None), side("s1", None), reply("a1", "p1", "m1", &[]), side("s2", Some("s1")),
                 prompt("p2", Some("a1"))];
    let path = write(dir.path(), "s.jsonl", &lines);
    assert_eq!(whole(std::slice::from_ref(&path)).0, ["p1", "a1", "p2"]);
    assert_eq!(forward(&[path]), ["p1", "a1", "p2"]);
}

/// Sol's LOG-01: B's result before A's, the next reply naming B's.
fn parallel_b_before_a(output_a: &str) -> [Value; 6] {
    [
        prompt("p", None),
        reply("c1", "p", "m", &["A"]),
        reply("c2", "c1", "m", &["B"]),
        result("rB", "c2", "B", "b"),
        result("rA", "c1", "A", output_a),
        reply("tail", "rB", "n", &[]),
    ]
}

#[test]
fn parallel_results_stay_where_they_were_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(dir.path(), "p.jsonl", &parallel_b_before_a("a"));
    let expected = strings(&["p", "c1", "c2", "rB", "rA", "tail"]);
    assert_eq!(whole(std::slice::from_ref(&path)).0, expected);
    assert_eq!(forward(std::slice::from_ref(&path)), expected);
    for last in [Direction::Up, Direction::Down] {
        let (mut transcript, token) = open(std::slice::from_ref(&path));
        let tail = transcript.fill(token, Direction::Up, TIGHT).unwrap();
        assert_eq!(uuids(&tail), ["tail"]);
        let middle = transcript.fill(hole(&tail).unwrap(), Direction::Up, TIGHT).unwrap();
        assert_eq!(middle.unpaired, 0, "the results' calls come with them");
        let head = match hole(&middle) {
            Some(token) => transcript.fill(token, last, WIDE).unwrap(),
            None => Page::default(),
        };
        assert_eq!([items(&head), items(&middle), items(&tail)].concat(), expected);
    }
}

#[test]
fn a_cut_keeps_a_result_with_its_call() {
    let dir = tempfile::tempdir().unwrap();
    let lines = [prompt("p1", None), reply("a1", "p1", "m1", &["A"]), result("r1", "a1", "A", &"x".repeat(2000))];
    let path = write(dir.path(), "s.jsonl", &lines);
    let (mut transcript, token) = open(std::slice::from_ref(&path));
    let page = transcript.fill(token, Direction::Up, Budget { lines: 1, bytes: 100, scan: 100 }).unwrap();
    assert_eq!((uuids(&page), page.unpaired), (strings(&["a1", "r1"]), 0));
    // A line past what a page may read ends it anyway, and it says what it cut.
    let long = line("assistant", "big", Some("a1"), &json!({"id": "m2", "content": [{"type": "text", "text": "z".repeat(300_000)}]}));
    let lines = [prompt("p1", None), reply("a1", "p1", "m1", &["A"]), long, result("r1", "big", "A", "x")];
    let (mut transcript, token) = open(&[write(dir.path(), "far.jsonl", &lines)]);
    let cut = transcript.fill(token, Direction::Up, Budget { lines: 1, bytes: 10, scan: 10 }).unwrap();
    assert_eq!((uuids(&cut), cut.unpaired), (strings(&["r1"]), 1));
    let (rest, _) = read_up(&mut transcript, hole(&cut).unwrap(), Budget { lines: 1, bytes: 10, scan: 10 });
    assert_eq!(rest, ["p1", "a1", "big"]);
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
fn a_line_being_written_is_passed_over_and_said() {
    let dir = tempfile::tempdir().unwrap();
    let (lines, ids) = turns("", 2, None);
    let path = write(dir.path(), "s.jsonl", &lines);
    let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
    std::io::Write::write_all(&mut file, br#"{"type":"user","uuid":"torn","parentUuid":"r1","mess"#).unwrap();
    let (shown, last) = whole(std::slice::from_ref(&path));
    assert_eq!((shown, last.writing), (ids.clone(), true));
    let (mut transcript, token) = open(std::slice::from_ref(&path));
    let page = transcript.fill(token, Direction::Down, WIDE).unwrap();
    assert_eq!((uuids(&page), page.writing), (ids.clone(), true));
    // An end given inside a line: the line is not the snapshot's.
    let first = std::fs::read_to_string(&path).unwrap().lines().take(3).map(|l| l.len() as u64 + 1).sum::<u64>();
    let (mut transcript, token) = Transcript::open(&[Log { path: path.clone(), end: Some(first + 5) }], TOKEN).unwrap();
    assert_eq!(read_up(&mut transcript, token.unwrap(), WIDE).0, ids[..3]);
    let (_, none) = Transcript::open(&[Log { path, end: Some(0) }], TOKEN).unwrap();
    assert!(none.is_none());
}

/// Sol's freeze check: a hole reads the snapshot it was opened on.
#[test]
fn an_open_hole_completes_the_original_snapshot_after_an_append() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let path = write(dir.path(), "live.jsonl", &[prompt("p", None), reply("a", "p", "m", &[])]);
    let line = prompt("live", Some("a")).to_string();
    let (first, rest) = line.as_bytes().split_at(10);
    let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
    file.write_all(first).unwrap();
    let (mut transcript, token) = open(std::slice::from_ref(&path));
    let tail = transcript.fill(token, Direction::Up, TIGHT).unwrap();
    assert!(tail.writing);
    file.write_all(rest).unwrap();
    file.write_all(b"\n").unwrap();
    let head = transcript.fill(hole(&tail).unwrap(), Direction::Down, WIDE).unwrap();
    assert_eq!([uuids(&head), uuids(&tail)].concat(), ["p", "a"]);
    assert_eq!(whole(&[path]).0, ["p", "a", "live"]);
}

#[test]
fn reading_down_from_the_start_meets_reading_up() {
    let dir = tempfile::tempdir().unwrap();
    let (lines, ids) = turns("", 20, None);
    let path = write(dir.path(), "s.jsonl", &lines);
    let (mut transcript, token) = open(std::slice::from_ref(&path));
    let head = transcript.fill(token, Direction::Down, Budget { lines: 5, bytes: 1 << 20, scan: 1 << 20 }).unwrap();
    assert_eq!(uuids(&head), ["p0", "a0", "r0", "p1", "a1", "r1"]);
    assert!(matches!(head.items.last(), Some(Item::Hole(_))));
    let (rest, _) = read_up(&mut transcript, hole(&head).unwrap(), Budget { lines: 3, bytes: 500, scan: 500 });
    assert_eq!([uuids(&head), rest].concat(), ids);
}

#[test]
fn logs_follow_one_another_and_no_rewind_is_told_across_them() {
    let dir = tempfile::tempdir().unwrap();
    let first = write(dir.path(), "1.jsonl", &[prompt("p1", None), reply("a1", "p1", "m1", &[])]);
    let empty = write(dir.path(), "2.jsonl", &[]);
    let root = write(dir.path(), "3.jsonl", &[prompt("p2", None), reply("a2", "p2", "m2", &[])]);
    let other = write(dir.path(), "4.jsonl", &[prompt("p2", Some("elsewhere")), reply("a2", "p2", "m2", &[])]);
    for last in [root, other] {
        let paths = [first.clone(), empty.clone(), last];
        assert_eq!(whole(&paths).0, ["p1", "a1", "p2", "a2"]);
        assert_eq!(forward(&paths), ["p1", "a1", "p2", "a2"]);
        let (mut transcript, token) = open(&paths);
        assert_eq!(read_up(&mut transcript, token, TIGHT).0, ["p1", "a1", "p2", "a2"]);
    }
}

#[test]
fn a_parent_no_line_before_has_is_marked_either_way() {
    let dir = tempfile::tempdir().unwrap();
    // Sol's LOG-06: a line with no uuid, the next prompt naming one; then
    // a prompt naming itself.
    let mut broken = reply("gone", "a1", "broken", &[]);
    broken.as_object_mut().unwrap().remove("uuid");
    let lines = [prompt("p1", None), reply("a1", "p1", "m1", &[]), broken, prompt("p2", Some("gone")),
                 reply("a2", "p2", "m2", &[]), prompt("p3", Some("p3"))];
    let path = write(dir.path(), "broken.jsonl", &lines);
    let expected = strings(&["p1", "a1", "?", REWOUND, "p2", "a2", REWOUND, "p3"]);
    assert_eq!(whole(std::slice::from_ref(&path)).0, expected);
    assert_eq!(forward(std::slice::from_ref(&path)), expected);
    let (mut transcript, token) = open(std::slice::from_ref(&path));
    let budget = Budget { lines: 2, bytes: 1 << 20, scan: 1 << 20 };
    let head = transcript.fill(token, Direction::Down, budget).unwrap();
    assert_eq!(items(&head), ["p1", "a1", "?"]);
    let (rest, _) = read_up(&mut transcript, hole(&head).unwrap(), budget);
    assert_eq!([items(&head), rest].concat(), expected);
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

/// Sol's LOG-03, under file order: a hidden row between two blocks of one
/// message is never shown, and the blocks may fall on two pages (each is
/// drawn as its own line).
#[test]
fn hidden_rows_inside_a_message_are_passed_over() {
    let dir = tempfile::tempdir().unwrap();
    let side = with(prompt("side", None), &json!({"isSidechain": true}));
    let lines = [prompt("p", None), reply("a1", "p", "same", &[]), side, reply("a2", "a1", "same", &[])];
    let path = write(dir.path(), "blocks.jsonl", &lines);
    let (mut transcript, token) = open(std::slice::from_ref(&path));
    let (shown, _) = read_up(&mut transcript, token, Budget { lines: 50, bytes: 1 << 20, scan: 1 });
    assert_eq!(shown, ["p", "a1", "a2"]);
}

/// The store's `replace(token, page)`: a page names its own hole's token
/// for what it left, and nothing else; once all is read, no hole has it.
#[test]
fn a_hole_keeps_its_token_until_all_of_it_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let (mut transcript, token) = open(&[write(dir.path(), "s.jsonl", &turns("", 3, None).0)]);
    assert_eq!(transcript.fill(77, Direction::Down, WIDE).unwrap_err(), Error::NoHole(77));
    let page = transcript.fill(token, Direction::Up, Budget { lines: 1, bytes: 10, scan: 10 }).unwrap();
    assert_eq!(hole(&page), Some(token));
    let page = transcript.fill(token, Direction::Down, WIDE).unwrap();
    assert_eq!((hole(&page), transcript.hole()), (None, None));
    assert_eq!(transcript.fill(token, Direction::Up, WIDE).unwrap_err(), Error::NoHole(token));
}

/// A log with each thing a page must keep in its place: a rewind, a
/// parallel group written out of order, a compaction, sidechain, meta and
/// progress lines, a hidden row inside a message, and a torn line.
fn mixed_log(dir: &Path) -> PathBuf {
    let mut lines = turns("x", 6, None).0;
    lines.extend([prompt("q", Some("xr5")), reply("c1", "q", "mc", &["A"]), reply("c2", "c1", "mc", &["B"]),
                  result("cB", "c2", "B", "b"), result("cA", "c1", "A", "a"), reply("c3", "cB", "mc3", &[])]);
    lines.extend([prompt("old", Some("c3")), reply("old-a", "old", "mo", &[]), progress("g1", "old-a")]);
    lines.extend([prompt("new", Some("c3")), reply("n1", "new", "mn", &[]),
                  with(prompt("side", None), &json!({"isSidechain": true})), reply("n2", "n1", "mn", &[])]);
    lines.extend([json!({"type": "system", "subtype": "compact_boundary", "uuid": "b", "parentUuid": null,
                         "logicalParentUuid": "n2"}),
                  with(line("user", "sum", Some("b"), &json!({"content": "Summary"})), &json!({"isCompactSummary": true})),
                  with(line("user", "meta", Some("sum"), &json!({"content": "<x>"})), &json!({"isMeta": true}))]);
    lines.extend(turns("y", 5, Some("meta")).0);
    let path = write(dir, "mixed.jsonl", &lines);
    let text = std::fs::read_to_string(&path).unwrap().replacen("\n{", "\nnot json\n{", 1);
    std::fs::write(&path, text).unwrap();
    path
}

/// Holes filled from either side in any order give, put together, the
/// items one pass down gives.
#[test]
fn any_order_of_fills_gives_the_one_pass_order() {
    let dir = tempfile::tempdir().unwrap();
    let path = mixed_log(dir.path());
    let expected = forward(std::slice::from_ref(&path));
    assert_eq!(expected.iter().filter(|item| *item == REWOUND).count(), 1);
    assert_eq!(expected.len(), 6 * 3 + 6 + 2 + 3 + 1 + 15 + 1);
    assert_eq!(whole(std::slice::from_ref(&path)).0, expected);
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
            assert!(page.items.iter().filter(|item| matches!(item, Item::Hole(_))).all(|item| *item == Item::Hole(TOKEN)));
            pages.splice(i..=i, page.items);
        }
        assert_eq!(items(&Page { items: pages, ..Page::default() }), expected);
    }
}

#[cfg(target_os = "linux")]
mod io_bounds {
    use super::*;

    /// Bytes this thread has read, buffered positional reads included.
    fn thread_rchar() -> u64 {
        std::fs::read_to_string("/proc/thread-self/io")
            .unwrap()
            .lines()
            .find_map(|line| line.strip_prefix("rchar: "))
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    }

    /// Sol's LOG-04, first: a long record being written is not scanned
    /// for its start, by opening or by the first page.
    #[test]
    fn opening_a_partial_tail_has_bounded_io() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = write(dir.path(), "partial.jsonl", &[prompt("p", None)]);
        let mut log = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        log.write_all(br#"{"type":"user","uuid":"big","message":{"content":""#).unwrap();
        log.write_all(&vec![b'x'; 8 << 20]).unwrap();
        let before = thread_rchar();
        let (mut transcript, token) = Transcript::open(&[Log { path, end: None }], TOKEN).unwrap();
        assert!(thread_rchar() - before < 1 << 20);
        let before = thread_rchar();
        let budget = Budget { lines: 20, bytes: 64 << 10, scan: 256 << 10 };
        let page = transcript.fill(token.unwrap(), Direction::Up, budget).unwrap();
        let read = thread_rchar() - before;
        assert!(read < 2 << 20 && page.scanned <= read, "read {read}, reported {}", page.scanned);
        assert!(uuids(&page).is_empty() && hole(&page).is_some() && page.writing);
    }

    /// Sol's LOG-04, second: a large record above a page's edge is not read.
    #[test]
    fn excluded_lookahead_has_bounded_io() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(dir.path(), "whole.jsonl", &[
            prompt("p", None),
            reply("c", "p", "m", &["A"]),
            result("big", "c", "A", &"x".repeat(8 << 20)),
            reply("tail", "big", "n", &[]),
        ]);
        let (mut transcript, token) = open(&[path]);
        let before = thread_rchar();
        let page = transcript.fill(token, Direction::Up, TIGHT).unwrap();
        let actual = thread_rchar() - before;
        assert_eq!(uuids(&page), ["tail"]);
        assert!(actual < 1 << 20 && page.scanned <= actual, "read {actual}, reported {}", page.scanned);
    }

    /// The first two pages read the same, and say so, whatever the log's size.
    #[test]
    fn the_first_pages_read_the_same_whatever_the_log_size() {
        let dir = tempfile::tempdir().unwrap();
        let budget = Budget { lines: 10, bytes: 32 << 10, scan: 4 << 20 };
        let mut reads = Vec::new();
        for megabytes in [1, 8, 32] {
            let filler = result("fill", "none", "none", &"f".repeat(4000));
            let mut lines: Vec<Value> = std::iter::repeat_n(filler, megabytes * 256).collect();
            lines.extend(turns("z", 40, None).0);
            let path = write(dir.path(), &format!("{megabytes}.jsonl"), &lines);
            let before = thread_rchar();
            let (mut transcript, token) = open(&[path]);
            let page = transcript.fill(token, Direction::Up, budget).unwrap();
            let next = transcript.fill(hole(&page).unwrap(), Direction::Up, budget).unwrap();
            reads.push((thread_rchar() - before, page.scanned, uuids(&page).len(), next.scanned));
        }
        assert!(reads.iter().all(|r| (r.1, r.2, r.3) == (reads[0].1, reads[0].2, reads[0].3)), "{reads:?}");
        assert!(reads.iter().all(|r| r.0 < 1 << 20), "{reads:?}");
    }
}
