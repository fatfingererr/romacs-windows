//! Unit and integration tests for `romacs-mail`:
//! MIME/HTML parsing, query compiler, recipient allowlist, Maildir flag renames,
//! threading, incremental rescan, `import-notmuch`, and live Unix-socket JSON-RPC daemon.

use romacs_mail::client::MailClient;
use romacs_mail::db::fast_index::FastIndex;
use romacs_mail::db::index::{index_maildir, index_sent_file};
use romacs_mail::db::notmuch::{import_notmuch_dump, parse_notmuch_dump_line};
use romacs_mail::db::schema::open_writer;
use romacs_mail::db::eval::Clock;
use romacs_mail::db::search::{execute_count, execute_search, read_thread_page, read_thread_page_after};
use romacs_mail::db::show::{extract_message_part, show_thread};
use romacs_mail::db::tag::{apply_tags, apply_tags_shown};
use romacs_mail::maildir::{
    IgnoreSet, plan_flag_rename, resolve_sent_folder, tags_from_maildir_flags,
    write_sent_maildir_copy,
};
use romacs_mail::mime::normalize_address;
use romacs_mail::mime::html::html_to_text;
use romacs_mail::mime::{extract_part, parse_for_index, parse_for_show};
use romacs_mail::model::{MAX_INLINE_BODY_BYTES, MAX_LINE_BYTES, MailConfig};
use romacs_mail::net::{NetError, allow_recipients};
use romacs_mail::query::compiler::{CompiledSearch, compile_message_where, compile_search};
use romacs_mail::query::date::{days_from_civil, parse_date_range, parse_utc_offset_hhmm};
use romacs_mail::query::parser::{Expr, Term, parse_query};
use romacs_mail::server::{ServerPaths, start_server};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Cursor, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn write_msg(dir: &Path, subdir: &str, name: &str, content: &str) -> PathBuf {
    let target_dir = dir.join(subdir);
    std::fs::create_dir_all(&target_dir).expect("create maildir subdir");
    let path = target_dir.join(name);
    std::fs::write(&path, content.as_bytes()).expect("write mail fixture");
    path
}

#[test]
fn allow_recipients_enforces_allowlist() {
    let any = vec!["anyone@example.org".to_owned()];
    assert!(allow_recipients(None, &any).is_ok());

    let env = Some("alice@example.com, Bob <BOB@example.org>");
    let ok_rcpts = vec![
        "Alice <alice@example.com>".to_owned(),
        "bob@example.org".to_owned(),
    ];
    assert!(allow_recipients(env, &ok_rcpts).is_ok());

    let bad_rcpts = vec![
        "alice@example.com".to_owned(),
        "stranger@evil.test".to_owned(),
    ];
    let err = allow_recipients(env, &bad_rcpts).unwrap_err();
    let mail_err: romacs_mail::model::MailError = NetError::refused(&err).into();
    assert_eq!(mail_err.kind(), "refused");

    let empty_err = allow_recipients(Some("  , "), &["alice@example.com".to_owned()]).unwrap_err();
    assert_eq!(empty_err.disallowed, vec!["alice@example.com".to_owned()]);

    let invalid_err = allow_recipients(env, &["not-an-email".to_owned()]).unwrap_err();
    assert_eq!(invalid_err.disallowed, vec!["not-an-email".to_owned()]);

    assert_eq!(
        normalize_address("\"Display Name\" <User@Example.NET>"),
        Some("user@example.net".into())
    );
}

#[test]
fn mime_html_rfc2047_greek_mixed_footer_and_boundary_prefixes() {
    // HTML-to-text: entities, bare '<', self-closing <style/>, unclosed <head>, UTF-8 near '&'.
    let html = "<html><head><title>X</title><style>body{color:red}</style></head>\
                <body><style/><h1>Hello &amp; Welcome &euro; &rarr; &reg;</h1>\
                <p>Math: a < 5 and b < c<br>Line 2 &mdash; ok</p>\
                <script>alert('no')</script><ul><li>Item A</li></ul></body></html>";
    let text = html_to_text(html);
    assert!(text.contains("Hello & Welcome \u{20AC} -> (R)"));
    assert!(text.contains("Math: a < 5 and b < c"));
    assert!(text.contains("Line 2 -- ok"));
    assert!(text.contains("- Item A"));
    assert!(!text.contains("color:red"));
    assert!(!text.contains("alert"));

    // Unclosed <head> recovers at <body>, bare '<' at end never truncates, multi-byte near '&' safe.
    assert!(html_to_text("<head><title>T<body>Keep me &óóóóóóóóóóóóó; <").contains("Keep me"));

    // Review #7: multipart/mixed containing [text/html body, text/plain footer] keeps HTML body.
    let mixed_html_footer = concat!(
        "Message-ID: <mixed@example.test>\r\n",
        "From: List <list@example.test>\r\n",
        "Subject: =?UTF-8?B?zpHOu867?= =?UTF-8?B?zrHOs86u?=\r\n", // Greek "Αλλαγή"
        "Date: Sat, 05 Dec 2026 06:30:00 +0200\r\n",
        "Content-Type: multipart/mixed; boundary=\"=_Part_1\"\r\n\r\n",
        "--=_Part_1\r\n",
        "Content-Type: multipart/alternative; boundary=\"=_Part_1_2\"\r\n\r\n",
        "--=_Part_1_2\r\n",
        "Content-Type: text/html; charset=utf-8\r\n\r\n",
        "<p>Main HTML content</p>\r\n",
        "--=_Part_1_2--\r\n",
        "--=_Part_1\r\n",
        "Content-Type: text/plain; charset=utf-8\r\n\r\n",
        "--- Unsubscribe footer ---\r\n",
        "--=_Part_1--\r\n"
    );
    let idx = parse_for_index(mixed_html_footer.as_bytes());
    assert_eq!(idx.subject, "Αλλαγή");
    assert!(idx.date.is_some());
    assert!(idx.body_text.contains("Main HTML content"), "HTML body lost: {:?}", idx.body_text);
    assert!(idx.body_text.contains("Unsubscribe footer"));

    // Review #9a: Greek UTF-8 split mid-codepoint across adjacent RFC 2047 Q-encoded words.
    // "Καλημέρα" first char 'Κ' = 0xCE 0x9A split across two words.
    let split_greek = concat!(
        "Message-ID: <greek@example.test>\r\n",
        "Subject: =?UTF-8?Q?=CE?= =?UTF-8?Q?=9A=CE=B1=CE=BB=CE=B7=CE=BC=CE=AD=CF=81=CE=B1?=\r\n\r\n",
        "hi\r\n"
    );
    let idx_greek = parse_for_index(split_greek.as_bytes());
    assert_eq!(idx_greek.subject, "Καλημέρα");
}

#[test]
fn mime_multipart_attachments_and_crypto_flags() {
    let raw = concat!(
        "Message-ID: <m1@example.test>\r\n",
        "From: Alice <alice@example.test>\r\n",
        "To: Bob <bob@example.test>\r\n",
        "Subject: Report\r\n",
        "Date: Fri, 04 Dec 2026 12:00:00 +0000\r\n",
        "Content-Type: multipart/mixed; boundary=\"bnd\"\r\n\r\n",
        "--bnd\r\n",
        "Content-Type: text/plain; charset=utf-8\r\n\r\n",
        "Hello body\r\n",
        "--bnd\r\n",
        "Content-Type: application/pdf; name=\"doc.pdf\"\r\n",
        "Content-Disposition: attachment; filename=\"doc.pdf\"\r\n",
        "Content-Transfer-Encoding: base64\r\n\r\n",
        "JVBERi0xLjQ=\r\n",
        "--bnd--\r\n"
    );
    let idx = parse_for_index(raw.as_bytes());
    assert_eq!(idx.message_id, "m1@example.test");
    assert_eq!(idx.from_name, "Alice");
    assert!(idx.has_attach);
    assert!(!idx.encrypted);
    assert!(!idx.signed);
    assert!(idx.body_text.contains("Hello body"));

    let shown = parse_for_show(raw.as_bytes());
    assert_eq!(shown.attachments.len(), 1);
    assert_eq!(shown.attachments[0].name, "doc.pdf");
    assert_eq!(shown.attachments[0].mime_type, "application/pdf");
    assert_eq!(shown.attachments[0].size, 8);

    let extracted = extract_part(raw.as_bytes(), shown.attachments[0].part).expect("part");
    assert_eq!(extracted.name, "doc.pdf");
    assert_eq!(extracted.data, b"%PDF-1.4");

    let signed_raw = "Content-Type: multipart/signed; boundary=s\r\n\r\n--s\r\nContent-Type: text/plain\r\n\r\nhi\r\n--s--\r\n";
    assert!(parse_for_index(signed_raw.as_bytes()).signed);

    let enc_raw = "Content-Type: multipart/encrypted; boundary=e\r\n\r\n--e\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n--e--\r\n";
    assert!(parse_for_index(enc_raw.as_bytes()).encrypted);
}

