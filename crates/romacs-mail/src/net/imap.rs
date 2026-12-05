use std::fmt::Write as _;
use std::io::{self, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use super::auth::resolve_password;
use super::config::{ImapConfig, SecretString, TlsMode};
use super::imap_parse::{
    AppendUid, IdleEvent, ImapResponse, MailboxInfo, MessageHeaderInfo, ResponseCode,
    SelectedMailbox, StatusKind, Untagged, UntaggedEvent, fetch_items_to_body,
    fetch_items_to_header_info, parse_raw_line, read_raw_line, untagged_to_event,
};
use super::tls::TlsStream;
use super::{ErrorKind, NetError, NetTimeouts};

/// Flag mutation mode for `UID STORE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlagOp {
    Add,
    Remove,
    Replace,
}

impl FlagOp {
    fn command_token(self) -> &'static str {
        match self {
            Self::Add => "+FLAGS.SILENT",
            Self::Remove => "-FLAGS.SILENT",
            Self::Replace => "FLAGS.SILENT",
        }
    }
}

/// Socket read-timeout control used by `ImapClient::idle`.
pub trait TimeoutControl {
    /// Set or clear the underlying socket's read timeout.
    ///
    /// # Errors
    ///
    /// Propagates socket `set_read_timeout` I/O errors.
    fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()>;
}

impl TimeoutControl for TlsStream {
    fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        TlsStream::set_read_timeout(self, timeout)
    }
}

impl TimeoutControl for TcpStream {
    fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        TcpStream::set_read_timeout(self, timeout)
    }
}

/// Blocking `IMAP4rev1` + `IDLE` + `UIDPLUS` client.
pub struct ImapClient<S: Read + Write = TlsStream> {
    reader: BufReader<S>,
    next_tag: u32,
    capabilities: Vec<String>,
    read_timeout: Duration,
}

impl ImapClient<TlsStream> {
    /// Connect to an IMAP server (TLS or STARTTLS), authenticate via `LOGIN`, and load capabilities.
    ///
    /// # Errors
    ///
    /// Returns `Auth`, `Network`, or `Imap` errors if connecting or authenticating fails.
    pub fn connect(config: &ImapConfig, timeouts: NetTimeouts) -> Result<Self, NetError> {
        let password = resolve_password(config.pass.as_deref(), &config.host, config.port, &config.user)?;
        let (mut client, preauth) = match config.tls {
            TlsMode::Tls => {
                let stream = TlsStream::connect_tls(&config.host, config.port, timeouts)?;
                Self::from_connected_stream(stream, timeouts.read)?
            }
            TlsMode::Starttls => {
                let stream = TlsStream::connect_tcp(&config.host, config.port, timeouts)?;
                let (client, preauth) = Self::from_connected_stream(stream, timeouts.read)?;
                let upgraded = client.upgrade_starttls(&config.host)?;
                (upgraded, preauth)
            }
        };
        if !preauth {
            client.login(&config.user, &password)?;
        }
        if client.capabilities.is_empty() {
            client.capability()?;
        }
        Ok(client)
    }

    /// A second handle on the connection's socket (see
    /// [`TlsStream::try_clone_socket`]).
    ///
    /// # Errors
    ///
    /// Propagates `try_clone` I/O errors.
    pub fn socket(&self) -> std::io::Result<std::net::TcpStream> {
        self.reader.get_ref().try_clone_socket()
    }

    fn upgrade_starttls(mut self, host: &str) -> Result<Self, NetError> {
        let (_, code) = self.run_simple("STARTTLS", ErrorKind::Imap)?;
        let _ = code;
        if !self.reader.buffer().is_empty() {
            return Err(NetError::new(
                ErrorKind::Imap,
                "unexpected pipelined bytes after IMAP STARTTLS",
            ));
        }
        let upgraded = self.reader.into_inner().upgrade_starttls(host)?;
        self.reader = BufReader::new(upgraded);
        self.capabilities.clear();
        Ok(self)
    }
}

