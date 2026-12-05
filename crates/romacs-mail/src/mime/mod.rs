//! Pure RFC 5322 + MIME message parser for indexing, `show`, and `part`.

pub mod date;
pub mod decode;
pub mod headers;
pub mod html;

use crate::mime::date::parse_rfc2822_date;
use crate::mime::decode::{decode_charset, decode_transfer};
use crate::mime::headers::{
    Header, MimeHeaderValue, extract_display_name, extract_message_ids, get_decoded_header,
    get_header, parse_mime_header, split_headers_body,
};
use crate::mime::html::html_to_text;
use crate::model::{AttachmentMeta, MAX_FTS_BODY_BYTES};

const MAX_MIME_DEPTH: usize = 16;

/// Minimal parsed fields needed during Maildir indexing.
#[derive(Debug, Clone)]
pub struct ParsedForIndex {
    /// Normalized `Message-ID` (empty if absent; caller synthesizes fallback).
    pub message_id: String,
    /// `In-Reply-To` message IDs.
    pub in_reply_to: Vec<String>,
    /// `References` message IDs.
    pub references: Vec<String>,
    /// Unix timestamp in seconds, if `Date` parsed.
    pub date: Option<i64>,
    /// Decoded `From` header.
    pub from_addr: String,
    /// Short sender display name for `threads.authors`.
    pub from_name: String,
    /// Decoded `To` header.
    pub to_addr: String,
    /// Decoded `Cc` header.
    pub cc_addr: String,
    /// Decoded `Subject` header.
    pub subject: String,
    /// Extracted plain text body (capped at `MAX_FTS_BODY_BYTES`) for FTS5.
    pub body_text: String,
    /// True if any attachment part is present.
    pub has_attach: bool,
    /// True if encrypted (`multipart/encrypted` or PGP message).
    pub encrypted: bool,
    /// True if signed (`multipart/signed` or PGP clearsigned).
    pub signed: bool,
}

/// Full parsed content for `show` and `part`.
#[derive(Debug, Clone)]
pub struct ParsedForShow {
    /// Decoded body text (`text/plain` preferred, else HTML converted to text).
    pub body: String,
    /// True if encrypted.
    pub encrypted: bool,
    /// True if signed.
    pub signed: bool,
    /// Attachment metadata list (1-based `part` matches `extract_part`).
    pub attachments: Vec<AttachmentMeta>,
}

/// Extracted attachment content for `part`.
#[derive(Debug, Clone)]
pub struct ExtractedPart {
    /// Attachment filename.
    pub name: String,
    /// Decoded raw bytes.
    pub data: Vec<u8>,
}

/// Parse an RFC 5322 message for indexing (skips decoding binary attachments).
#[must_use]
pub fn parse_for_index(raw: &[u8]) -> ParsedForIndex {
    let (hdrs, body) = split_headers_body(raw);
    let message_id = get_header(&hdrs, "message-id")
        .and_then(|v| extract_message_ids(v).into_iter().next())
        .unwrap_or_default();
    let in_reply_to = get_header(&hdrs, "in-reply-to")
        .map_or_else(Vec::new, extract_message_ids);
    let references = get_header(&hdrs, "references")
        .map_or_else(Vec::new, extract_message_ids);
    let date = get_header(&hdrs, "date").and_then(parse_rfc2822_date);
    let from_addr = get_decoded_header(&hdrs, "from");
    let from_name = extract_display_name(&from_addr);
    let to_addr = get_decoded_header(&hdrs, "to");
    let cc_addr = get_decoded_header(&hdrs, "cc");
    let subject = get_decoded_header(&hdrs, "subject");

    let mut state = WalkState::new(WalkMode::Index);
    walk_entity(&hdrs, body, 0, &mut state);
    let has_attach = state.has_attach;
    let encrypted = state.encrypted;
    let signed = state.signed;
    let body_text = truncate_utf8(state.into_body(), MAX_FTS_BODY_BYTES);

    ParsedForIndex {
        message_id,
        in_reply_to,
        references,
        date,
        from_addr,
        from_name,
        to_addr,
        cc_addr,
        subject,
        body_text,
        has_attach,
        encrypted,
        signed,
    }
}

