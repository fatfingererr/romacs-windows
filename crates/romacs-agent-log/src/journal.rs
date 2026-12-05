//! A session's `journal.jsonl`, as its supervisor writes it: one record a
//! line, the harness's own line under `out`.

use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::Path;

use memchr::memmem;

/// What ends a turn in a harness's own line: an ACP `session/prompt`
/// answer (agy), Codex's `turn/completed`, Claude's `result`.  A quote in
/// a JSON string is escaped, so none of these matches inside text.
const TURN_ENDS: [&[u8]; 3] = [b"\"id\":\"session/prompt:", b"\"method\":\"turn/completed\"", b"\"type\":\"result\""];

/// The turns the journal at PATH saw end, counted without parsing a line.
///
/// # Errors
///
/// Returns any I/O error opening or reading `path`.
pub fn count_turns(path: &Path) -> io::Result<u64> {
    // HOST(File::open, block): one read of a session's journal, asked for its turn count
    let mut reader = BufReader::with_capacity(1 << 16, File::open(path)?);
    let mut line = Vec::new();
    let mut turns = 0u64;
    while reader.read_until(b'\n', &mut line)? > 0 {
        if line.starts_with(b"{\"out\":") && TURN_ENDS.iter().any(|end| memmem::find(&line, end).is_some()) {
            turns += 1;
        }
        line.clear();
    }
    Ok(turns)
}

#[cfg(test)]
mod tests {
    use super::count_turns;

    #[test]
    fn counts_each_harness_turn_end_once() {
        let dir = std::env::temp_dir().join(format!("romacs-journal-turns-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("journal.jsonl");
        let lines = [
            r#"{"in":{"id":"session/prompt:3","method":"session/prompt"},"seq":1}"#,
            r#"{"out":{"method":"session/update","params":{"text":"\"id\":\"session/prompt:9\" \"type\":\"result\""}},"seq":2}"#,
            r#"{"out":{"id":"session/prompt:3","result":{"stopReason":"end_turn"}},"seq":3}"#,
            r#"{"out":{"id":"session/prompt:5","result":{"stopReason":"cancelled"}},"seq":4}"#,
            r#"{"out":{"id":"session/prompt:7","error":{"code":-1}},"seq":5}"#,
            r#"{"out":{"method":"turn/completed","params":{}},"seq":6}"#,
            r#"{"out":{"type":"result","subtype":"success"},"seq":7}"#,
            r#"{"out":{"type":"user","content":[{"type":"tool_result"}]},"seq":8}"#,
        ];
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        assert_eq!(count_turns(&path).unwrap(), 5);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }
}