impl<S: Read + Write> ImapClient<S> {
    /// Wrap a connected stream, read the server greeting, and report whether the server sent `PREAUTH`.
    ///
    /// # Errors
    ///
    /// Returns `Network` or `Imap` errors if the server greeting cannot be read or is rejected.
    pub fn from_connected_stream(stream: S, read_timeout: Duration) -> Result<(Self, bool), NetError> {
        let mut client = Self {
            reader: BufReader::new(stream),
            next_tag: 1,
            capabilities: Vec::new(),
            read_timeout,
        };
        let greeting = client.read_response()?;
        match greeting {
            ImapResponse::Untagged(Untagged::Status {
                status: StatusKind::Ok,
                code,
                ..
            }) => {
                client.absorb_code(code.as_ref());
                Ok((client, false))
            }
            ImapResponse::Untagged(Untagged::Status {
                status: StatusKind::Preauth,
                code,
                ..
            }) => {
                client.absorb_code(code.as_ref());
                Ok((client, true))
            }
            other => Err(NetError::new(
                ErrorKind::Imap,
                format!("unexpected IMAP greeting: {other:?}"),
            )),
        }
    }

    /// Server capabilities collected from greeting, LOGIN, or `CAPABILITY`.
    pub fn capabilities(&self) -> &[String] {
        &self.capabilities
    }

    /// Case-insensitive capability check (e.g. `"IDLE"`, `"UIDPLUS"`).
    pub fn has_capability(&self, name: &str) -> bool {
        self.capabilities
            .iter()
            .any(|c| c.eq_ignore_ascii_case(name))
    }

    /// Authenticate with `LOGIN` without ever logging credentials.
    ///
    /// # Errors
    ///
    /// Returns `Auth` if the server rejects credentials, or `Network` on I/O failure.
    pub fn login(&mut self, user: &str, password: &SecretString) -> Result<(), NetError> {
        let tag = self.alloc_tag();
        if is_quotable_ascii(user) && is_quotable_ascii(password.expose_secret()) {
            let line = format!(
                "{tag} LOGIN {} {}\r\n",
                quote_imap_string(user),
                quote_imap_string(password.expose_secret())
            );
            self.write_all(line.as_bytes())?;
        } else {
            self.write_login_literals(&tag, user, password.expose_secret())?;
        }
        let (_, code) = self.read_until_tagged(&tag, ErrorKind::Auth, "LOGIN")?;
        if let Some(ResponseCode::Capability(caps)) = code {
            self.capabilities = caps;
        }
        Ok(())
    }

    /// Query `CAPABILITY` and update the cached capability list.
    ///
    /// # Errors
    ///
    /// Returns `Network` or `Imap` errors on transport or server failure.
    pub fn capability(&mut self) -> Result<Vec<String>, NetError> {
        let (untagged, _) = self.run_simple("CAPABILITY", ErrorKind::Imap)?;
        for item in untagged {
            if let Untagged::Capability(caps) = item {
                self.capabilities = caps;
            }
        }
        Ok(self.capabilities.clone())
    }

    /// Execute `LIST <reference> <pattern>`.
    ///
    /// # Errors
    ///
    /// Returns `Network` or `Imap` errors on transport or server failure.
    pub fn list(&mut self, reference: &str, pattern: &str) -> Result<Vec<MailboxInfo>, NetError> {
        let cmd = format!(
            "LIST {} {}",
            quote_imap_string(reference),
            quote_imap_string(pattern)
        );
        let (untagged, _) = self.run_simple(&cmd, ErrorKind::Imap)?;
        let mut mailboxes = Vec::new();
        for item in untagged {
            if let Untagged::List(info) = item {
                mailboxes.push(info);
            }
        }
        Ok(mailboxes)
    }

