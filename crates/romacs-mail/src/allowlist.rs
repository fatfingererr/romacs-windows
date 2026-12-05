//! Pure recipient allowlist check for `ROMACS_MAIL_ALLOW_RCPT`.

use crate::model::MailError;

/// Extract a normalized lowercase email address from `"Name <addr>"` or `"addr"`.
#[must_use]
pub fn normalize_address(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let candidate = if let (Some(lt), Some(gt)) = (trimmed.rfind('<'), trimmed.rfind('>')) {
        if lt < gt { &trimmed[lt + 1..gt] } else { trimmed }
    } else {
        trimmed
    };
    let clean = candidate.trim().trim_matches('"').trim();
    if clean.contains('@') && !clean.contains(char::is_whitespace) {
        Some(clean.to_ascii_lowercase())
    } else {
        None
    }
}

/// Parse a comma-separated recipient allowlist string into normalized lowercase addresses.
#[must_use]
pub fn parse_allowlist(spec: &str) -> Vec<String> {
    spec.split(',')
        .filter_map(normalize_address)
        .collect()
}

/// Check that every recipient in `recipients` (To, Cc, Bcc) is permitted by `allowlist_env`.
///
/// When `allowlist_env` is `None`, sending is unrestricted.
/// When `allowlist_env` is `Some(spec)`, every recipient must parse to an address in `spec`,
/// and `spec` must contain at least one address; otherwise returns `MailError::Refused`.
///
/// # Errors
/// Returns `MailError::Refused` if any recipient falls outside the allowlist or cannot be parsed.
pub fn allow_recipients(allowlist_env: Option<&str>, recipients: &[&str]) -> Result<(), MailError> {
    let Some(spec) = allowlist_env else {
        return Ok(());
    };
    let allowed = parse_allowlist(spec);
    if allowed.is_empty() {
        return Err(MailError::Refused(
            "ROMACS_MAIL_ALLOW_RCPT is set but empty; all recipients refused".into(),
        ));
    }
    for &raw in recipients {
        let addr = normalize_address(raw).ok_or_else(|| {
            MailError::Refused(format!("invalid recipient address under allowlist: {raw:?}"))
        })?;
        if !allowed.iter().any(|entry| entry == &addr) {
            return Err(MailError::Refused(format!(
                "recipient {addr} is outside ROMACS_MAIL_ALLOW_RCPT"
            )));
        }
    }
    Ok(())
}
