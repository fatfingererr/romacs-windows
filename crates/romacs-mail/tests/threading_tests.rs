//! Threading over free-text `In-Reply-To` / `References` headers: words and
//! addresses in comments must not merge unrelated threads, on bulk index,
//! incremental arrival, and the upgrade of an index threaded the old way.

use romacs_mail::db::index::index_maildir;
use romacs_mail::db::schema::open_writer;
use romacs_mail::model::MailConfig;
use rusqlite::Connection;
use std::path::Path;
use tempfile::TempDir;

fn write_msg(root: &Path, name: &str, content: &str) {
    let dir = root.join("Inbox/cur");
    std::fs::create_dir_all(&dir).expect("maildir");
    std::fs::write(dir.join(name), content).expect("fixture");
}

/// A reply in its own thread whose headers carry the free text Gnus and
/// Rmail write: a quoted date, the author's address in a comment.
fn reply(root: &Path, n: u32, topic: &str) {
    write_msg(
        root,
        &format!("{n}.root:2,S"),
        &format!(
            "Message-ID: <root-{topic}@example.org>\r\nFrom: Ann Example <ann@example.org>\r\n\
             Subject: {topic}\r\nDate: Mon, 01 Dec 2026 10:00:00 +0000\r\n\r\nStart.\r\n"
        ),
    );
    write_msg(
        root,
        &format!("{n}.reply:2,S"),
        &format!(
            "Message-ID: <reply-{topic}@example.org>\r\nFrom: Bo Example <bo@example.org>\r\n\
             In-Reply-To: Ann Example <ann@example.org>'s message of \"Mon, 01 Dec 2026\r\n 10:00:00 +0000\"\r\n\
             References: <root-{topic}@example.org> (message from Ann Example <ann@example.org> on\r\n Mon, 01 Dec 2026)\r\n\
             Subject: Re: {topic}\r\nDate: Mon, 01 Dec 2026 11:00:00 +0000\r\n\r\nReply.\r\n"
        ),
    );
}

fn config(root: &Path) -> MailConfig {
    MailConfig {
        root: root.to_string_lossy().into_owned(),
        ignore: Vec::new(),
        readonly: true,
        accounts: Vec::new(),
        extra: serde_json::Map::new(),
    }
}

fn thread_of(conn: &Connection, mid: &str) -> i64 {
    conn.query_row("SELECT thread_id FROM messages WHERE message_id = ?1", [mid], |r| r.get(0))
        .expect("message")
}

fn assert_two_threads(conn: &Connection) {
    assert_eq!(thread_of(conn, "root-alpha@example.org"), thread_of(conn, "reply-alpha@example.org"));
    assert_eq!(thread_of(conn, "root-beta@example.org"), thread_of(conn, "reply-beta@example.org"));
    assert_ne!(thread_of(conn, "reply-alpha@example.org"), thread_of(conn, "reply-beta@example.org"));
    let threads: i64 = conn.query_row("SELECT COUNT(*) FROM threads", [], |r| r.get(0)).expect("count");
    assert_eq!(threads, 2);
}

#[test]
fn free_text_headers_do_not_merge_threads() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path().join("Mail");
    reply(&root, 1, "alpha");
    let mut conn = open_writer(&tmp.path().join("index.sqlite")).expect("open");
    index_maildir(&mut conn, &config(&root), |_, _| {}).expect("bulk index");

    std::thread::sleep(std::time::Duration::from_millis(20));
    reply(&root, 2, "beta");
    index_maildir(&mut conn, &config(&root), |_, _| {}).expect("incremental index");
    assert_two_threads(&conn);
    let irt: String = conn
        .query_row("SELECT in_reply_to FROM messages WHERE message_id = 'reply-beta@example.org'", [], |r| r.get(0))
        .expect("row");
    assert_eq!(irt, "");
}

#[test]
fn thread_ids_read_every_header_and_survive_bad_bytes() {
    let raw = b"Message-ID: <c@example.org>\r\nFrom: Cy <cy@example.org>\r\nTo: Ann <ann@example.org>\r\n\
In-Reply-To: <b@example.org> (Ann \xe9crit <ann@example.org>)\r\n\
References: <a@example.org>\r\nReferences: <b@example.org>\r\n\
Subject: x\r\n\r\nBody\r\n";
    let (irt, refs) = romacs_mail::mime::parse_thread_ids(raw);
    assert_eq!(irt, ["b@example.org"]);
    assert_eq!(refs, ["a@example.org", "b@example.org"]);
}