    /// Open a mailbox read-write with `SELECT`.
    ///
    /// # Errors
    ///
    /// Returns `Network` or `Imap` errors if the mailbox cannot be selected.
    pub fn select(&mut self, mailbox: &str) -> Result<SelectedMailbox, NetError> {
        self.open_mailbox("SELECT", mailbox, false)
    }

    /// Open a mailbox read-only with `EXAMINE`.
    ///
    /// # Errors
    ///
    /// Returns `Network` or `Imap` errors if the mailbox cannot be examined.
    pub fn examine(&mut self, mailbox: &str) -> Result<SelectedMailbox, NetError> {
        self.open_mailbox("EXAMINE", mailbox, true)
    }

    /// Execute `UID SEARCH <criteria>` and return matching UIDs.
    ///
    /// # Errors
    ///
    /// Returns `Network` or `Imap` errors on transport or server failure.
    pub fn uid_search(&mut self, criteria: &str) -> Result<Vec<u32>, NetError> {
        let cmd = format!("UID SEARCH {criteria}");
        let (untagged, _) = self.run_simple(&cmd, ErrorKind::Imap)?;
        let mut uids = Vec::new();
        for item in untagged {
            if let Untagged::Search(mut batch) = item {
                uids.append(&mut batch);
            }
        }
        Ok(uids)
    }

    /// Execute `UID FETCH <set> (UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER.FIELDS (MESSAGE-ID)])`.
    ///
    /// # Errors
    ///
    /// Returns `Network` or `Imap` errors on transport or server failure.
    pub fn uid_fetch_headers(
        &mut self,
        sequence_set: &str,
    ) -> Result<Vec<MessageHeaderInfo>, NetError> {
        let cmd = format!(
            "UID FETCH {sequence_set} (UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER.FIELDS (MESSAGE-ID)])"
        );
        let (untagged, _) = self.run_simple(&cmd, ErrorKind::Imap)?;
        let mut out = Vec::new();
        for item in untagged {
            if let Untagged::Fetch { items, .. } = item
                && let Some(info) = fetch_items_to_header_info(&items)
            {
                out.push(info);
            }
        }
        Ok(out)
    }

    /// Execute `UID FETCH <set> (UID FLAGS)`: flags only, cheap enough to poll.
    ///
    /// # Errors
    ///
    /// Returns `Network` or `Imap` errors on transport or server failure.
    pub fn uid_fetch_flags(
        &mut self,
        sequence_set: &str,
    ) -> Result<Vec<MessageHeaderInfo>, NetError> {
        let cmd = format!("UID FETCH {sequence_set} (UID FLAGS)");
        let (untagged, _) = self.run_simple(&cmd, ErrorKind::Imap)?;
        Ok(untagged
            .iter()
            .filter_map(|item| match item {
                Untagged::Fetch { items, .. } => fetch_items_to_header_info(items),
                _ => None,
            })
            .collect())
    }

    /// Execute `UID FETCH <uid> (BODY.PEEK[])` and return the raw message bytes.
    ///
    /// # Errors
    ///
    /// Returns `Network` or `Imap` errors if the body is absent or the request fails.
    pub fn uid_fetch_body(&mut self, uid: u32) -> Result<Vec<u8>, NetError> {
        let cmd = format!("UID FETCH {uid} (BODY.PEEK[])");
        let (untagged, _) = self.run_simple(&cmd, ErrorKind::Imap)?;
        for item in untagged {
            if let Untagged::Fetch { items, .. } = item
                && let Some((fetched_uid, body)) = fetch_items_to_body(&items)
                && fetched_uid.is_none_or(|u| u == uid)
            {
                return Ok(body);
            }
        }
        Err(NetError::new(
            ErrorKind::Imap,
            format!("server returned no BODY[] for UID {uid}"),
        ))
    }

