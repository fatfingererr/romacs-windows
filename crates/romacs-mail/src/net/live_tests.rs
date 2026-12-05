use std::env;
use std::fs;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::*;

#[derive(Debug, Clone)]
struct LiveEnv {
    own_addr: String,
    own_smtp_host: String,
    own_smtp_port: u16,
    own_imap_host: String,
    own_imap_port: u16,
    gmail_addr: String,
    gmail_smtp_host: String,
    gmail_smtp_port: u16,
    gmail_imap_host: String,
    gmail_imap_port: u16,
    gmail_pass: String,
}

fn home_dir() -> PathBuf {
    PathBuf::from(env::var_os("HOME").expect("HOME set"))
}

fn parse_isync_kv(path: &PathBuf) -> Vec<(String, String)> {
    let text = fs::read_to_string(path).expect("read isyncrc");
    text.lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                return None;
            }
            let (k, v) = trimmed.split_once(char::is_whitespace)?;
            Some((k.to_string(), v.trim().trim_matches('"').to_string()))
        })
        .collect()
}

fn find_kv(pairs: &[(String, String)], key: &str) -> String {
    pairs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map_or_else(
            || panic!("missing {key} in isyncrc"),
            |(_, v)| v.clone(),
        )
}

fn parse_init_smtp(init_text: &str, addr: &str) -> (String, u16) {
    let block_start = init_text
        .find("defvar thanos/mail-accounts")
        .expect("thanos/mail-accounts in init.el");
    let block = &init_text[block_start..];
    let idx = block
        .find(&format!("\"{addr}\""))
        .expect("address in init.el thanos/mail-accounts");
    let slice = &block[idx..];
    let end = slice.find(')').unwrap_or(slice.len());
    let entry = &slice[..end];
    let server = extract_lisp_string_after(entry, ":server");
    let port: u16 = extract_lisp_token_after(entry, ":port")
        .parse()
        .expect("valid port");
    (server, port)
}

fn extract_lisp_string_after(entry: &str, kw: &str) -> String {
    let after = &entry[entry.find(kw).expect("keyword") + kw.len()..];
    let first_q = after.find('"').expect("opening quote") + 1;
    let rest = &after[first_q..];
    let second_q = rest.find('"').expect("closing quote");
    rest[..second_q].to_string()
}

fn extract_lisp_token_after(entry: &str, kw: &str) -> String {
    let after = entry[entry.find(kw).expect("keyword") + kw.len()..].trim_start();
    after
        .split(|c: char| c.is_whitespace() || c == ')')
        .next()
        .expect("token")
        .to_string()
}

fn load_live_env() -> LiveEnv {
    let home = home_dir();
    let gmail_kv = parse_isync_kv(&home.join(".config/isyncrc"));
    let own_kv = parse_isync_kv(&home.join(".config/isyncrc-mail-vps-production"));
    let init_text = fs::read_to_string(home.join(".config/romacs/init.el")).expect("read init.el");

    let own_addr = find_kv(&own_kv, "User");
    let gmail_addr = find_kv(&gmail_kv, "User");
    let (own_smtp_host, own_smtp_port) = parse_init_smtp(&init_text, &own_addr);
    let (gmail_smtp_host, gmail_smtp_port) = parse_init_smtp(&init_text, &gmail_addr);

    let pass_cmd = find_kv(&gmail_kv, "PassCmd");
    let gmail_pass = pass_cmd
        .strip_prefix("pass ")
        .expect("gmail PassCmd starts with pass")
        .trim()
        .to_string();

    LiveEnv {
        own_addr,
        own_smtp_host,
        own_smtp_port,
        own_imap_host: find_kv(&own_kv, "Host"),
        own_imap_port: find_kv(&own_kv, "Port").parse().expect("port"),
        gmail_addr,
        gmail_smtp_host,
        gmail_smtp_port,
        gmail_imap_host: find_kv(&gmail_kv, "Host"),
        gmail_imap_port: find_kv(&gmail_kv, "Port").parse().expect("port"),
        gmail_pass,
    }
}

fn verify_allowlist_env(live: &LiveEnv) {
    let raw = env::var(ALLOW_RCPT_ENV).expect("ROMACS_MAIL_ALLOW_RCPT must be set for live tests");
    let parts: Vec<String> = raw
        .split(',')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(parts.len(), 2, "ROMACS_MAIL_ALLOW_RCPT must list exactly the 2 owner accounts");
    assert!(parts.contains(&live.own_addr.to_ascii_lowercase()));
    assert!(parts.contains(&live.gmail_addr.to_ascii_lowercase()));
}

