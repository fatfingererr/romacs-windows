//! Pure `date:` query range parser (`today`, `yesterday`, `7d..`, `2026-11-01..2026-12-01`)
//! using a caller-supplied `utc_offset` in seconds east of UTC.

use crate::model::MailError;

const SECS_PER_DAY: i64 = 86_400;

/// Convert a Gregorian calendar date `(year, month 1..=12, day 1..=31)` to days since 1970-01-01.
#[must_use]
pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let d = i64::from(day);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Convert days since 1970-01-01 to Gregorian `(year, month 1..=12, day 1..=31)`.
#[must_use]
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + i64::from(m <= 2);
    let month = u32::try_from(m).unwrap_or(1);
    let day = u32::try_from(d).unwrap_or(1);
    (year, month, day)
}

/// Parse an RFC-style `±HHMM` offset (such as `date +%z` output) into seconds east of UTC.
#[must_use]
pub fn parse_utc_offset_hhmm(raw: &str) -> Option<i64> {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() != 5 || !bytes[1..5].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let sign = match bytes[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let hh: i64 = trimmed[1..3].parse().ok()?;
    let mm: i64 = trimmed[3..5].parse().ok()?;
    if hh > 23 || mm > 59 {
        return None;
    }
    Some(sign * (hh * 3600 + mm * 60))
}

/// Inclusive Unix-second bounds `(min_inclusive, max_inclusive)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateBounds {
    /// Lower bound in Unix seconds (inclusive), if any.
    pub start: Option<i64>,
    /// Upper bound in Unix seconds (inclusive), if any.
    pub end: Option<i64>,
}

/// Parse a notmuch-style `date:` specification relative to `now_unix` and `utc_offset` (seconds east of UTC).
///
/// # Errors
/// Returns `MailError::Query` if the date expression is malformed.
pub fn parse_date_range(spec: &str, now_unix: i64, utc_offset: i64) -> Result<DateBounds, MailError> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(MailError::Query("empty date: specification".into()));
    }
    if let Some((left, right)) = trimmed.split_once("..") {
        let start = if left.trim().is_empty() {
            None
        } else {
            Some(parse_endpoint(left.trim(), now_unix, utc_offset, false)?)
        };
        let end = if right.trim().is_empty() {
            None
        } else {
            Some(parse_endpoint(right.trim(), now_unix, utc_offset, true)?)
        };
        if start.is_none() && end.is_none() {
            return Err(MailError::Query(format!("empty date range: {spec}")));
        }
        return Ok(DateBounds { start, end });
    }
    let lower = parse_endpoint(trimmed, now_unix, utc_offset, false)?;
    let upper = if is_relative_duration(trimmed) {
        None
    } else {
        Some(parse_endpoint(trimmed, now_unix, utc_offset, true)?)
    };
    Ok(DateBounds {
        start: Some(lower),
        end: upper,
    })
}

fn parse_endpoint(
    tok: &str,
    now_unix: i64,
    utc_offset: i64,
    is_end: bool,
) -> Result<i64, MailError> {
    let lower = tok.to_ascii_lowercase();
    let local_day = (now_unix + utc_offset).div_euclid(SECS_PER_DAY);
    match lower.as_str() {
        "now" => return Ok(now_unix),
        "today" => return Ok(local_day_edge(local_day, utc_offset, is_end)),
        "yesterday" => return Ok(local_day_edge(local_day - 1, utc_offset, is_end)),
        _ => {}
    }
    if let Some(secs) = parse_relative_secs(&lower) {
        return Ok(now_unix - secs);
    }
    parse_calendar_date(&lower, utc_offset, is_end)
        .ok_or_else(|| MailError::Query(format!("invalid date term: {tok}")))
}

fn local_day_edge(local_day: i64, utc_offset: i64, is_end: bool) -> i64 {
    let day = if is_end { local_day + 1 } else { local_day };
    let midnight = day * SECS_PER_DAY - utc_offset;
    if is_end { midnight - 1 } else { midnight }
}

fn is_relative_duration(tok: &str) -> bool {
    parse_relative_secs(&tok.to_ascii_lowercase()).is_some()
}

fn parse_relative_secs(lower: &str) -> Option<i64> {
    let split = lower.find(|c: char| !c.is_ascii_digit())?;
    if split == 0 {
        return None;
    }
    let n: i64 = lower[..split].parse().ok()?;
    let unit = &lower[split..];
    let mult = match unit {
        "s" | "sec" | "secs" => 1,
        "min" | "mins" => 60,
        "h" | "hr" | "hrs" | "hour" | "hours" => 3600,
        "d" | "day" | "days" => SECS_PER_DAY,
        "w" | "wk" | "wks" | "week" | "weeks" => 7 * SECS_PER_DAY,
        "m" | "mo" | "month" | "months" => 30 * SECS_PER_DAY,
        "y" | "yr" | "yrs" | "year" | "years" => 365 * SECS_PER_DAY,
        _ => return None,
    };
    n.checked_mul(mult)
}

fn parse_calendar_date(s: &str, utc_offset: i64, is_end: bool) -> Option<i64> {
    let parts: Vec<&str> = s.split('-').collect();
    let (start_day, end_day) = match parts.as_slice() {
        [y] if y.len() == 4 => {
            let year: i64 = y.parse().ok()?;
            (days_from_civil(year, 1, 1), days_from_civil(year + 1, 1, 1))
        }
        [y, m] if y.len() == 4 => {
            let year: i64 = y.parse().ok()?;
            let month: u32 = m.parse().ok()?;
            if !(1..=12).contains(&month) {
                return None;
            }
            let (ny, nm) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
            (days_from_civil(year, month, 1), days_from_civil(ny, nm, 1))
        }
        [y, m, d] if y.len() == 4 => {
            let year: i64 = y.parse().ok()?;
            let month: u32 = m.parse().ok()?;
            let day: u32 = d.parse().ok()?;
            if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
                return None;
            }
            let day_num = days_from_civil(year, month, day);
            if civil_from_days(day_num) != (year, month, day) {
                return None;
            }
            (day_num, day_num + 1)
        }
        _ => return None,
    };
    let utc = (if is_end { end_day } else { start_day }) * SECS_PER_DAY - utc_offset;
    Some(if is_end { utc - 1 } else { utc })
}
