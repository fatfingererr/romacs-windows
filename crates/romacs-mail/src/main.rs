//! CLI entry point for `romacs-mail`: daemon (`serve`), one-shot `index`/`import-notmuch`,
//! and socket clients (`search`, `count`, `show`, `part`, `tag`, `status`).
#![forbid(unsafe_code)]

use romacs_mail::client::MailClient;
use romacs_mail::db::index::index_maildir;
use romacs_mail::db::notmuch::{import_from_notmuch_cmd, import_notmuch_dump};
use romacs_mail::db::schema::{
    default_index_path, default_socket_path, default_tmp_dir, open_reader, open_writer,
};
use romacs_mail::db::search::read_thread_page;
use romacs_mail::model::{MailConfig, MailError, SearchReply};
use romacs_mail::query::date::parse_utc_offset_hhmm;
use romacs_mail::server::{ServerPaths, run_serve};
use romacs_mail::spam::train_initial;
use serde_json::json;
use std::fs::File;
use std::io::BufReader;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("romacs-mail: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), MailError> {
    let Some(cmd) = args.first().map(String::as_str) else {
        return Err(MailError::Invalid(usage().into()));
    };
    let rest = &args[1..];
    match cmd {
        "serve" => cmd_serve(rest),
        "index" => cmd_index(rest),
        "import-notmuch" => cmd_import_notmuch(rest),
        "train" => cmd_train(rest),
        "search" => cmd_search(rest),
        "count" => cmd_count(rest),
        "show" => cmd_show(rest),
        "part" => cmd_part(rest),
        "tag" => cmd_tag(rest),
        "send" => cmd_send(rest),
        "status" => cmd_status(rest),
        "sync" => cmd_sync(rest),
        "-h" | "--help" | "help" => {
            println!("{}", usage());
            Ok(())
        }
        other => Err(MailError::Invalid(format!(
            "unknown subcommand '{other}'\n{}",
            usage()
        ))),
    }
}

fn usage() -> &'static str {
    "usage: romacs-mail <serve|index|import-notmuch|train|search|count|show|part|tag|send|status|sync> [args]\n       romacs-mail sync [--dry-run] [ACCOUNT]"
}

fn cmd_serve(args: &[String]) -> Result<(), MailError> {
    let mut index_path = default_index_path();
    let mut socket_path = default_socket_path();
    let mut tmp_dir = default_tmp_dir();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--index" => {
                index_path = PathBuf::from(next_arg(args, &mut i, "--index")?);
            }
            "--socket" => {
                socket_path = PathBuf::from(next_arg(args, &mut i, "--socket")?);
            }
            "--tmp-dir" => {
                tmp_dir = PathBuf::from(next_arg(args, &mut i, "--tmp-dir")?);
            }
            other => return Err(MailError::Invalid(format!("unknown flag: {other}"))),
        }
        i += 1;
    }
    run_serve(ServerPaths {
        index_path,
        socket_path,
        tmp_dir,
    })
}

fn cmd_index(args: &[String]) -> Result<(), MailError> {
    let mut root = String::new();
    let mut index_path = default_index_path();
    let mut ignore = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => next_arg(args, &mut i, "--root")?.clone_into(&mut root),
            "--index" => index_path = PathBuf::from(next_arg(args, &mut i, "--index")?),
            "--ignore" => {
                let pat = next_arg(args, &mut i, "--ignore")?;
                ignore.extend(pat.split(',').map(str::to_owned));
            }
            other => return Err(MailError::Invalid(format!("unknown flag: {other}"))),
        }
        i += 1;
    }
    if root.is_empty() {
        return Err(MailError::Invalid("index requires --root DIR".into()));
    }
    let cfg = MailConfig {
        root,
        ignore,
        readonly: true,
        accounts: Vec::new(),
        extra: serde_json::Map::new(),
    };
    let mut conn = open_writer(&index_path)?;
    let stats = index_maildir(&mut conn, &cfg, |done, total| {
        if done == 0 || done == total || done % 50_000 == 0 {
            eprintln!("indexed {done}/{total}");
        }
    })?;
    let msgs: i64 = conn.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))?;
    let threads: i64 = conn.query_row("SELECT COUNT(*) FROM threads", [], |r| r.get(0))?;
    println!(
        "{}",
        json!({
            "files_scanned": stats.files_scanned,
            "messages_added": stats.messages_added,
            "files_removed": stats.files_removed,
            "messages": msgs,
            "threads": threads,
        })
    );
    Ok(())
}