fn build_accounts(live: &LiveEnv) -> (AccountConfig, AccountConfig) {
    let own = AccountConfig {
        name: "own-domain".to_string(),
        address: live.own_addr.clone(),
        display: None,
        maildir: "mail-vps".to_string(),
        smtp: Some(SmtpConfig {
            host: live.own_smtp_host.clone(),
            port: live.own_smtp_port,
            tls: TlsMode::Starttls,
            user: live.own_addr.clone(),
            // Deliberately None to verify auth-source-pass lookup (HOST:PORT/USER).
            pass: None,
        }),
        imap: Some(ImapConfig {
            host: live.own_imap_host.clone(),
            port: live.own_imap_port,
            tls: TlsMode::Tls,
            user: live.own_addr.clone(),
            pass: Some(format!("mail-vps/{}", live.own_addr)),
            sync: SyncMode::Pull,
            folders: vec![
                ("INBOX".to_string(), Some(SyncMode::Pull)),
                ("Sent".to_string(), Some(SyncMode::PullPush)),
            ],
            idle: Some("INBOX".to_string()),
        }),
        sent: Some("Sent".to_string()),
    };
    let gmail = AccountConfig {
        name: "gmail".to_string(),
        address: live.gmail_addr.clone(),
        display: None,
        maildir: "MUSofia".to_string(),
        smtp: Some(SmtpConfig {
            host: live.gmail_smtp_host.clone(),
            port: live.gmail_smtp_port,
            tls: TlsMode::Tls,
            user: live.gmail_addr.clone(),
            pass: Some(live.gmail_pass.clone()),
        }),
        imap: Some(ImapConfig {
            host: live.gmail_imap_host.clone(),
            port: live.gmail_imap_port,
            tls: TlsMode::Tls,
            user: live.gmail_addr.clone(),
            pass: Some(live.gmail_pass.clone()),
            sync: SyncMode::TwoWay,
            folders: vec![("*".to_string(), None)],
            idle: Some("INBOX".to_string()),
        }),
        sent: Some("[Gmail]/Sent Mail".to_string()),
    };
    (own, gmail)
}

fn format_rfc2822_test_message(from: &str, to: &str, subject: &str, msg_id: &str) -> Vec<u8> {
    format!(
        "From: {from}\r\nTo: {to}\r\nSubject: {subject}\r\nMessage-ID: {msg_id}\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nAutomated romacs-mail lane network test.\r\n.dot-stuffed line check.\r\n"
    )
    .into_bytes()
}

fn inspect_mailbox_readonly(label: &str, client: &mut ImapClient<TlsStream>) {
    let boxes = client.list("", "*").expect("LIST");
    let sel = client.examine("INBOX").expect("EXAMINE INBOX");
    assert!(sel.read_only, "{label} EXAMINE must be read-only");
    let uids = client.uid_search("ALL").expect("UID SEARCH ALL");
    let last20: Vec<u32> = uids.iter().rev().take(20).copied().rev().collect();
    let mut fetched_headers = Vec::new();
    if let (Some(&first), Some(&last)) = (last20.first(), last20.last()) {
        fetched_headers = client
            .uid_fetch_headers(&format!("{first}:{last}"))
            .expect("UID FETCH headers");
    }
    let sample_uid = last20.last().copied().expect("at least one message in INBOX");
    let body = client.uid_fetch_body(sample_uid).expect("UID FETCH body");
    assert!(!body.is_empty());
    println!(
        "[{label}] caps={} folders={} INBOX exists={} uidvalidity={:?} uidnext={:?} last20_fetched={} sample_uid={} body_bytes={}",
        client.capabilities().len(),
        boxes.len(),
        sel.exists,
        sel.uid_validity,
        sel.uid_next,
        fetched_headers.len(),
        sample_uid,
        body.len(),
    );
}

fn verify_gmail_flag_toggle(gmail_imap: &mut ImapClient<TlsStream>, msg_id: &str) {
    let gmail_rw = gmail_imap.select("INBOX").expect("SELECT Gmail INBOX");
    let mut found_uid = None;
    for _ in 0..5 {
        let uids = gmail_imap
            .uid_search(&format!("HEADER MESSAGE-ID \"{msg_id}\""))
            .expect("UID SEARCH by Message-ID");
        if let Some(&u) = uids.last() {
            found_uid = Some(u);
            break;
        }
        thread::sleep(Duration::from_secs(2));
        let _ = gmail_imap.noop();
    }
    let test_uid = found_uid.expect("lane test message delivered to Gmail INBOX");
    gmail_imap
        .uid_store_flags(&test_uid.to_string(), FlagOp::Add, &["\\Flagged"])
        .expect("add \\Flagged");
    let after_add = gmail_imap
        .uid_fetch_headers(&test_uid.to_string())
        .expect("fetch after add");
    assert!(
        after_add
            .first()
            .is_some_and(|h| h.flags.iter().any(|f| f.eq_ignore_ascii_case("\\Flagged"))),
        "expected \\Flagged after +FLAGS.SILENT"
    );
    gmail_imap
        .uid_store_flags(&test_uid.to_string(), FlagOp::Remove, &["\\Flagged"])
        .expect("remove \\Flagged");
    let after_rm = gmail_imap
        .uid_fetch_headers(&test_uid.to_string())
        .expect("fetch after remove");
    assert!(
        after_rm
            .first()
            .is_some_and(|h| !h.flags.iter().any(|f| f.eq_ignore_ascii_case("\\Flagged"))),
        "expected \\Flagged cleared after -FLAGS.SILENT"
    );
    println!(
        "[gmail UID STORE] INBOX exists={} test_uid={} +\\Flagged verified then -\\Flagged restored",
        gmail_rw.exists, test_uid
    );
}