#[test]
fn maildir_flags_ignore_and_pure_rename_planner() {
    let ignores = IgnoreSet::new(&[
        "2013-07".into(),
        "/^\\.notmuch\\.corrupt-1$/".into(),
        "/^\\.#/".into(),
    ]);
    assert!(ignores.is_ignored(".notmuch"));
    assert!(ignores.is_ignored("bin"));
    assert!(ignores.is_ignored("2013-07"));
    assert!(ignores.is_ignored(".notmuch.corrupt-1"));
    assert!(ignores.is_ignored(".#draft"));
    assert!(ignores.is_ignored("foo~"));
    assert!(!ignores.is_ignored("Inbox"));

    let p_unread = Path::new("/mail/Inbox/cur/1700000000.1,U=42:2,F");
    let tags = tags_from_maildir_flags(p_unread);
    assert!(tags.contains(&"unread"));
    assert!(tags.contains(&"flagged"));

    // Marking read + replied + keeping existing D flag preserves ,U=42 and sorts flags.
    let p_draft = Path::new("/mail/Inbox/cur/1700000000.1,U=42:2,D");
    let renamed = plan_flag_rename(
        p_draft,
        &["flagged".into(), "replied".into()],
    )
    .expect("should rename");
    assert_eq!(
        renamed,
        PathBuf::from("/mail/Inbox/cur/1700000000.1,U=42:2,DFRS")
    );

    // Moving from new/ to cur/ when read.
    let p_new = Path::new("/mail/Inbox/new/1700000000.2,U=99");
    let renamed_new = plan_flag_rename(p_new, &[]).expect("moves to cur");
    assert_eq!(
        renamed_new,
        PathBuf::from("/mail/Inbox/cur/1700000000.2,U=99:2,S")
    );

    // No-op when flags already match.
    let p_same = Path::new("/mail/Inbox/cur/1700000000.1:2,RS");
    assert_eq!(plan_flag_rename(p_same, &["replied".into()]), None);
}

#[test]
fn query_parser_dates_and_compiler() {
    let now = 1_796_450_400; // 2026-12-05T06:00:00Z
    let b_today = parse_date_range("today", now, 0).expect("today");
    assert!(b_today.start.unwrap() <= now && now <= b_today.end.unwrap());
    let b_7d = parse_date_range("7d..", now, 0).expect("7d..");
    assert_eq!(b_7d.start, Some(now - 7 * 86_400));
    assert_eq!(b_7d.end, None);
    let b_cal = parse_date_range("2026-11-01..2026-12-01", now, 0).expect("calendar range");
    assert!(b_cal.start.unwrap() < b_cal.end.unwrap());
    assert!(parse_date_range("not-a-date", now, 0).is_err());

    assert_eq!(parse_query("*").unwrap(), Expr::All);
    assert_eq!(
        parse_query("tag:inbox and (from:alice or subject:\"hello world\") not tag:muted").unwrap(),
        Expr::And(vec![
            Expr::Term(Term::Tag("inbox".into())),
            Expr::Or(vec![
                Expr::Term(Term::From("alice".into())),
                Expr::Term(Term::Subject("hello world".into())),
            ]),
            Expr::Not(Box::new(Expr::Term(Term::Tag("muted".into())))),
        ])
    );

    assert!(parse_query("").is_err());
    assert!(parse_query("(tag:inbox").is_err());
    assert!(parse_query("thread:abc").is_err());
    assert!(parse_query("\"unclosed").is_err());

    // Direct fast paths
    assert!(matches!(compile_search("*", now, 0).unwrap(), CompiledSearch::Direct(r) if r.from == "threads"));
    assert!(matches!(compile_search("tag:inbox", now, 0).unwrap(), CompiledSearch::Direct(r) if r.from == "thread_tag_rows"));
    // Pure FTS fast path
    assert!(matches!(compile_search("from:alice emacs", now, 0).unwrap(), CompiledSearch::FtsFast { excl_mask: 7, .. }));
    // Excluded tag named -> removed from excl_mask
    let (sql_spam, args_spam) = compile_message_where("tag:spam", now, 0, true).unwrap();
    assert!(sql_spam.contains("excluded_mask"));
    // spam=1 named, so only deleted(2)|muted(4) = 6 remain excluded
    assert_eq!(args_spam.last().unwrap().to_json(), json!(6));
}

#[test]
fn index_threading_show_spill_and_parts() {
    let tmp = TempDir::new().expect("tempdir");
    let mail_root = tmp.path().join("Mail");
    let db_path = tmp.path().join("index.sqlite");
    let scratch_tmp = tmp.path().join("tmp");

    let _f1 = write_msg(
        &mail_root,
        "Inbox/cur",
        "1000.1,U=1:2,",
        "Message-ID: <root@example.test>\r\n\
         From: Alice <alice@example.test>\r\n\
         To: Bob <bob@example.test>\r\n\
         Subject: Thread Subject\r\n\
         Date: Mon, 01 Dec 2026 10:00:00 +0000\r\n\r\n\
         First message with unique_keyword_alpha.\r\n",
    );
    let _f2 = write_msg(
        &mail_root,
        "Inbox/cur",
        "1001.2,U=2:2,S",
        "Message-ID: <reply@example.test>\r\n\
         In-Reply-To: <root@example.test>\r\n\
         From: Bob <bob@example.test>\r\n\
         To: Alice <alice@example.test>\r\n\
         Subject: Re: Thread Subject\r\n\
         Date: Mon, 01 Dec 2026 11:00:00 +0000\r\n\r\n\
         Reply body.\r\n",
    );
    let big_body = "x".repeat(MAX_INLINE_BODY_BYTES + 1024);
    let big_raw = format!(
        "Message-ID: <big@example.test>\r\n\
         From: Carol <carol@example.test>\r\n\
         To: Bob <bob@example.test>\r\n\
         Subject: Huge Mail\r\n\
         Date: Tue, 02 Dec 2026 09:00:00 +0000\r\n\
         Content-Type: multipart/mixed; boundary=\"b\"\r\n\r\n\
         --b\r\nContent-Type: text/plain\r\n\r\n{big_body}\r\n\
         --b\r\nContent-Type: application/octet-stream; name=\"a.bin\"\r\n\
         Content-Disposition: attachment; filename=\"a.bin\"\r\n\
         Content-Transfer-Encoding: base64\r\n\r\nAQIDBA==\r\n--b--\r\n"
    );
    let _f3 = write_msg(&mail_root, "Inbox/cur", "1002.3,U=3:2,S", &big_raw);

    let cfg = MailConfig {
        root: mail_root.to_string_lossy().into_owned(),
        ignore: Vec::new(),
        readonly: false,
        accounts: Vec::new(),
        extra: serde_json::Map::new(),
    };
    let mut conn = open_writer(&db_path).expect("open db");
    let stats = index_maildir(&mut conn, &cfg, |_, _| {}).expect("index");
    assert_eq!(stats.messages_added, 3);

    let fast = FastIndex::load(&conn).expect("fast index");
    assert_eq!(execute_count(&conn, Some(&fast), "*", Clock { now: 1_800_000_000, utc_offset: 0 }).unwrap(), 2);
    assert_eq!(
        execute_count(&conn, Some(&fast), "unique_keyword_alpha", Clock { now: 1_800_000_000, utc_offset: 0 }).unwrap(),
        1
    );

    let search_all = execute_search(&mut conn, Some(&fast), "*", Clock { now: 1_800_000_000, utc_offset: 0 }, 1, None).unwrap();
    let p1 = read_thread_page(&conn, &search_all, 1).unwrap();
    assert_eq!(p1.len(), 1);
    assert_eq!(p1[0].subject, "Huge Mail");
    assert_eq!(p1[0].attach, 1);

    let p2 = read_thread_page_after(&conn, &search_all, p1[0].newest, p1[0].id, 10).unwrap();
    assert_eq!(p2.len(), 1);
    assert_eq!(p2[0].subject, "Thread Subject");
    assert_eq!(p2[0].authors, "Alice, Bob");
    assert_eq!(p2[0].total, 2);
    assert_eq!(p2[0].unread, 1);

    let big_msgs = show_thread(&conn, p1[0].id, &scratch_tmp).unwrap();
    assert_eq!(big_msgs.len(), 1);
    assert!(big_msgs[0].body.is_none());
    let body_file = big_msgs[0].body_file.as_ref().expect("body_file");
    assert_eq!(std::fs::read_to_string(body_file).unwrap().len(), big_body.len());
    let att_part = big_msgs[0].attachments[0].part;
    let extracted_path = extract_message_part(&conn, big_msgs[0].id, att_part, &scratch_tmp).unwrap();
    assert_eq!(std::fs::read(extracted_path).unwrap(), vec![1, 2, 3, 4]);
}