fn cmd_import_notmuch(args: &[String]) -> Result<(), MailError> {
    let mut index_path = default_index_path();
    let mut file_path: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--index" => index_path = PathBuf::from(next_arg(args, &mut i, "--index")?),
            "--file" => file_path = Some(PathBuf::from(next_arg(args, &mut i, "--file")?)),
            other => return Err(MailError::Invalid(format!("unknown flag: {other}"))),
        }
        i += 1;
    }
    let mut conn = open_writer(&index_path)?;
    let stats = match file_path {
        Some(path) => import_notmuch_dump(&mut conn, BufReader::new(File::open(path)?))?,
        None => import_from_notmuch_cmd(&mut conn)?,
    };
    println!(
        "{}",
        json!({
            "lines_read": stats.lines_read,
            "messages_matched": stats.messages_matched,
            "tags_written": stats.tags_written,
        })
    );
    Ok(())
}

fn cmd_train(args: &[String]) -> Result<(), MailError> {
    let mut index_path = default_index_path();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--index" => index_path = PathBuf::from(next_arg(args, &mut i, "--index")?),
            other => return Err(MailError::Invalid(format!("unknown flag: {other}"))),
        }
        i += 1;
    }
    let mut conn = open_writer(&index_path)?;
    conn.busy_timeout(std::time::Duration::from_mins(1))?;
    let stats = train_initial(&mut conn)?;
    println!("{}", serde_json::to_string(&stats)?);
    Ok(())
}

fn cmd_search(args: &[String]) -> Result<(), MailError> {
    let mut socket_path = default_socket_path();
    let mut limit = 50usize;
    let mut raw_sql = false;
    let mut terms = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--socket" => socket_path = PathBuf::from(next_arg(args, &mut i, "--socket")?),
            "--limit" => {
                let v = next_arg(args, &mut i, "--limit")?;
                limit = v
                    .parse()
                    .map_err(|_| MailError::Invalid(format!("invalid --limit: {v}")))?;
            }
            "--sql" => raw_sql = true,
            other => terms.push(other),
        }
        i += 1;
    }
    let query = terms.join(" ");
    let mut client = MailClient::connect(&socket_path)?;
    let res = client.call(
        "search",
        &json!({ "query": query, "utc_offset": cli_utc_offset() }),
    )?;
    if raw_sql {
        println!("{res}");
        return Ok(());
    }
    let reply: SearchReply = serde_json::from_value(res)?;
    let conn = open_reader(std::path::Path::new(&client.hello().index))?;
    let rows = read_thread_page(&conn, &reply, limit)?;
    println!("{}", serde_json::to_string(&rows)?);
    Ok(())
}

fn cmd_count(args: &[String]) -> Result<(), MailError> {
    let (socket_path, rest) = split_socket_flag(args)?;
    let query = rest.join(" ");
    let mut client = MailClient::connect(&socket_path)?;
    let res = client.call(
        "count",
        &json!({ "query": query, "utc_offset": cli_utc_offset() }),
    )?;
    println!("{res}");
    Ok(())
}

fn cmd_show(args: &[String]) -> Result<(), MailError> {
    let (socket_path, rest) = split_socket_flag(args)?;
    let thread_str = rest
        .first()
        .ok_or_else(|| MailError::Invalid("show requires THREAD_ID".into()))?;
    let thread_id: i64 = thread_str
        .strip_prefix("thread:")
        .unwrap_or(thread_str)
        .parse()
        .map_err(|_| MailError::Invalid(format!("invalid thread id: {thread_str}")))?;
    let mut client = MailClient::connect(&socket_path)?;
    let res = client.call("show", &json!({ "thread": thread_id }))?;
    println!("{res}");
    Ok(())
}