    /// Execute `UID STORE <set> (+|-|)FLAGS.SILENT (<flags>)`.
    ///
    /// # Errors
    ///
    /// Returns `Network` or `Imap` errors on transport or server failure.
    pub fn uid_store_flags(
        &mut self,
        sequence_set: &str,
        op: FlagOp,
        flags: &[&str],
    ) -> Result<(), NetError> {
        let cmd = format!(
            "UID STORE {sequence_set} {} ({})",
            op.command_token(),
            flags.join(" ")
        );
        self.run_simple(&cmd, ErrorKind::Imap)?;
        Ok(())
    }

    /// Execute `APPEND` with optional flags and INTERNALDATE, returning `APPENDUID` when offered.
    ///
    /// # Errors
    ///
    /// Returns `Network` or `Imap` errors if the server rejects the append.
    pub fn append(
        &mut self,
        mailbox: &str,
        flags: &[&str],
        date: Option<&str>,
        message: &[u8],
    ) -> Result<Option<AppendUid>, NetError> {
        let tag = self.alloc_tag();
        let mut cmd = format!("{tag} APPEND {}", quote_imap_string(mailbox));
        if !flags.is_empty() {
            let _ = write!(cmd, " ({})", flags.join(" "));
        }
        if let Some(d) = date {
            let _ = write!(cmd, " {}", quote_imap_string(d));
        }
        let _ = write!(cmd, " {{{}}}\r\n", message.len());
        self.write_all(cmd.as_bytes())?;
        self.expect_continuation(&tag, "APPEND")?;
        self.write_all(message)?;
        self.write_all(b"\r\n")?;
        let (_, code) = self.read_until_tagged(&tag, ErrorKind::Imap, "APPEND")?;
        Ok(match code {
            Some(ResponseCode::AppendUid(au)) => Some(au),
            _ => None,
        })
    }

    /// Execute `NOOP` and return any untagged mailbox events received.
    ///
    /// # Errors
    ///
    /// Returns `Network` or `Imap` errors on transport or server failure.
    pub fn noop(&mut self) -> Result<Vec<UntaggedEvent>, NetError> {
        let (untagged, _) = self.run_simple("NOOP", ErrorKind::Imap)?;
        Ok(untagged.iter().filter_map(untagged_to_event).collect())
    }

    /// Send `LOGOUT` cleanly.
    ///
    /// # Errors
    ///
    /// Currently infallible; returns `Ok(())` even if the server closes early after `LOGOUT`.
    pub fn logout(mut self) -> Result<(), NetError> {
        let _ = self.run_simple("LOGOUT", ErrorKind::Imap);
        Ok(())
    }

    fn open_mailbox(
        &mut self,
        verb: &str,
        mailbox: &str,
        default_ro: bool,
    ) -> Result<SelectedMailbox, NetError> {
        let cmd = format!("{verb} {}", quote_imap_string(mailbox));
        let (untagged, code) = self.run_simple(&cmd, ErrorKind::Imap)?;
        let mut selected = SelectedMailbox {
            name: mailbox.to_string(),
            read_only: default_ro,
            ..SelectedMailbox::default()
        };
        for item in untagged {
            apply_select_untagged(&mut selected, item);
        }
        match code {
            Some(ResponseCode::ReadOnly) => selected.read_only = true,
            Some(ResponseCode::ReadWrite) => selected.read_only = false,
            _ => {}
        }
        Ok(selected)
    }

    fn run_simple(
        &mut self,
        command: &str,
        fail_kind: ErrorKind,
    ) -> Result<(Vec<Untagged>, Option<ResponseCode>), NetError> {
        let tag = self.alloc_tag();
        let line = format!("{tag} {command}\r\n");
        self.write_all(line.as_bytes())?;
        let verb = command.split_whitespace().next().unwrap_or("IMAP");
        self.read_until_tagged(&tag, fail_kind, verb)
    }