/// Parse an RFC 5322 message for `show`.
#[must_use]
pub fn parse_for_show(raw: &[u8]) -> ParsedForShow {
    let (hdrs, body) = split_headers_body(raw);
    let mut state = WalkState::new(WalkMode::Show);
    walk_entity(&hdrs, body, 0, &mut state);
    let encrypted = state.encrypted;
    let signed = state.signed;
    let attachments = std::mem::take(&mut state.attachments);
    let body = state.into_body();
    ParsedForShow {
        body,
        encrypted,
        signed,
        attachments,
    }
}

/// Extract the decoded bytes of a 1-based attachment `part_no`.
#[must_use]
pub fn extract_part(raw: &[u8], part_no: usize) -> Option<ExtractedPart> {
    if part_no == 0 {
        return None;
    }
    let (hdrs, body) = split_headers_body(raw);
    let mut state = WalkState::new(WalkMode::ExtractPart(part_no));
    walk_entity(&hdrs, body, 0, &mut state);
    state.extracted
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WalkMode {
    Index,
    Show,
    ExtractPart(usize),
}

struct WalkState {
    mode: WalkMode,
    part_counter: usize,
    plain_parts: Vec<String>,
    html_parts: Vec<String>,
    has_attach: bool,
    encrypted: bool,
    signed: bool,
    attachments: Vec<AttachmentMeta>,
    extracted: Option<ExtractedPart>,
}

impl WalkState {
    fn new(mode: WalkMode) -> Self {
        Self {
            mode,
            part_counter: 0,
            plain_parts: Vec::new(),
            html_parts: Vec::new(),
            has_attach: false,
            encrypted: false,
            signed: false,
            attachments: Vec::new(),
            extracted: None,
        }
    }

    fn into_body(self) -> String {
        let joined_plain = self.plain_parts.join("\n");
        if !joined_plain.trim().is_empty() {
            return joined_plain;
        }
        let joined_html = self.html_parts.join("\n");
        if !joined_html.trim().is_empty() {
            return html_to_text(&joined_html);
        }
        String::new()
    }
}

fn walk_entity(hdrs: &[Header], body: &[u8], depth: usize, state: &mut WalkState) {
    if depth > MAX_MIME_DEPTH || state.extracted.is_some() {
        return;
    }
    let ct = get_header(hdrs, "content-type")
        .map_or_else(default_text_plain, parse_mime_header);
    let cd = get_header(hdrs, "content-disposition").map(parse_mime_header);

    if ct.main == "multipart/encrypted" || ct.main == "application/pgp-encrypted" {
        state.encrypted = true;
    }
    if ct.main == "multipart/signed" || ct.main == "application/pgp-signature" {
        state.signed = true;
    }
    if ct.main.starts_with("multipart/")
        && let Some(boundary) = ct.param("boundary") {
            for part_bytes in split_multipart(body, &boundary) {
                let (part_hdrs, part_body) = split_headers_body(part_bytes);
                walk_entity(&part_hdrs, part_body, depth + 1, state);
            }
            return;
        }
    handle_leaf_part(hdrs, body, &ct, cd.as_ref(), state);
}

fn handle_leaf_part(
    hdrs: &[Header],
    body: &[u8],
    ct: &MimeHeaderValue,
    cd: Option<&MimeHeaderValue>,
    state: &mut WalkState,
) {
    state.part_counter += 1;
    let part_no = state.part_counter;
    let cte = get_header(hdrs, "content-transfer-encoding").unwrap_or("7bit");
    let filename = cd
        .and_then(|d| d.param("filename"))
        .or_else(|| ct.param("name"));
    let is_attachment = is_attachment_part(&ct.main, cd, filename.as_deref());

    if is_attachment {
        state.has_attach = true;
        handle_attachment(part_no, body, cte, &ct.main, filename, state);
        return;
    }
    if state.mode == WalkMode::ExtractPart(part_no) {
        let data = decode_transfer(body, cte);
        let name = filename.unwrap_or_else(|| format!("part-{part_no}"));
        state.extracted = Some(ExtractedPart { name, data });
        return;
    }
    if matches!(state.mode, WalkMode::ExtractPart(_)) {
        return;
    }
    if ct.main == "text/plain" || ct.main == "text/html" {
        collect_text_part(body, cte, ct, state);
    }
}

fn handle_attachment(
    part_no: usize,
    body: &[u8],
    cte: &str,
    mime_type: &str,
    filename: Option<String>,
    state: &mut WalkState,
) {
    let name = filename.unwrap_or_else(|| format!("attachment-{part_no}"));
    match state.mode {
        WalkMode::Show => {
            let decoded = decode_transfer(body, cte);
            state.attachments.push(AttachmentMeta {
                part: part_no,
                name,
                mime_type: mime_type.to_owned(),
                size: decoded.len(),
            });
        }
        WalkMode::ExtractPart(target) if target == part_no => {
            let data = decode_transfer(body, cte);
            state.extracted = Some(ExtractedPart { name, data });
        }
        WalkMode::Index | WalkMode::ExtractPart(_) => {}
    }
}

fn collect_text_part(
    body: &[u8],
    cte: &str,
    ct: &MimeHeaderValue,
    state: &mut WalkState,
) {
    // Cap decoding during index so huge multi-megabyte text logs stay fast.
    let slice = if state.mode == WalkMode::Index && body.len() > MAX_FTS_BODY_BYTES * 2 {
        &body[..MAX_FTS_BODY_BYTES * 2]
    } else {
        body
    };
    let decoded = decode_transfer(slice, cte);
    let charset = ct.param("charset");
    let text = decode_charset(&decoded, charset.as_deref());
    if text.contains("-----BEGIN PGP MESSAGE-----") {
        state.encrypted = true;
    }
    if text.contains("-----BEGIN PGP SIGNED MESSAGE-----") {
        state.signed = true;
    }
    if ct.main == "text/plain" {
        state.plain_parts.push(text);
    } else {
        state.html_parts.push(text);
    }
}

fn is_attachment_part(
    mime_type: &str,
    cd: Option<&MimeHeaderValue>,
    filename: Option<&str>,
) -> bool {
    if matches!(
        mime_type,
        "application/pgp-signature" | "application/pgp-encrypted" | "application/pkcs7-signature"
    ) {
        return false;
    }
    if cd.is_some_and(|d| d.main == "attachment") {
        return true;
    }
    if filename.is_some() && !matches!(mime_type, "text/plain" | "text/html") {
        return true;
    }
    !mime_type.starts_with("text/") && !mime_type.starts_with("multipart/")
}

fn split_multipart<'a>(body: &'a [u8], boundary: &str) -> Vec<&'a [u8]> {
    if boundary.is_empty() {
        return Vec::new();
    }
    let delim = format!("--{boundary}");
    let delim_bytes = delim.as_bytes();
    let mut parts = Vec::new();
    let mut pos = 0;
    let mut part_start: Option<usize> = None;

    while pos < body.len() {
        let line_end = memchr::memchr(b'\n', &body[pos..]).map_or(body.len(), |p| pos + p);
        let raw_line = &body[pos..line_end];
        let line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        let next_pos = if line_end < body.len() { line_end + 1 } else { body.len() };

        if let Some(after) = line.strip_prefix(delim_bytes) {
            if let Some(start) = part_start {
                let slice = trim_trailing_crlf(&body[start..pos]);
                parts.push(slice);
            }
            if after.starts_with(b"--") {
                break;
            }
            part_start = Some(next_pos);
        }
        pos = next_pos;
    }
    parts
}

fn trim_trailing_crlf(bytes: &[u8]) -> &[u8] {
    if let Some(s) = bytes.strip_suffix(b"\r\n") {
        s
    } else if let Some(s) = bytes.strip_suffix(b"\n") {
        s
    } else {
        bytes
    }
}

fn default_text_plain() -> MimeHeaderValue {
    MimeHeaderValue {
        main: "text/plain".into(),
        params: Vec::new(),
    }
}

fn truncate_utf8(mut s: String, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s;
    }
    let mut idx = max_bytes;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    s.truncate(idx);
    s
}