fn cmd_part(args: &[String]) -> Result<(), MailError> {
    let (socket_path, rest) = split_socket_flag(args)?;
    if rest.len() < 2 {
        return Err(MailError::Invalid("part requires MESSAGE_ID PART_NO".into()));
    }
    let msg_id: i64 = rest[0]
        .parse()
        .map_err(|_| MailError::Invalid(format!("invalid message id: {}", rest[0])))?;
    let part_no: i64 = rest[1]
        .parse()
        .map_err(|_| MailError::Invalid(format!("invalid part number: {}", rest[1])))?;
    let mut client = MailClient::connect(&socket_path)?;
    let res = client.call("part", &json!({ "message": msg_id, "part": part_no }))?;
    println!("{res}");
    Ok(())
}

fn cmd_tag(args: &[String]) -> Result<(), MailError> {
    let (socket_path, rest) = split_socket_flag(args)?;
    let mut add = Vec::new();
    let mut remove = Vec::new();
    let mut query_parts = Vec::new();
    let mut in_query = false;
    for tok in rest {
        if !in_query && tok == "--" {
            in_query = true;
            continue;
        }
        if !in_query {
            if let Some(t) = tok.strip_prefix('+') {
                add.push(t.to_owned());
                continue;
            }
            if let Some(t) = tok.strip_prefix('-') {
                remove.push(t.to_owned());
                continue;
            }
            in_query = true;
        }
        query_parts.push(tok);
    }
    let query = query_parts.join(" ");
    let mut client = MailClient::connect(&socket_path)?;
    let res = client.call(
        "tag",
        &json!({ "query": query, "add": add, "remove": remove, "utc_offset": cli_utc_offset() }),
    )?;
    println!("{res}");
    Ok(())
}

fn cmd_send(args: &[String]) -> Result<(), MailError> {
    let mut socket_path = default_socket_path();
    let mut from = String::new();
    let mut path = String::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--socket" => socket_path = PathBuf::from(next_arg(args, &mut i, "--socket")?),
            "--from" => next_arg(args, &mut i, "--from")?.clone_into(&mut from),
            other if path.is_empty() => other.clone_into(&mut path),
            other => return Err(MailError::Invalid(format!("unexpected argument: {other}"))),
        }
        i += 1;
    }
    if path.is_empty() || from.is_empty() {
        return Err(MailError::Invalid("send requires --from ADDR PATH".into()));
    }
    let mut client = MailClient::connect(&socket_path)?;
    let res = client.call("send", &json!({ "path": path, "from": from }))?;
    println!("{res}");
    Ok(())
}

fn cmd_status(args: &[String]) -> Result<(), MailError> {
    let (socket_path, _) = split_socket_flag(args)?;
    let mut client = MailClient::connect(&socket_path)?;
    let res = client.call("status", &json!({}))?;
    println!("{res}");
    Ok(())
}

fn cmd_sync(args: &[String]) -> Result<(), MailError> {
    let (socket_path, rest) = split_socket_flag(args)?;
    let dry_run = rest.contains(&"--dry-run");
    let account = rest.iter().find(|a| !a.starts_with("--"));
    let mut client = MailClient::connect(&socket_path)?;
    let res = client.call("sync", &json!({ "account": account, "dry_run": dry_run }))?;
    println!("{res}");
    Ok(())
}

fn split_socket_flag(args: &[String]) -> Result<(PathBuf, Vec<&str>), MailError> {
    let mut socket_path = default_socket_path();
    let mut rest = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--socket" {
            socket_path = PathBuf::from(next_arg(args, &mut i, "--socket")?);
        } else {
            rest.push(args[i].as_str());
        }
        i += 1;
    }
    Ok((socket_path, rest))
}

fn cli_utc_offset() -> i64 {
    std::process::Command::new("date")
        .arg("+%z")
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .and_then(|s| parse_utc_offset_hhmm(&s))
        .unwrap_or(0)
}

fn next_arg<'a>(args: &'a [String], idx: &mut usize, flag: &str) -> Result<&'a str, MailError> {
    *idx += 1;
    args.get(*idx)
        .map(String::as_str)
        .ok_or_else(|| MailError::Invalid(format!("{flag} requires a value")))
}