#[test]
fn tag_renames_notmuch_import_and_incremental_rescan() {
    let tmp = TempDir::new().expect("tempdir");
    let mail_root = tmp.path().join("Mail");
    let db_path = tmp.path().join("index.sqlite");
    let scratch_tmp = tmp.path().join("tmp");

    let f1 = write_msg(
        &mail_root,
        "Inbox/cur",
        "1000.1,U=1:2,",
        "Message-ID: <root@example.test>\r\n\
         From: Alice <alice@example.test>\r\n\
         To: Bob <bob@example.test>\r\n\
         Subject: Thread Subject\r\n\
         Date: Mon, 01 Dec 2026 10:00:00 +0000\r\n\r\nHello.\r\n",
    );
    let _f2 = write_msg(
        &mail_root,
        "Inbox/cur",
        "1002.3,U=3:2,S",
        "Message-ID: <other@example.test>\r\n\
         From: Carol <carol@example.test>\r\n\
         To: Bob <bob@example.test>\r\n\
         Subject: Other\r\n\
         Date: Tue, 02 Dec 2026 09:00:00 +0000\r\n\r\nOther.\r\n",
    );

    let cfg = MailConfig {
        root: mail_root.to_string_lossy().into_owned(),
        ignore: Vec::new(),
        readonly: false,
        accounts: Vec::new(),
        extra: serde_json::Map::new(),
    };
    let mut conn = open_writer(&db_path).expect("open db");
    index_maildir(&mut conn, &cfg, |_, _| {}).expect("index");

    // Tagging with readonly=true does NOT rename file on disk.
    let readonly_res = apply_tags(
        &mut conn,
        "id:root@example.test",
        &["flagged".into()],
        &["unread".into()],
        1_800_000_000,
        0,
        true,
    )
    .unwrap();
    assert_eq!(readonly_res.messages_changed, 1);
    assert!(f1.exists(), "readonly must not rename file on disk");

    // Tagging with readonly=false renames file on disk to :2,FRS.
    let writable_res = apply_tags(
        &mut conn,
        "id:root@example.test",
        &["replied".into()],
        &[],
        1_800_000_000,
        0,
        false,
    )
    .unwrap();
    assert_eq!(writable_res.messages_changed, 1);
    assert!(!f1.exists(), "original filename should be renamed");
    assert!(mail_root.join("Inbox/cur/1000.1,U=1:2,FRS").exists());

    // Import notmuch dump: drops jev-* and new, applies spam exclusion.
    let dump = "#notmuch-dump batch-tag:3 config,properties,tags\n\
                +inbox +jev-filtered +new +custom -- id:root@example.test\n\
                +spam -- id:other@example.test\n";
    assert_eq!(
        parse_notmuch_dump_line("+inbox +jev-x +new -- id:a%20b").unwrap(),
        ("a b".into(), vec!["inbox".into()])
    );
    assert_eq!(
        parse_notmuch_dump_line(" -- id:untagged@example.test").unwrap(),
        ("untagged@example.test".into(), Vec::<String>::new())
    );
    let imp = import_notmuch_dump(&mut conn, Cursor::new(dump)).unwrap();
    assert_eq!(imp.messages_matched, 2);
    let fast2 = FastIndex::load(&conn).unwrap();
    assert_eq!(execute_count(&conn, Some(&fast2), "*", Clock { now: 1_800_000_000, utc_offset: 0 }).unwrap(), 1);
    assert_eq!(execute_count(&conn, Some(&fast2), "tag:spam", Clock { now: 1_800_000_000, utc_offset: 0 }).unwrap(), 1);

    // Incremental rescan picks up a newly added reply and merges it into the existing thread.
    std::thread::sleep(std::time::Duration::from_millis(20));
    let _f3 = write_msg(
        &mail_root,
        "Inbox/new",
        "1003.4,U=4",
        "Message-ID: <reply2@example.test>\r\n\
         References: <root@example.test>\r\n\
         From: Dave <dave@example.test>\r\n\
         To: Alice <alice@example.test>\r\n\
         Subject: Re: Thread Subject\r\n\
         Date: Wed, 03 Dec 2026 12:00:00 +0000\r\n\r\nReply.\r\n",
    );
    let inc = index_maildir(&mut conn, &cfg, |_, _| {}).unwrap();
    assert_eq!(inc.messages_added, 1);
    assert_eq!(inc.changed_threads.len(), 1);
    let msgs_in_thread = show_thread(&conn, inc.changed_threads[0], &scratch_tmp).unwrap();
    assert_eq!(msgs_in_thread.len(), 2);
}