    fn write_login_literals(
        &mut self,
        tag: &str,
        user: &str,
        pass: &str,
    ) -> Result<(), NetError> {
        let first = format!("{tag} LOGIN {{{}}}\r\n", user.len());
        self.write_all(first.as_bytes())?;
        self.expect_continuation(tag, "LOGIN")?;
        let second = format!("{user} {{{}}}\r\n", pass.len());
        self.write_all(second.as_bytes())?;
        self.expect_continuation(tag, "LOGIN")?;
        self.write_all(pass.as_bytes())?;
        self.write_all(b"\r\n")
    }

    fn expect_continuation(&mut self, tag: &str, verb: &str) -> Result<(), NetError> {
        loop {
            match self.read_response()? {
                ImapResponse::Continuation(_) => return Ok(()),
                ImapResponse::Tagged {
                    tag: got,
                    status,
                    text,
                    ..
                } if got == tag => {
                    return Err(NetError::new(
                        ErrorKind::Imap,
                        format!("IMAP {verb} rejected ({status:?}): {text}"),
                    ));
                }
                ImapResponse::Untagged(_) | ImapResponse::Tagged { .. } => {}
            }
        }
    }

    fn read_until_tagged(
        &mut self,
        tag: &str,
        fail_kind: ErrorKind,
        verb: &str,
    ) -> Result<(Vec<Untagged>, Option<ResponseCode>), NetError> {
        let mut untagged = Vec::new();
        loop {
            match self.read_response()? {
                ImapResponse::Untagged(u) => {
                    if let Untagged::Capability(ref caps) = u {
                        self.capabilities.clone_from(caps);
                    }
                    untagged.push(u);
                }
                ImapResponse::Tagged {
                    tag: got,
                    status,
                    code,
                    text,
                } if got == tag => {
                    self.absorb_code(code.as_ref());
                    if status == StatusKind::Ok {
                        return Ok((untagged, code));
                    }
                    return Err(NetError::new(
                        fail_kind,
                        format!("IMAP {verb} failed ({status:?}): {text}"),
                    ));
                }
                ImapResponse::Continuation(_) | ImapResponse::Tagged { .. } => {}
            }
        }
    }

    fn absorb_code(&mut self, code: Option<&ResponseCode>) {
        if let Some(ResponseCode::Capability(caps)) = code {
            self.capabilities.clone_from(caps);
        }
    }

    fn alloc_tag(&mut self) -> String {
        let tag = format!("A{:04}", self.next_tag);
        self.next_tag += 1;
        tag
    }

    fn write_all(&mut self, data: &[u8]) -> Result<(), NetError> {
        let stream = self.reader.get_mut();
        stream
            .write_all(data)
            .map_err(|e| NetError::new(ErrorKind::Network, format!("IMAP write failed: {e}")))?;
        stream
            .flush()
            .map_err(|e| NetError::new(ErrorKind::Network, format!("IMAP flush failed: {e}")))
    }

    fn read_response(&mut self) -> Result<ImapResponse, NetError> {
        let raw = read_raw_line(&mut self.reader)
            .map_err(|e| NetError::new(ErrorKind::Network, format!("IMAP read failed: {e}")))?
            .ok_or_else(|| {
                NetError::new(
                    ErrorKind::Network,
                    "IMAP server closed connection unexpectedly",
                )
            })?;
        parse_raw_line(&raw)
    }
}

impl<S: Read + Write + TimeoutControl> ImapClient<S> {
    /// Enter `IDLE` until a mailbox event arrives or `timeout` elapses, then send `DONE`.
    ///
    /// # Errors
    ///
    /// Returns `Network` or `Imap` errors if entering, waiting in, or ending `IDLE` fails.
    pub fn idle(&mut self, timeout: Duration) -> Result<IdleEvent, NetError> {
        let tag = self.alloc_tag();
        self.write_all(format!("{tag} IDLE\r\n").as_bytes())?;
        if let Some(early) = self.wait_idle_continuation(&tag)? {
            self.finish_idle(&tag)?;
            return Ok(IdleEvent::Event(early));
        }
        let outcome = self.wait_idle_event(timeout);
        let _ = self.reader.get_ref().set_read_timeout(Some(self.read_timeout));
        let event = outcome?;
        let late = self.finish_idle(&tag)?;
        Ok(match (event, late) {
            (IdleEvent::Event(ev), _) | (IdleEvent::Timeout, Some(ev)) => IdleEvent::Event(ev),
            (IdleEvent::Timeout, None) => IdleEvent::Timeout,
        })
    }