#[test]
fn upgrade_rethreads_an_index_split_into_words() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path().join("Mail");
    let db = tmp.path().join("index.sqlite");
    reply(&root, 1, "alpha");
    reply(&root, 2, "beta");
    {
        let mut conn = open_writer(&db).expect("open");
        index_maildir(&mut conn, &config(&root), |_, _| {}).expect("index");
        // What the old parser stored, and the one thread it made of both.
        conn.execute_batch(
            "UPDATE messages SET in_reply_to = 'Ann Example''s message of \"Mon, 01 Dec 2026'
               WHERE message_id LIKE 'reply-%';
             UPDATE messages SET thread_id = (SELECT MIN(id) FROM messages);
             DELETE FROM threads;
             PRAGMA user_version = 0;",
        )
        .expect("old shape");
    }
    let conn = open_writer(&db).expect("reopen upgrades");
    assert_two_threads(&conn);
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).expect("version");
    assert_eq!(version, 1);
}

#[test]
fn upgrade_rethreads_refs_that_are_sender_addresses() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path().join("Mail");
    let db = tmp.path().join("index.sqlite");
    reply(&root, 1, "alpha");
    reply(&root, 2, "beta");
    {
        let mut conn = open_writer(&db).expect("open");
        index_maildir(&mut conn, &config(&root), |_, _| {}).expect("index");
        // Plausible-looking ids the old parser took from comments: a sender's address.
        conn.execute_batch(
            "UPDATE messages SET in_reply_to = 'ann@example.org',
                    references_ids = 'root-alpha@example.org ann@example.org'
               WHERE message_id LIKE 'reply-%';
             UPDATE messages SET thread_id = (SELECT MIN(id) FROM messages);
             DELETE FROM threads;
             PRAGMA user_version = 0;",
        )
        .expect("old shape");
    }
    let conn = open_writer(&db).expect("reopen upgrades");
    assert_two_threads(&conn);
}

#[test]
fn upgrade_rethreads_a_shared_alias_no_one_sends_from() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path().join("Mail");
    let db = tmp.path().join("index.sqlite");
    reply(&root, 1, "alpha");
    reply(&root, 2, "beta");
    {
        let mut conn = open_writer(&db).expect("open");
        index_maildir(&mut conn, &config(&root), |_, _| {}).expect("index");
        // A list alias from In-Reply-To prose: plausible, and nobody's From.
        conn.execute_batch(
            "UPDATE messages SET in_reply_to = 'devel@lists.example.org'
               WHERE message_id LIKE 'reply-%';
             UPDATE messages SET thread_id = (SELECT MIN(id) FROM messages);
             DELETE FROM threads;
             PRAGMA user_version = 0;",
        )
        .expect("old shape");
    }
    let conn = open_writer(&db).expect("reopen upgrades");
    assert_two_threads(&conn);
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).expect("version");
    assert_eq!(version, 1);
}

#[test]
fn upgrade_tries_again_when_a_file_cannot_be_read() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path().join("Mail");
    let db = tmp.path().join("index.sqlite");
    reply(&root, 1, "alpha");
    reply(&root, 2, "beta");
    {
        let mut conn = open_writer(&db).expect("open");
        index_maildir(&mut conn, &config(&root), |_, _| {}).expect("index");
        conn.execute_batch(
            "UPDATE messages SET in_reply_to = 'message of ann@example.org' WHERE message_id LIKE 'reply-%';
             UPDATE files SET path = path || '.gone'
               WHERE message_id = (SELECT id FROM messages WHERE message_id = 'reply-alpha@example.org');
             PRAGMA user_version = 0;",
        )
        .expect("old shape");
    }
    let conn = open_writer(&db).expect("reopen upgrades");
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).expect("version");
    assert_eq!(version, 0, "an unread file leaves the upgrade to the next start");
    let kept: String = conn
        .query_row("SELECT in_reply_to FROM messages WHERE message_id = 'reply-alpha@example.org'", [], |r| r.get(0))
        .expect("row");
    assert_eq!(kept, "message of", "its row is left for the retry, less the author's address");
}

#[test]
fn tree_rows_depths_snippets_and_single_message_show() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path().join("Mail");
    reply(&root, 1, "alpha");
    write_msg(
        &root,
        "3.side:2,",
        "Message-ID: <side@example.org>\r\nFrom: Cy Example <cy@example.org>\r\n\
         In-Reply-To: <root-alpha@example.org>\r\nReferences: <root-alpha@example.org>\r\n\
         Subject: Different topic now\r\nDate: Mon, 01 Dec 2026 12:00:00 +0000\r\n\r\n\
         Ann Example <ann@example.org> writes:\r\n\r\n> Start.\r\n\r\nA side point.\r\n-- \r\nCy\r\n",
    );
    let mut conn = open_writer(&tmp.path().join("index.sqlite")).expect("open");
    index_maildir(&mut conn, &config(&root), |_, _| {}).expect("index");
    let thread = thread_of(&conn, "root-alpha@example.org");

    let tree = romacs_mail::db::tree::thread_tree(&conn, thread).expect("tree");
    let snippets = romacs_mail::db::tree::read_snippets(&tree.files, 1 << 20);
    let shape: Vec<(&str, usize, &str, bool)> = tree
        .rows
        .iter()
        .map(|r| (r.name.as_str(), r.depth, snippets[&r.id.to_string()].as_str().unwrap(), r.subject_changed))
        .collect();
    assert_eq!(
        shape,
        [
            ("Ann Example", 0, "Start.", true),
            ("Bo Example", 1, "Reply.", false),
            ("Cy Example", 1, "A side point.", true),
        ]
    );
    let rows = &tree.rows;
    assert_eq!(rows[1].parent, Some(rows[0].id));
    assert!(rows[2].tags.iter().any(|t| t == "unread"));

    let one = romacs_mail::db::show::show_message(&conn, rows[2].id, &tmp.path().join("tmp")).expect("show");
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].id, rows[2].id);
}