#[test]
fn incremental_rescan_rename_preserves_message_id_and_user_tags() {
    let tmp = TempDir::new().expect("tempdir");
    let mail_root = tmp.path().join("Mail");
    let db_path = tmp.path().join("index.sqlite");
    let scratch_tmp = tmp.path().join("tmp");

    let orig = write_msg(
        &mail_root,
        "Inbox/new",
        "2000.1,U=10",
        "Message-ID: <rename-keep@example.test>\r\n\
         From: Alice <alice@example.test>\r\n\
         To: Bob <bob@example.test>\r\n\
         Subject: Keep Tags On Rename\r\n\
         Date: Mon, 01 Dec 2026 10:00:00 +0000\r\n\r\nBody.\r\n",
    );
    let cfg = MailConfig {
        root: mail_root.to_string_lossy().into_owned(),
        ignore: Vec::new(),
        readonly: false,
        accounts: Vec::new(),
        extra: serde_json::Map::new(),
    };
    let mut conn = open_writer(&db_path).expect("open db");
    index_maildir(&mut conn, &cfg, |_, _| {}).expect("initial index");

    apply_tags(
        &mut conn,
        "id:rename-keep@example.test",
        &["custom-tag".into(), "project-x".into()],
        &[],
        1_800_000_000,
        0,
        true,
    )
    .expect("add custom tags");
    let orig_id: i64 = conn
        .query_row(
            "SELECT id FROM messages WHERE message_id = 'rename-keep@example.test'",
            [],
            |r| r.get(0),
        )
        .expect("orig id");
    let orig_thread: i64 = conn
        .query_row(
            "SELECT thread_id FROM messages WHERE id = ?1",
            [orig_id],
            |r| r.get(0),
        )
        .expect("orig tid");

    // Simulate sync/client moving new/ -> cur/ and setting S+F flags.
    std::thread::sleep(std::time::Duration::from_millis(20));
    let cur_dir = mail_root.join("Inbox/cur");
    std::fs::create_dir_all(&cur_dir).unwrap();
    let moved = cur_dir.join("2000.1,U=10:2,FS");
    std::fs::rename(&orig, &moved).unwrap();

    let stats = index_maildir(&mut conn, &cfg, |_, _| {}).expect("rescan");
    assert_eq!(stats.messages_added, 0);
    assert_eq!(stats.files_removed, 1);

    let after_id: i64 = conn
        .query_row(
            "SELECT id FROM messages WHERE message_id = 'rename-keep@example.test'",
            [],
            |r| r.get(0),
        )
        .expect("id after rename");
    assert_eq!(after_id, orig_id, "message id must be preserved across rename");

    let msgs = show_thread(&conn, orig_thread, &scratch_tmp).expect("show");
    assert_eq!(msgs.len(), 1);
    assert!(msgs[0].tags.contains(&"custom-tag".to_owned()));
    assert!(msgs[0].tags.contains(&"project-x".to_owned()));
    assert!(msgs[0].tags.contains(&"flagged".to_owned()));
    assert!(!msgs[0].tags.contains(&"unread".to_owned()));
    assert_eq!(msgs[0].path, moved.to_string_lossy());
}