    fn wait_idle_continuation(&mut self, tag: &str) -> Result<Option<UntaggedEvent>, NetError> {
        let mut early = None;
        loop {
            match self.read_response()? {
                ImapResponse::Continuation(_) => return Ok(early),
                ImapResponse::Untagged(u) => {
                    if early.is_none() {
                        early = untagged_to_event(&u);
                    }
                }
                ImapResponse::Tagged {
                    tag: got,
                    status,
                    text,
                    ..
                } if got == tag => {
                    return Err(NetError::new(
                        ErrorKind::Imap,
                        format!("IMAP IDLE rejected ({status:?}): {text}"),
                    ));
                }
                ImapResponse::Tagged { .. } => {}
            }
        }
    }

    fn wait_idle_event(&mut self, timeout: Duration) -> Result<IdleEvent, NetError> {
        let deadline = Instant::now() + timeout;
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Ok(IdleEvent::Timeout);
            }
            let remaining = deadline.saturating_duration_since(now);
            self.reader
                .get_ref()
                .set_read_timeout(Some(remaining))
                .map_err(|e| NetError::new(ErrorKind::Network, format!("set IDLE timeout: {e}")))?;
            match read_raw_line(&mut self.reader) {
                Ok(Some(raw)) => {
                    if let ImapResponse::Untagged(u) = parse_raw_line(&raw)?
                        && let Some(ev) = untagged_to_event(&u)
                    {
                        return Ok(IdleEvent::Event(ev));
                    }
                }
                Ok(None) => {
                    return Err(NetError::new(
                        ErrorKind::Network,
                        "IMAP server closed connection during IDLE",
                    ));
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    return Ok(IdleEvent::Timeout);
                }
                Err(e) => {
                    return Err(NetError::new(
                        ErrorKind::Network,
                        format!("IMAP IDLE read failed: {e}"),
                    ));
                }
            }
        }
    }

    fn finish_idle(&mut self, tag: &str) -> Result<Option<UntaggedEvent>, NetError> {
        self.write_all(b"DONE\r\n")?;
        let (untagged, _) = self.read_until_tagged(tag, ErrorKind::Imap, "IDLE")?;
        Ok(untagged.iter().find_map(untagged_to_event))
    }
}

fn apply_select_untagged(selected: &mut SelectedMailbox, item: Untagged) {
    match item {
        Untagged::Exists(n) => selected.exists = n,
        Untagged::Flags(flags) => selected.flags = flags,
        Untagged::Status {
            code: Some(code), ..
        } => match code {
            ResponseCode::UidValidity(v) => selected.uid_validity = Some(v),
            ResponseCode::UidNext(n) => selected.uid_next = Some(n),
            ResponseCode::ReadOnly => selected.read_only = true,
            ResponseCode::ReadWrite => selected.read_only = false,
            _ => {}
        },
        _ => {}
    }
}

fn is_quotable_ascii(s: &str) -> bool {
    s.bytes().all(|b| (0x20..=0x7e).contains(&b))
}