#[test]
fn tag_counts_agree_with_count() {
    use romacs_mail::db::eval::Clock;
    use romacs_mail::db::search::execute_count;
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path().join("Mail");
    reply(&root, 1, "alpha");
    reply(&root, 2, "beta");
    reply(&root, 3, "gamma");
    let mut conn = open_writer(&tmp.path().join("index.sqlite")).expect("open");
    index_maildir(&mut conn, &config(&root), |_, _| {}).expect("index");
    let mut tag = |query: &str, add: &[&str]| {
        let add: Vec<String> = add.iter().map(|t| (*t).to_owned()).collect();
        romacs_mail::db::tag::apply_tags(&mut conn, query, &add, &[], 0, 0, true).expect("tag");
    };
    tag("subject:alpha", &["project", "spam"]);
    tag("subject:beta", &["project"]);
    tag("subject:gamma", &["deleted", "spam"]);

    let counts = romacs_mail::db::tags::tag_counts(&conn, None, 0, 0).expect("tags");
    assert!(counts.iter().any(|c| c.tag == "project"));
    for c in &counts {
        let want = execute_count(&conn, None, &format!("tag:{}", c.tag), Clock { now: 0, utc_offset: 0 }).expect("count");
        assert_eq!(c.threads, want, "tag {}", c.tag);
    }
    assert_eq!(romacs_mail::db::tags::folders(&conn).expect("folders"), ["Inbox"]);
}

/// A reply whose headers name the parent's author as a bare `<addr>`, as VM
/// and some list software write: the author is not among its own From,
/// To or Cc, but is the sender of indexed mail.
fn author_reply(root: &Path, n: u32, topic: &str) {
    write_msg(
        root,
        &format!("{n}.root:2,S"),
        &format!(
            "Message-ID: <root-{topic}@example.org>\r\nFrom: Ann Example <ann@example.org>\r\n\
             Subject: {topic}\r\nDate: Mon, 01 Dec 2026 10:00:00 +0000\r\n\r\nStart.\r\n"
        ),
    );
    write_msg(
        root,
        &format!("{n}.reply:2,S"),
        &format!(
            "Message-ID: <reply-{topic}@example.org>\r\nFrom: Bo Example <bo@example.org>\r\n\
             To: list@example.org\r\n\
             In-Reply-To: <ann@example.org> Monday, 1 December 2026 10:00:00 +0000\r\n\
             References: <root-{topic}@example.org> <ann@example.org>\r\n\
             Subject: Re: {topic}\r\nDate: Mon, 01 Dec 2026 11:00:00 +0000\r\n\r\nReply.\r\n"
        ),
    );
}

#[test]
fn bare_author_addresses_do_not_merge_threads() {
    let bulk = TempDir::new().expect("tempdir");
    let root = bulk.path().join("Mail");
    author_reply(&root, 1, "alpha");
    author_reply(&root, 2, "beta");
    let mut conn = open_writer(&bulk.path().join("index.sqlite")).expect("open");
    index_maildir(&mut conn, &config(&root), |_, _| {}).expect("bulk index");
    assert_two_threads(&conn);

    let inc = TempDir::new().expect("tempdir");
    let root = inc.path().join("Mail");
    author_reply(&root, 1, "alpha");
    let mut conn = open_writer(&inc.path().join("index.sqlite")).expect("open");
    index_maildir(&mut conn, &config(&root), |_, _| {}).expect("bulk index");
    std::thread::sleep(std::time::Duration::from_millis(20));
    author_reply(&root, 2, "beta");
    index_maildir(&mut conn, &config(&root), |_, _| {}).expect("incremental index");
    assert_two_threads(&conn);
    let (irt, refs): (String, String) = conn
        .query_row(
            "SELECT in_reply_to, references_ids FROM messages WHERE message_id = 'reply-beta@example.org'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("row");
    assert_eq!((irt.as_str(), refs.as_str()), ("", "root-beta@example.org"));
}