#[test]
fn incremental_threading_exact_refs_no_wildcard_or_substring_false_merge() {
    let tmp = TempDir::new().expect("tempdir");
    let mail_root = tmp.path().join("Mail");
    let db_path = tmp.path().join("index.sqlite");

    // Seed messages with IDs containing '_' and long IDs that contain a short ID as substring.
    let _f1 = write_msg(
        &mail_root,
        "Inbox/cur",
        "3000.1:2,S",
        "Message-ID: <child_ref@example.test>\r\n\
         In-Reply-To: <0123@example.test>\r\n\
         References: <foox1@example.test>\r\n\
         From: Alice <alice@example.test>\r\n\
         To: Bob <bob@example.test>\r\n\
         Subject: Thread A\r\n\
         Date: Mon, 01 Dec 2026 10:00:00 +0000\r\n\r\nA.\r\n",
    );
    let _f2 = write_msg(
        &mail_root,
        "Inbox/cur",
        "3001.2:2,S",
        "Message-ID: <orphan-child@example.test>\r\n\
         In-Reply-To: <late-parent@example.test>\r\n\
         From: Bob <bob@example.test>\r\n\
         To: Alice <alice@example.test>\r\n\
         Subject: Re: Late Parent\r\n\
         Date: Mon, 01 Dec 2026 11:00:00 +0000\r\n\r\nChild arrived first.\r\n",
    );
    let cfg = MailConfig {
        root: mail_root.to_string_lossy().into_owned(),
        ignore: Vec::new(),
        readonly: true,
        accounts: Vec::new(),
        extra: serde_json::Map::new(),
    };
    let mut conn = open_writer(&db_path).expect("open db");
    index_maildir(&mut conn, &cfg, |_, _| {}).expect("initial index");

    // Incremental arrivals:
    // 1) <123@example.test> is a substring of <0123@example.test> -> MUST NOT merge with Thread A.
    // 2) <foo_1@example.test> has SQL '_' wildcard matching <foox1@example.test> -> MUST NOT merge.
    // 3) <late-parent@example.test> is exact parent of <orphan-child@example.test> -> MUST merge.
    std::thread::sleep(std::time::Duration::from_millis(20));
    let _f3 = write_msg(
        &mail_root,
        "Inbox/cur",
        "3002.3:2,S",
        "Message-ID: <123@example.test>\r\n\
         From: Carol <carol@example.test>\r\n\
         To: Bob <bob@example.test>\r\n\
         Subject: Substring ID\r\n\
         Date: Mon, 01 Dec 2026 12:00:00 +0000\r\n\r\nSub.\r\n",
    );
    let _f4 = write_msg(
        &mail_root,
        "Inbox/cur",
        "3003.4:2,S",
        "Message-ID: <foo_1@example.test>\r\n\
         From: Dave <dave@example.test>\r\n\
         To: Bob <bob@example.test>\r\n\
         Subject: Underscore ID\r\n\
         Date: Mon, 01 Dec 2026 12:05:00 +0000\r\n\r\nUnder.\r\n",
    );
    let _f5 = write_msg(
        &mail_root,
        "Inbox/cur",
        "3004.5:2,S",
        "Message-ID: <late-parent@example.test>\r\n\
         From: Alice <alice@example.test>\r\n\
         To: Bob <bob@example.test>\r\n\
         Subject: Late Parent\r\n\
         Date: Mon, 01 Dec 2026 09:00:00 +0000\r\n\r\nParent arrived later.\r\n",
    );
    index_maildir(&mut conn, &cfg, |_, _| {}).expect("incremental index");

    let tid_of = |mid: &str| -> i64 {
        conn.query_row(
            "SELECT thread_id FROM messages WHERE message_id = ?1",
            [mid],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert_ne!(tid_of("123@example.test"), tid_of("child_ref@example.test"));
    assert_ne!(tid_of("foo_1@example.test"), tid_of("child_ref@example.test"));
    assert_eq!(
        tid_of("late-parent@example.test"),
        tid_of("orphan-child@example.test")
    );
}

#[test]
fn daemon_socket_protocol_single_instance_and_error_resilience() {
    let tmp = TempDir::new().expect("tempdir");
    let mail_root = tmp.path().join("Mail");
    let _f1 = write_msg(
        &mail_root,
        "Inbox/cur",
        "2000.1:2,",
        "Message-ID: <sock1@example.test>\r\n\
         From: Eve <eve@example.test>\r\n\
         To: Frank <frank@example.test>\r\n\
         Subject: Socket Protocol Test\r\n\
         Date: Thu, 04 Dec 2026 08:00:00 +0000\r\n\r\n\
         Body mentions searchable_token_xyz.\r\n",
    );

    let paths = ServerPaths {
        index_path: tmp.path().join("data/index.sqlite"),
        socket_path: tmp.path().join("run/romacs/services/mail.sock"),
        tmp_dir: tmp.path().join("run/romacs/mail/tmp"),
    };

    let handle = start_server(paths.clone())
        .expect("start server")
        .expect("first server should bind");

    // Socket directory must have mode 0700.
    let dir_mode = std::fs::metadata(paths.socket_path.parent().unwrap())
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dir_mode, 0o700);

    // Second start_server sees live socket and returns None (CLI exits 0).
    assert!(start_server(paths.clone()).unwrap().is_none());

    let mut client = MailClient::connect(&paths.socket_path).expect("connect");
    assert_eq!(client.hello().hello, "romacs-mail");
    assert_eq!(client.hello().version, [1, 1]);
    assert_eq!(client.hello().max_line, MAX_LINE_BYTES);

    // Configure with the f095911af account schema (per-folder modes, auth-source pass)
    // and readonly=true; daemon stores the JSON verbatim and exposes root/ignore/readonly.
    let acct_json = json!({
        "name": "Work",
        "address": "me@example.org",
        "display": "Me",
        "maildir": "Work",
        "smtp": {"host": "smtp.example.org", "port": 587, "tls": "starttls",
                 "user": "me@example.org", "pass": null},
        "imap": {"host": "imap.example.org", "port": 993, "tls": "tls",
                 "user": "me@example.org", "pass": "mail/work",
                 "sync": "two-way", "folders": [["*", null]], "idle": "INBOX"},
        "sent": "Sent"
    });
    client
        .call(
            "configure",
            &json!({
                "root": mail_root.to_string_lossy(),
                "ignore": [],
                "readonly": true,
                "accounts": [acct_json]
            }),
        )
        .expect("configure");

    // Wait briefly for writer_loop to finish indexing the 1 message.
    let mut ready = false;
    for _ in 0..50 {
        let st = client.call("status", &json!({})).unwrap();
        if st["index"]["messages"].as_i64() == Some(1) && st["index"]["indexing"].is_null() {
            assert_eq!(st["accounts"][0]["name"], "Work");
            ready = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(ready, "daemon did not index message");

    // Stored config JSON preserves accounts verbatim.
    let stored = romacs_mail::db::schema::load_config(
        &romacs_mail::db::schema::open_reader(&paths.index_path).unwrap(),
    )
    .unwrap()
    .expect("stored config");
    assert!(stored.readonly);
    assert_eq!(stored.accounts.len(), 1);
    assert_eq!(stored.accounts[0]["imap"]["folders"], json!([["*", null]]));

    // Search + count + show + tag
    let cnt = client.call("count", &json!({ "query": "searchable_token_xyz" })).unwrap();
    assert_eq!(cnt["count"], 1);

    let srch = client.call("search", &json!({ "query": "tag:inbox" })).unwrap();
    assert_eq!(srch["from"], "thread_tag_rows");

    let tag_res = client
        .call(
            "tag",
            &json!({ "query": "id:sock1@example.test", "add": ["starred"], "remove": [] }),
        )
        .unwrap();
    assert_eq!(tag_res["messages"], 1);

    // send validates params; sync with no syncing accounts is a no-op, and an
    // unknown account is an error.
    let send_err = client.call("send", &json!({})).unwrap_err();
    assert_eq!(send_err.kind(), "invalid");
    assert_eq!(client.call("sync", &json!({})).unwrap(), json!({}));
    let sync_err = client.call("sync", &json!({ "account": "nope" })).unwrap_err();
    assert_eq!(sync_err.kind(), "invalid");

    // Bad query returns kind=query, connection stays open.
    let q_err = client.call("search", &json!({ "query": "(unclosed" })).unwrap_err();
    assert_eq!(q_err.kind(), "query");
    assert!(client.call("status", &json!({})).is_ok());

    assert_socket_error_resilience(&paths.socket_path);
    handle.stop();
}

fn assert_socket_error_resilience(socket_path: &Path) {
    let mut raw = UnixStream::connect(socket_path).unwrap();
    let mut raw_reader = BufReader::new(raw.try_clone().unwrap());
    let mut banner = String::new();
    raw_reader.read_line(&mut banner).unwrap();

    raw.write_all(b"{not valid json\n").unwrap();
    raw.flush().unwrap();
    let mut err_line = String::new();
    raw_reader.read_line(&mut err_line).unwrap();
    let err_val: Value = serde_json::from_str(&err_line).unwrap();
    assert_eq!(err_val["error"]["data"]["kind"], "invalid");

    let huge = format!("{}\n", "a".repeat(MAX_LINE_BYTES + 64));
    raw.write_all(huge.as_bytes()).unwrap();
    raw.flush().unwrap();
    err_line.clear();
    raw_reader.read_line(&mut err_line).unwrap();
    let over_val: Value = serde_json::from_str(&err_line).unwrap();
    assert_eq!(over_val["error"]["data"]["kind"], "invalid");

    raw.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"status\",\"params\":{}}\n")
        .unwrap();
    raw.flush().unwrap();
    let mut ok_line = String::new();
    raw_reader.read_line(&mut ok_line).unwrap();
    let ok_val: Value = serde_json::from_str(&ok_line).unwrap();
    assert_eq!(ok_val["id"], 7);
    assert_eq!(ok_val["result"]["index"]["messages"], 1);
}

#[test]
fn materialized_search_no_blind_eviction_replace_refresh_and_startup_clear() {
    let tmp = TempDir::new().expect("tempdir");
    let mail_root = tmp.path().join("Mail");
    let _f1 = write_msg(
        &mail_root,
        "Inbox/cur",
        "4000.1:2,",
        "Message-ID: <mat1@example.test>\r\n\
         From: Alice <alice@example.test>\r\n\
         To: Bob <bob@example.test>\r\n\
         Subject: Materialized Refresh\r\n\
         Date: Thu, 04 Dec 2026 08:00:00 +0000\r\n\r\n\
         Body with mat_token_unique.\r\n",
    );
    let paths = ServerPaths {
        index_path: tmp.path().join("data/index.sqlite"),
        socket_path: tmp.path().join("run/mail.sock"),
        tmp_dir: tmp.path().join("run/tmp"),
    };
    let handle = start_server(paths.clone()).unwrap().unwrap();
    let mut client = MailClient::connect(&paths.socket_path).unwrap();
    client
        .call(
            "configure",
            &json!({"root": mail_root.to_string_lossy(), "ignore": [], "readonly": true, "accounts": []}),
        )
        .unwrap();
    for _ in 0..50 {
        let st = client.call("status", &json!({})).unwrap();
        if st["index"]["messages"].as_i64() == Some(1) && st["index"]["indexing"].is_null() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }

    // Slot 1 stays alive even after 20 other materialized searches (no blind ring of 16).
    let s1 = client.call("search", &json!({"query": "mat_token_unique"})).unwrap();
    let sid1 = s1["search"].as_i64().expect("materialized search id");
    for _ in 0..20 {
        let _ = client.call("search", &json!({"query": "from:alice"})).unwrap();
    }
    let reader = romacs_mail::db::schema::open_reader(&paths.index_path).unwrap();
    let rows1 = read_thread_page(&reader, &serde_json::from_value(s1).unwrap(), 10).unwrap();
    assert_eq!(rows1.len(), 1, "slot 1 must not be evicted by later searches");

    // Archive/spam message, then re-run search with `replace: sid1` -> reuses slot and drops stale row.
    client
        .call(
            "tag",
            &json!({"query": "id:mat1@example.test", "add": ["spam"], "remove": []}),
        )
        .unwrap();
    let s1_refreshed = client
        .call("search", &json!({"query": "mat_token_unique", "replace": sid1}))
        .unwrap();
    assert_eq!(s1_refreshed["search"].as_i64(), Some(sid1));
    let rows_after =
        read_thread_page(&reader, &serde_json::from_value(s1_refreshed).unwrap(), 10).unwrap();
    assert!(rows_after.is_empty(), "replaced slot must drop spammed thread");

    // Switching materialized slot to direct query drops the old slot.
    let s_direct = client
        .call("search", &json!({"query": "tag:inbox", "replace": sid1}))
        .unwrap();
    assert!(s_direct.get("search").is_none());

    // Restarting the daemon clears leftover search_results rows on startup.
    drop(client);
    drop(reader);
    handle.stop();
    let handle2 = start_server(paths.clone()).unwrap().unwrap();
    let reader2 = romacs_mail::db::schema::open_reader(&paths.index_path).unwrap();
    let leftover: i64 = reader2
        .query_row("SELECT COUNT(*) FROM search_results", [], |r| r.get(0))
        .unwrap();
    assert_eq!(leftover, 0, "daemon startup must clear search_results");
    handle2.stop();
}

#[test]
fn local_timezone_dates_today_yesterday_and_calendar() {
    // 2026-12-04 23:00:00 UTC is 2026-12-05 01:00:00 in UTC+2 (+7200).
    let now_utc = days_from_civil(2026, 12, 4) * 86_400 + 23 * 3600;
    let utc_plus_2 = 2 * 3600;

    let today = parse_date_range("today", now_utc, utc_plus_2).expect("today");
    let dec5_start_utc = days_from_civil(2026, 12, 5) * 86_400 - utc_plus_2;
    let dec5_end_utc = days_from_civil(2026, 12, 6) * 86_400 - utc_plus_2 - 1;
    assert_eq!(today.start, Some(dec5_start_utc));
    assert_eq!(today.end, Some(dec5_end_utc));

    let yesterday = parse_date_range("yesterday", now_utc, utc_plus_2).expect("yesterday");
    assert_eq!(yesterday.start, Some(dec5_start_utc - 86_400));
    assert_eq!(yesterday.end, Some(dec5_start_utc - 1));

    let cal = parse_date_range("2026-12-05", now_utc, utc_plus_2).expect("cal");
    assert_eq!(cal, today);

    assert_eq!(parse_utc_offset_hhmm("+0200\n"), Some(7200));
    assert_eq!(parse_utc_offset_hhmm("-0530"), Some(-19_800));
    assert_eq!(parse_utc_offset_hhmm("bad"), None);
}

#[test]
fn show_enforces_total_line_budget_across_multiple_large_messages() {
    let tmp = TempDir::new().expect("tempdir");
    let mail_root = tmp.path().join("Mail");
    let body_chunk = "A".repeat(220 * 1024); // Under 256 KiB individually, 5x > 1 MiB total.
    for i in 0..5 {
        let irt = if i == 0 {
            String::new()
        } else {
            "In-Reply-To: <budget-0@example.test>\r\n".into()
        };
        let raw = format!(
            "Message-ID: <budget-{i}@example.test>\r\n\
             {irt}\
             From: Alice <alice@example.test>\r\n\
             To: Bob <bob@example.test>\r\n\
             Subject: Big Thread\r\n\
             Date: Thu, 04 Dec 2026 08:0{i}:00 +0000\r\n\r\n\
             {body_chunk}\r\n"
        );
        let _ = write_msg(&mail_root, "Inbox/cur", &format!("500{i}.{i}:2,S"), &raw);
    }

    let paths = ServerPaths {
        index_path: tmp.path().join("data/index.sqlite"),
        socket_path: tmp.path().join("run/mail.sock"),
        tmp_dir: tmp.path().join("run/tmp"),
    };
    let handle = start_server(paths.clone()).unwrap().unwrap();
    let mut client = MailClient::connect(&paths.socket_path).unwrap();
    client
        .call(
            "configure",
            &json!({"root": mail_root.to_string_lossy(), "ignore": [], "readonly": true, "accounts": []}),
        )
        .unwrap();
    for _ in 0..50 {
        let st = client.call("status", &json!({})).unwrap();
        if st["index"]["messages"].as_i64() == Some(5) && st["index"]["indexing"].is_null() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    let reader = romacs_mail::db::schema::open_reader(&paths.index_path).unwrap();
    let tid: i64 = reader
        .query_row("SELECT id FROM threads LIMIT 1", [], |r| r.get(0))
        .unwrap();
    let reply = client.call("show", &json!({"thread": tid})).expect("show fits under 1 MiB");
    let msgs = reply["messages"].as_array().expect("messages array");
    assert_eq!(msgs.len(), 5);
    let spilled: Vec<&Value> = msgs.iter().filter(|m| m["body_file"].is_string()).collect();
    assert!(!spilled.is_empty(), "at least one body must spill to fit 1 MiB line limit");
    for m in spilled {
        let path = m["body_file"].as_str().unwrap();
        assert!(std::fs::read_to_string(path).unwrap().len() >= 220 * 1024);
    }
    handle.stop();
}

#[test]
fn broadcast_keeps_slow_client_subscribed_after_full_queue() {
    let tmp = TempDir::new().expect("tempdir");
    let mail_root = tmp.path().join("Mail");
    let _ = write_msg(
        &mail_root,
        "Inbox/cur",
        "6000.1:2,S",
        "Message-ID: <slow@example.test>\r\n\
         From: Alice <alice@example.test>\r\n\
         To: Bob <bob@example.test>\r\n\
         Subject: Broadcast Test\r\n\
         Date: Thu, 04 Dec 2026 08:00:00 +0000\r\n\r\nHi.\r\n",
    );
    let paths = ServerPaths {
        index_path: tmp.path().join("data/index.sqlite"),
        socket_path: tmp.path().join("run/mail.sock"),
        tmp_dir: tmp.path().join("run/tmp"),
    };
    let handle = start_server(paths.clone()).unwrap().unwrap();
    let mut driver = MailClient::connect(&paths.socket_path).unwrap();
    driver
        .call(
            "configure",
            &json!({"root": mail_root.to_string_lossy(), "ignore": [], "readonly": true, "accounts": []}),
        )
        .unwrap();
    for _ in 0..50 {
        let st = driver.call("status", &json!({})).unwrap();
        if st["index"]["messages"].as_i64() == Some(1) && st["index"]["indexing"].is_null() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }

    // Slow listener connects and does not read while >260 changed events fire.
    let slow = UnixStream::connect(&paths.socket_path).unwrap();
    slow.set_read_timeout(Some(std::time::Duration::from_millis(200)))
        .unwrap();
    for i in 0..270 {
        let (add, rem) = if i % 2 == 0 {
            (vec!["ping"], vec![])
        } else {
            (vec![], vec!["ping"])
        };
        driver
            .call(
                "tag",
                &json!({"query": "id:slow@example.test", "add": add, "remove": rem}),
            )
            .unwrap();
    }

    // Drain queued lines on slow client.
    let mut slow_reader = BufReader::new(slow);
    let mut line = String::new();
    let mut drained = 0usize;
    loop {
        line.clear();
        match slow_reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => drained += 1,
        }
    }
    assert!(drained > 0);

    // Fire one more tag event after drain -> slow client MUST still receive it!
    driver
        .call(
            "tag",
            &json!({"query": "id:slow@example.test", "add": ["final-check"], "remove": []}),
        )
        .unwrap();
    line.clear();
    slow_reader
        .read_line(&mut line)
        .expect("slow client must stay subscribed after full queue");
    let ev: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(ev["method"], "changed");

    handle.stop();
}

#[test]
fn sent_copy_writes_atomic_cur_s_and_indexes_sent_only() {
    let tmp = TempDir::new().expect("tempdir");
    let mail_root = tmp.path().join("Mail");
    let db_path = tmp.path().join("index.sqlite");
    let scratch_tmp = tmp.path().join("tmp");

    let (sent_dir, rel_folder) = resolve_sent_folder(&mail_root, "Work", "Sent");
    assert_eq!(rel_folder, "Work/Sent");
    let raw = concat!(
        "Message-ID: <sent-copy-1@example.org>\r\n",
        "From: Me <me@example.org>\r\n",
        "To: Friend <friend@example.net>\r\n",
        "Subject: Sent Copy Test\r\n",
        "Date: Sat, 05 Dec 2026 07:00:00 +0000\r\n\r\n",
        "Sent body text.\r\n"
    );
    let cur_path = write_sent_maildir_copy(&sent_dir, raw.as_bytes()).expect("write sent copy");
    let fname = cur_path.file_name().unwrap().to_str().unwrap();
    assert!(cur_path.parent().unwrap().ends_with("cur"));
    assert!(fname.ends_with(":2,S"), "expected :2,S flag, got {fname}");
    assert!(std::fs::read_dir(sent_dir.join("tmp")).unwrap().next().is_none());

    let mut conn = open_writer(&db_path).expect("open db");
    let changed = index_sent_file(&mut conn, &cur_path, &rel_folder).expect("index sent");
    assert_eq!(changed.len(), 1);

    let fast = FastIndex::load(&conn).expect("fast");
    assert_eq!(execute_count(&conn, Some(&fast), "tag:sent", Clock { now: 1_800_000_000, utc_offset: 0 }).unwrap(), 1);
    assert_eq!(execute_count(&conn, Some(&fast), "tag:inbox", Clock { now: 1_800_000_000, utc_offset: 0 }).unwrap(), 0);
    assert_eq!(execute_count(&conn, Some(&fast), "tag:unread", Clock { now: 1_800_000_000, utc_offset: 0 }).unwrap(), 0);

    let msgs = show_thread(&conn, changed[0], &scratch_tmp).expect("show");
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].tags, vec!["sent".to_owned()]);
}