fn quote_imap_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        if ch == '\\' || ch == '"' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::thread;

    use super::*;

    fn spawn_mock_imap<F>(handler: F) -> (u16, thread::JoinHandle<()>)
    where
        F: FnOnce(BufReader<TcpStream>) + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let handle = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            handler(BufReader::new(stream));
        });
        (port, handle)
    }

    fn read_cmd(r: &mut BufReader<TcpStream>) -> String {
        let mut line = String::new();
        r.read_line(&mut line).expect("read cmd");
        line.trim_end_matches(['\r', '\n']).to_string()
    }

    fn send(r: &mut BufReader<TcpStream>, s: &str) {
        r.get_mut().write_all(s.as_bytes()).expect("write");
        r.get_mut().flush().expect("flush");
    }

    #[test]
    fn imap_login_examine_fetch_append_idle_and_store_over_loopback() {
        let (port, server) = spawn_mock_imap(|mut r| {
            send(&mut r, "* OK [CAPABILITY IMAP4rev1 IDLE UIDPLUS] Ready\r\n");
            let login = read_cmd(&mut r);
            assert_eq!(login, "A0001 LOGIN \"alice\" \"p\\\"ass\"");
            send(&mut r, "A0001 OK LOGIN completed\r\n");

            let list = read_cmd(&mut r);
            assert_eq!(list, "A0002 LIST \"\" \"*\"");
            send(&mut r, "* LIST (\\HasNoChildren) \"/\" \"INBOX\"\r\n");
            send(&mut r, "* LIST (\\HasNoChildren \\Sent) \"/\" \"Sent\"\r\n");
            send(&mut r, "A0002 OK LIST done\r\n");

            let examine = read_cmd(&mut r);
            assert_eq!(examine, "A0003 EXAMINE \"INBOX\"");
            send(&mut r, "* 2 EXISTS\r\n");
            send(&mut r, "* FLAGS (\\Seen \\Flagged)\r\n");
            send(&mut r, "* OK [UIDVALIDITY 777] ok\r\n");
            send(&mut r, "* OK [UIDNEXT 105] ok\r\n");
            send(&mut r, "A0003 OK [READ-ONLY] EXAMINE done\r\n");

            let search = read_cmd(&mut r);
            assert_eq!(search, "A0004 UID SEARCH ALL");
            send(&mut r, "* SEARCH 101 102\r\n");
            send(&mut r, "A0004 OK SEARCH done\r\n");

            let fetch_hdr = read_cmd(&mut r);
            assert!(fetch_hdr.starts_with("A0005 UID FETCH 101:102 "));
            let hdr = "Message-ID: <m1@ex.org>\r\n\r\n";
            send(
                &mut r,
                &format!(
                    "* 1 FETCH (UID 101 FLAGS (\\Seen) INTERNALDATE \"05-Dec-2026 01:02:03 +0000\" RFC822.SIZE 50 BODY[HEADER.FIELDS (MESSAGE-ID)] {{{}}}\r\n{})\r\n",
                    hdr.len(),
                    hdr
                ),
            );
            send(&mut r, "A0005 OK FETCH done\r\n");

            let fetch_body = read_cmd(&mut r);
            assert_eq!(fetch_body, "A0006 UID FETCH 101 (BODY.PEEK[])");
            send(&mut r, "* 1 FETCH (UID 101 BODY[] {11}\r\nHello world)\r\n");
            send(&mut r, "A0006 OK FETCH done\r\n");

            let store = read_cmd(&mut r);
            assert_eq!(store, "A0007 UID STORE 101 +FLAGS.SILENT (\\Flagged)");
            send(&mut r, "A0007 OK STORE done\r\n");

            let append = read_cmd(&mut r);
            assert_eq!(append, "A0008 APPEND \"Sent\" (\\Seen) {9}");
            send(&mut r, "+ Ready\r\n");
            let mut body = vec![0u8; 11];
            r.read_exact(&mut body).expect("append body");
            assert_eq!(&body, b"From: a\r\n\r\n");
            send(&mut r, "A0008 OK [APPENDUID 777 200] APPEND done\r\n");

            let idle = read_cmd(&mut r);
            assert_eq!(idle, "A0009 IDLE");
            send(&mut r, "+ idling\r\n");
            send(&mut r, "* 3 EXISTS\r\n");
            let done = read_cmd(&mut r);
            assert_eq!(done, "DONE");
            send(&mut r, "A0009 OK IDLE terminated\r\n");

            let logout = read_cmd(&mut r);
            assert_eq!(logout, "A0010 LOGOUT");
            send(&mut r, "* BYE\r\nA0010 OK LOGOUT done\r\n");
        });

        let stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        let (mut client, preauth) =
            ImapClient::from_connected_stream(stream, Duration::from_secs(5)).expect("greeting");
        assert!(!preauth);
        assert!(client.has_capability("IDLE"));
        assert!(client.has_capability("UIDPLUS"));

        client
            .login("alice", &SecretString::new("p\"ass".to_string()))
            .expect("login");
        let boxes = client.list("", "*").expect("list");
        assert_eq!(boxes.len(), 2);
        assert_eq!(boxes[1].name, "Sent");

        let sel = client.examine("INBOX").expect("examine");
        assert!(sel.read_only);
        assert_eq!(sel.exists, 2);
        assert_eq!(sel.uid_validity, Some(777));
        assert_eq!(sel.uid_next, Some(105));

        assert_eq!(client.uid_search("ALL").expect("search"), vec![101, 102]);
        let hdrs = client.uid_fetch_headers("101:102").expect("headers");
        assert_eq!(hdrs.len(), 1);
        assert_eq!(hdrs[0].uid, 101);
        assert_eq!(hdrs[0].message_id.as_deref(), Some("<m1@ex.org>"));

        let body = client.uid_fetch_body(101).expect("body");
        assert_eq!(body, b"Hello world");

        client
            .uid_store_flags("101", FlagOp::Add, &["\\Flagged"])
            .expect("store");

        let au = client
            .append("Sent", &["\\Seen"], None, b"From: a\r\n")
            .expect("append");
        assert_eq!(
            au,
            Some(AppendUid {
                uid_validity: 777,
                uid: 200
            })
        );

        let ev = client.idle(Duration::from_secs(2)).expect("idle");
        assert_eq!(ev, IdleEvent::Event(UntaggedEvent::Exists(3)));

        client.logout().expect("logout");
        server.join().expect("server");
    }

    #[test]
    fn imap_idle_times_out_and_sends_done() {
        let (port, server) = spawn_mock_imap(|mut r| {
            send(&mut r, "* OK Ready\r\n");
            let idle = read_cmd(&mut r);
            assert_eq!(idle, "A0001 IDLE");
            send(&mut r, "+ idling\r\n");
            let done = read_cmd(&mut r);
            assert_eq!(done, "DONE");
            send(&mut r, "A0001 OK IDLE done\r\n");
        });
        let stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        let (mut client, _) =
            ImapClient::from_connected_stream(stream, Duration::from_secs(5)).expect("greeting");
        let ev = client.idle(Duration::from_millis(80)).expect("idle timeout");
        assert_eq!(ev, IdleEvent::Timeout);
        server.join().expect("server");
    }

    #[test]
    fn imap_idle_returns_event_arriving_before_done_ok() {
        let (port, server) = spawn_mock_imap(|mut r| {
            send(&mut r, "* OK Ready\r\n");
            let idle = read_cmd(&mut r);
            assert_eq!(idle, "A0001 IDLE");
            send(&mut r, "+ idling\r\n");
            let done = read_cmd(&mut r);
            assert_eq!(done, "DONE");
            send(&mut r, "* 4 EXISTS\r\nA0001 OK IDLE done\r\n");
        });
        let stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        let (mut client, _) =
            ImapClient::from_connected_stream(stream, Duration::from_secs(5)).expect("greeting");
        let ev = client.idle(Duration::from_millis(50)).expect("idle late event");
        assert_eq!(ev, IdleEvent::Event(UntaggedEvent::Exists(4)));
        server.join().expect("server");
    }
}