#[test]
#[ignore = "live network test against the owner's two mail accounts; requires ROMACS_MAIL_ALLOW_RCPT"]
fn live_smtp_and_imap_end_to_end() {
    let live = load_live_env();
    verify_allowlist_env(&live);
    let (own, gmail) = build_accounts(&live);

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("time")
        .as_secs();
    let dir = tempfile::tempdir().expect("tempdir");

    let bad_path = dir.path().join("bad.eml");
    fs::write(
        &bad_path,
        format!(
            "From: {}\r\nTo: forbidden@example.invalid\r\nSubject: refused\r\n\r\nno\r\n",
            own.address
        ),
    )
    .expect("write bad msg");
    let refused = send_message(&own, &bad_path).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::Refused);
    println!(
        "[allowlist] refused outside-list recipient before connect: {}",
        refused.kind.as_str()
    );

    let mut own_imap =
        ImapClient::connect(own.imap.as_ref().expect("own imap"), NetTimeouts::default())
            .expect("connect own imap");
    inspect_mailbox_readonly("own-imap", &mut own_imap);

    let mut gmail_imap =
        ImapClient::connect(gmail.imap.as_ref().expect("gmail imap"), NetTimeouts::default())
            .expect("connect gmail imap");
    inspect_mailbox_readonly("gmail-imap", &mut gmail_imap);

    let msg_id_to_gmail = format!("<romacs-lane-{now_secs}-own-to-gmail@thanosapollo.org>");
    let subject = format!("romacs-mail lane test {now_secs}");
    let raw_to_gmail =
        format_rfc2822_test_message(&own.address, &gmail.address, &subject, &msg_id_to_gmail);
    let path_to_gmail = dir.path().join("to_gmail.eml");
    fs::write(&path_to_gmail, &raw_to_gmail).expect("write to_gmail");

    let own_clone = own.clone();
    let path_clone = path_to_gmail.clone();
    let sender_1 = thread::spawn(move || {
        thread::sleep(Duration::from_secs(2));
        send_message(&own_clone, &path_clone)
    });
    let idle_gmail = gmail_imap.idle(Duration::from_secs(30)).expect("gmail IDLE");
    let receipt_1 = sender_1
        .join()
        .expect("sender_1 thread")
        .expect("SMTP own->gmail (auth-source pass=None)");
    println!(
        "[smtp own->gmail] accepted msg_id={:?} (pass=None auth-source); [gmail IDLE] {:?}",
        receipt_1.message_id, idle_gmail
    );

    let append_uid = own_imap
        .append("Sent", &["\\Seen"], None, &raw_to_gmail)
        .expect("APPEND to own Sent");
    println!("[own-imap APPEND Sent] append_uid={append_uid:?}");

    let msg_id_to_own = format!("<romacs-lane-{now_secs}-gmail-to-own@romacs.local>");
    let raw_to_own =
        format_rfc2822_test_message(&gmail.address, &own.address, &subject, &msg_id_to_own);
    let path_to_own = dir.path().join("to_own.eml");
    fs::write(&path_to_own, &raw_to_own).expect("write to_own");

    let gmail_clone = gmail.clone();
    let path_clone2 = path_to_own.clone();
    let sender_2 = thread::spawn(move || {
        thread::sleep(Duration::from_secs(2));
        send_message(&gmail_clone, &path_clone2)
    });
    let idle_own = own_imap.idle(Duration::from_secs(30)).expect("own IDLE");
    let receipt_2 = sender_2
        .join()
        .expect("sender_2 thread")
        .expect("SMTP gmail->own");
    println!(
        "[smtp gmail->own] accepted msg_id={:?}; [own IDLE] {:?}",
        receipt_2.message_id, idle_own
    );

    verify_gmail_flag_toggle(&mut gmail_imap, &msg_id_to_gmail);
    own_imap.logout().expect("own logout");
    gmail_imap.logout().expect("gmail logout");
}