#[test]
fn daemon_send_refuses_disallowed_and_keeps_serving_concurrently() {
    let bin = env!("CARGO_BIN_EXE_romacs-mail");
    let tmp = TempDir::new().expect("tempdir");
    let home = tmp.path().join("home");
    let run = tmp.path().join("run");
    let data = tmp.path().join("data");
    let mail_root = tmp.path().join("Mail");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&mail_root).unwrap();

    // Local TCP listener that pauses 150ms before replying without STARTTLS,
    // proving send runs on its own thread while the socket serves other RPCs.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().unwrap().port();
    let smtp_thread = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            std::thread::sleep(std::time::Duration::from_millis(150));
            let _ = stream.write_all(b"220 mock.local ESMTP\r\n");
            let _ = stream.flush();
            let mut line = String::new();
            let mut rdr = BufReader::new(stream.try_clone().unwrap());
            let _ = rdr.read_line(&mut line);
            let _ = stream.write_all(b"250 mock.local\r\n");
            let _ = stream.flush();
        }
    });

    std::fs::write(
        home.join(".netrc"),
        format!("machine 127.0.0.1 login me@example.org port {port} password dummy\n"),
    )
    .unwrap();

    let sock = run.join("romacs/services/mail.sock");
    let mut child = std::process::Command::new(bin)
        .arg("serve")
        .env("HOME", &home)
        .env("XDG_RUNTIME_DIR", &run)
        .env("XDG_DATA_HOME", &data)
        .env("ROMACS_MAIL_ALLOW_RCPT", "allowed@example.org")
        .spawn()
        .expect("spawn romacs-mail serve");

    let mut connected = false;
    for _ in 0..100 {
        if sock.exists() && UnixStream::connect(&sock).is_ok() {
            connected = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(connected, "daemon socket did not appear");

    let mut client = MailClient::connect(&sock).expect("connect");
    assert!(client.hello().capabilities.iter().any(|c| c == "send"));
    client
        .call(
            "configure",
            &json!({
                "root": mail_root.to_string_lossy(),
                "ignore": [],
                "readonly": false,
                "accounts": [{
                    "name": "Test",
                    "address": "me@example.org",
                    "display": "Me",
                    "maildir": "Test",
                    "smtp": {"host": "127.0.0.1", "port": port, "tls": "starttls",
                             "user": "me@example.org", "pass": null},
                    "imap": null,
                    "sent": "Sent"
                }]
            }),
        )
        .expect("configure");

    // 1. Disallowed recipient refused before connect, spool file kept.
    let refused_spool = tmp.path().join("refused.eml");
    std::fs::write(
        &refused_spool,
        "From: me@example.org\nTo: blocked@example.invalid\nSubject: Refused\n\nHi\n",
    )
    .unwrap();
    let refused_err = client
        .call(
            "send",
            &json!({ "path": refused_spool.to_string_lossy(), "from": "me@example.org" }),
        )
        .unwrap_err();
    assert_eq!(refused_err.kind(), "refused");
    assert!(refused_spool.exists(), "spool must be kept on failure");

    // 2. Allowed recipient starts send on its own thread; status replies first on same socket.
    let slow_spool = tmp.path().join("slow.eml");
    std::fs::write(
        &slow_spool,
        "From: me@example.org\nTo: allowed@example.org\nSubject: Slow\n\nHi\n",
    )
    .unwrap();
    assert_concurrent_send_and_status(&sock, &slow_spool);

    let _ = smtp_thread.join();
    let _ = child.kill();
    let _ = child.wait();
}

fn assert_concurrent_send_and_status(sock: &Path, slow_spool: &Path) {
    let mut raw = UnixStream::connect(sock).unwrap();
    let mut rdr = BufReader::new(raw.try_clone().unwrap());
    let mut line = String::new();
    rdr.read_line(&mut line).unwrap();

    let send_req = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":10,\"method\":\"send\",\"params\":{{\"path\":{},\"from\":\"me@example.org\"}}}}\n",
        serde_json::to_string(&slow_spool.to_string_lossy()).unwrap()
    );
    let status_req = "{\"jsonrpc\":\"2.0\",\"id\":11,\"method\":\"status\",\"params\":{}}\n";
    raw.write_all(send_req.as_bytes()).unwrap();
    raw.write_all(status_req.as_bytes()).unwrap();
    raw.flush().unwrap();

    let mut replies = Vec::new();
    while replies.len() < 2 {
        line.clear();
        rdr.read_line(&mut line).unwrap();
        let val: Value = serde_json::from_str(&line).unwrap();
        if val.get("id").is_some() {
            replies.push(val);
        }
    }
    assert_eq!(replies[0]["id"], 11, "status must answer while send is in flight");
    assert_eq!(replies[1]["id"], 10);
    assert_eq!(replies[1]["error"]["data"]["kind"], "smtp");
    assert!(slow_spool.exists(), "spool must be kept when SMTP fails");
}

fn seed_spam_fixture_maildir(mail_root: &Path) {
    for i in 0..4 {
        write_msg(
            mail_root,
            "Acct/Sent/cur",
            &format!("100{i}.1:2,S"),
            &format!(
                "Message-ID: <sent-{i}@example.org>\r\n\
                 From: Me <me@example.org>\r\n\
                 To: Alice <alice@example.org>\r\n\
                 Subject: Project roadmap discussion {i}\r\n\
                 Date: Mon, 01 Dec 2026 10:0{i}:00 +0000\r\n\r\n\
                 Reviewing the Rust compiler patch and unit tests for milestone {i}.\r\n"
            ),
        );
        write_msg(
            mail_root,
            "Acct/Inbox/cur",
            &format!("101{i}.1:2,S"),
            &format!(
                "Message-ID: <ham-{i}@example.org>\r\n\
                 From: Alice <alice@example.org>\r\n\
                 To: Me <me@example.org>\r\n\
                 Subject: Re: Project roadmap discussion {i}\r\n\
                 Date: Mon, 01 Dec 2026 11:0{i}:00 +0000\r\n\r\n\
                 Looks clean, the benchmark and Rust module layout passed review.\r\n"
            ),
        );
    }
    for i in 0..6 {
        write_msg(
            mail_root,
            "Acct/[Gmail]/Spam/cur",
            &format!("102{i}.1:2,S"),
            &format!(
                "Message-ID: <spam-{i}@promo.invalid>\r\n\
                 Authentication-Results: mx.example.org; dkim=fail; spf=fail; dmarc=fail\r\n\
                 From: Winner <promo{i}@casino-jackpot.invalid>\r\n\
                 To: Me <me@example.org>\r\n\
                 Subject: Urgent casino jackpot bonus winner {i}\r\n\
                 Date: Mon, 01 Dec 2026 12:0{i}:00 +0000\r\n\r\n\
                 Claim your free crypto casino jackpot bonus now at https://claim.casino-jackpot.invalid/win?id={i}\r\n"
            ),
        );
    }
}

fn message_tags(conn: &rusqlite::Connection, mid: &str) -> Vec<String> {
    let mut stmt = conn
        .prepare(
            "SELECT t.tag FROM tags t JOIN messages m ON m.id = t.message_id
             WHERE m.message_id = ?1 ORDER BY t.tag",
        )
        .unwrap();
    stmt.query_map([mid], |r| r.get::<_, String>(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn spam_filter_train_classify_on_arrival_and_tag_retrain_maildir() {
    let tmp = TempDir::new().expect("tempdir");
    let mail_root = tmp.path().join("Mail");
    let db_path = tmp.path().join("index.sqlite");
    seed_spam_fixture_maildir(&mail_root);

    let cfg = MailConfig {
        root: mail_root.to_string_lossy().into_owned(),
        ignore: Vec::new(),
        readonly: true,
        accounts: Vec::new(),
        extra: serde_json::Map::new(),
    };
    let mut conn = open_writer(&db_path).expect("open db");
    index_maildir(&mut conn, &cfg, |_, _| {}).expect("initial index");

    let stats = romacs_mail::spam::train_initial(&mut conn).expect("train");
    assert_eq!((stats.ham, stats.spam), (8, 6));
    assert!(stats.known_correspondents >= 1);

    // Deliver two new messages into Inbox: one obvious spam, one ham from Alice.
    std::thread::sleep(std::time::Duration::from_millis(20));
    let spam_file = write_msg(
        &mail_root,
        "Acct/Inbox/new",
        "2000.1",
        "Message-ID: <arrive-spam@promo.invalid>\r\n\
         Authentication-Results: mx.example.org; dkim=fail; spf=fail; dmarc=fail\r\n\
         From: Promo <deals@casino-jackpot.invalid>\r\n\
         To: Me <me@example.org>\r\n\
         Subject: Urgent casino jackpot bonus\r\n\
         Date: Tue, 02 Dec 2026 09:00:00 +0000\r\n\r\n\
         Claim your free crypto casino jackpot bonus at https://claim.casino-jackpot.invalid/now\r\n",
    );
    write_msg(
        &mail_root,
        "Acct/Inbox/new",
        "2001.2",
        "Message-ID: <arrive-ham@example.org>\r\n\
         From: Alice <alice@example.org>\r\n\
         To: Me <me@example.org>\r\n\
         Subject: Re: Project roadmap\r\n\
         Date: Tue, 02 Dec 2026 09:05:00 +0000\r\n\r\n\
         Ready to merge the Rust patch after unit tests.\r\n",
    );

    let inc = index_maildir(&mut conn, &cfg, |_, _| {}).expect("incremental");
    assert_eq!(inc.messages_added, 2);
    assert_eq!(message_tags(&conn, "arrive-spam@promo.invalid"), vec!["spam", "unread"]);
    assert_eq!(message_tags(&conn, "arrive-ham@example.org"), vec!["inbox", "unread"]);

    // Retrain via `tag` (`=` removes spam -> trains as ham; `!` adds spam -> moves back to spam).
    let before = romacs_mail::spam::load_corpus_counts(&conn).unwrap();
    apply_tags(
        &mut conn,
        "id:arrive-spam@promo.invalid",
        &["inbox".into()],
        &["spam".into()],
        1_800_000_000,
        0,
        true,
    )
    .unwrap();
    let after_ham = romacs_mail::spam::load_corpus_counts(&conn).unwrap();
    assert_eq!((after_ham.nham, after_ham.nspam), (before.nham + 1, before.nspam));

    // Renaming a user-tagged message on disk must NEVER re-classify it as spam.
    std::thread::sleep(std::time::Duration::from_millis(20));
    let moved = mail_root.join("Acct/Inbox/cur/2000.1:2,S");
    std::fs::rename(&spam_file, &moved).unwrap();
    index_maildir(&mut conn, &cfg, |_, _| {}).expect("rescan after rename");
    assert_eq!(message_tags(&conn, "arrive-spam@promo.invalid"), vec!["inbox"]);

    // Flip back to spam via `!` (`+spam -inbox`).
    apply_tags(
        &mut conn,
        "id:arrive-spam@promo.invalid",
        &["spam".into()],
        &["inbox".into()],
        1_800_000_000,
        0,
        true,
    )
    .unwrap();
    let after_flip = romacs_mail::spam::load_corpus_counts(&conn).unwrap();
    assert_eq!((after_flip.nham, after_flip.nspam), (before.nham, before.nspam + 1));
}

#[test]
fn sync_commit_arrived_excludes_caught_spam() {
    let tmp = TempDir::new().expect("tempdir");
    let mail_root = tmp.path().join("Mail");
    let db_path = tmp.path().join("index.sqlite");
    seed_spam_fixture_maildir(&mail_root);
    let cfg = MailConfig {
        root: mail_root.to_string_lossy().into_owned(),
        readonly: true,
        ..MailConfig::default()
    };
    let mut conn = open_writer(&db_path).expect("open db");
    index_maildir(&mut conn, &cfg, |_, _| {}).expect("initial index");
    romacs_mail::spam::train_initial(&mut conn).expect("train");

    let spam_path = write_msg(
        &mail_root,
        "Acct/Inbox/new",
        "3000.1",
        "Message-ID: <sync-spam@promo.invalid>\r\n\
         Authentication-Results: mx.example.org; dkim=fail; spf=fail; dmarc=fail\r\n\
         From: Promo <deals@casino-jackpot.invalid>\r\n\
         To: Me <me@example.org>\r\n\
         Subject: Urgent casino jackpot bonus\r\n\r\n\
         Claim your free crypto casino jackpot bonus at https://claim.casino-jackpot.invalid/now\r\n",
    );
    let ham_path = write_msg(
        &mail_root,
        "Acct/Inbox/new",
        "3001.2",
        "Message-ID: <sync-ham@example.org>\r\n\
         From: Alice <alice@example.org>\r\n\
         To: Me <me@example.org>\r\n\
         Subject: Re: Project roadmap\r\n\r\n\
         Ready to merge the Rust patch after unit tests.\r\n",
    );
    let commit = romacs_mail::sync::store::SyncCommit {
        account: "Acct".into(),
        folder: "INBOX".into(),
        local_folder: "Acct/Inbox".into(),
        uidvalidity: 1,
        highest: 2,
        new_files: vec![spam_path, ham_path],
        ..romacs_mail::sync::store::SyncCommit::default()
    };
    let out = romacs_mail::sync::store::apply_commit(&mut conn, &cfg, &commit).expect("commit");
    assert_eq!(out.inbox_arrivals, 1);
    assert_eq!(out.new_threads.len(), 1);
    assert_eq!(message_tags(&conn, "sync-spam@promo.invalid"), vec!["spam", "unread"]);
    assert_eq!(message_tags(&conn, "sync-ham@example.org"), vec!["inbox", "unread"]);
}

#[test]
fn tag_shown_skips_what_a_search_hides() {
    let tmp = TempDir::new().expect("tempdir");
    let mail_root = tmp.path().join("Mail");
    let db_path = tmp.path().join("index.sqlite");
    for (name, id) in [("1.1:2,S", "a"), ("2.2:2,S", "b"), ("3.3:2,S", "hidden")] {
        write_msg(
            &mail_root,
            "Inbox/cur",
            name,
            &format!(
                "Message-ID: <{id}@example.test>\r\nFrom: Ann <ann@example.test>\r\n\
                 Subject: {id}\r\nDate: Mon, 01 Dec 2026 10:00:00 +0000\r\n\r\nText.\r\n"
            ),
        );
    }
    let cfg = MailConfig {
        root: mail_root.to_string_lossy().into_owned(),
        ignore: Vec::new(),
        readonly: true,
        accounts: Vec::new(),
        extra: serde_json::Map::new(),
    };
    let mut conn = open_writer(&db_path).expect("open db");
    index_maildir(&mut conn, &cfg, |_, _| {}).expect("index");
    apply_tags(&mut conn, "id:hidden@example.test", &["spam".into()], &[], 0, 0, true).unwrap();

    // What the view shows: spam it does not name stays untouched.
    let shown = apply_tags_shown(&mut conn, "subject:a or subject:hidden", true, &["x".into()], &[], 0, 0, true).unwrap();
    assert_eq!(shown.messages_changed, 1);
    // Narrowed to a filter's rows, as `*' sends it under `/'.
    let within = apply_tags_shown(
        &mut conn,
        "(*) and (id:\"b@example.test\" or id:\"hidden@example.test\")",
        true,
        &["y".into()],
        &[],
        0,
        0,
        true,
    )
    .unwrap();
    assert_eq!(within.messages_changed, 1);
    // Naming spam shows it; and the plain tag still reaches everything.
    let named = apply_tags_shown(&mut conn, "tag:spam", true, &["z".into()], &[], 0, 0, true).unwrap();
    assert_eq!(named.messages_changed, 1);
    let all = apply_tags(&mut conn, "*", &["w".into()], &[], 0, 0, true).unwrap();
    assert_eq!(all.messages_changed, 3);
}
