//! Pure `date:` query range parser (`today`, `yesterday`, `7d..`, `2026-11-01..2026-12-01`),
//! interpreting `today`, `yesterday`, and calendar dates in local time (`TZif` v2/v3).

use crate::model::MailError;
use std::path::PathBuf;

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

/// Inclusive Unix-second bounds `(min_inclusive, max_inclusive)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateBounds {
    /// Lower bound in Unix seconds (inclusive), if any.
    pub start: Option<i64>,
    /// Upper bound in Unix seconds (inclusive), if any.
    pub end: Option<i64>,
}

/// Parse a notmuch-style `date:` specification relative to `now_unix` in the host's local timezone.
///
/// # Errors
/// Returns `MailError::Query` if the date expression is malformed.
pub fn parse_date_range(spec: &str, now_unix: i64) -> Result<DateBounds, MailError> {
    parse_date_range_with_offset(spec, now_unix, local_utc_offset)
}

/// Parse a `date:` specification using a caller-supplied `offset_at(unix_secs) -> east_secs` function.
///
/// # Errors
/// Returns `MailError::Query` if the date expression is malformed.
pub fn parse_date_range_with_offset<F>(
    spec: &str,
    now_unix: i64,
    offset_at: F,
) -> Result<DateBounds, MailError>
where
    F: Fn(i64) -> i64,
{
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(MailError::Query("empty date: specification".into()));
    }
    if let Some((left, right)) = trimmed.split_once("..") {
        let start = if left.trim().is_empty() {
            None
        } else {
            Some(parse_endpoint(left.trim(), now_unix, false, &offset_at)?)
        };
        let end = if right.trim().is_empty() {
            None
        } else {
            Some(parse_endpoint(right.trim(), now_unix, true, &offset_at)?)
        };
        if start.is_none() && end.is_none() {
            return Err(MailError::Query(format!("empty date range: {spec}")));
        }
        return Ok(DateBounds { start, end });
    }
    let lower = parse_endpoint(trimmed, now_unix, false, &offset_at)?;
    let upper = if is_relative_duration(trimmed) {
        None
    } else {
        Some(parse_endpoint(trimmed, now_unix, true, &offset_at)?)
    };
    Ok(DateBounds {
        start: Some(lower),
        end: upper,
    })
}

fn parse_endpoint<F: Fn(i64) -> i64>(
    tok: &str,
    now_unix: i64,
    is_end: bool,
    offset_at: &F,
) -> Result<i64, MailError> {
    let lower = tok.to_ascii_lowercase();
    let local_day = (now_unix + offset_at(now_unix)).div_euclid(SECS_PER_DAY);
    match lower.as_str() {
        "now" => return Ok(now_unix),
        "today" => {
            return Ok(local_day_edge(local_day, is_end, offset_at));
        }
        "yesterday" => {
            return Ok(local_day_edge(local_day - 1, is_end, offset_at));
        }
        _ => {}
    }
    if let Some(secs) = parse_relative_secs(&lower) {
        return Ok(now_unix - secs);
    }
    parse_calendar_date(&lower, is_end, offset_at)
        .ok_or_else(|| MailError::Query(format!("invalid date term: {tok}")))
}

fn local_day_edge<F: Fn(i64) -> i64>(local_day: i64, is_end: bool, offset_at: &F) -> i64 {
    let target_day = if is_end { local_day + 1 } else { local_day };
    let midnight_utc = local_midnight_to_utc(target_day, offset_at);
    if is_end { midnight_utc - 1 } else { midnight_utc }
}

fn local_midnight_to_utc<F: Fn(i64) -> i64>(local_day: i64, offset_at: &F) -> i64 {
    let naive = local_day * SECS_PER_DAY;
    // Two-pass fixed-point resolves DST boundary shifts cleanly.
    let approx = naive - offset_at(naive);
    naive - offset_at(approx)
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

fn parse_calendar_date<F: Fn(i64) -> i64>(
    s: &str,
    is_end: bool,
    offset_at: &F,
) -> Option<i64> {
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
    let utc = local_midnight_to_utc(if is_end { end_day } else { start_day }, offset_at);
    Some(if is_end { utc - 1 } else { utc })
}

/// Read the host's local UTC offset in seconds (east of UTC) at `unix_secs` from `TZif` data.
#[must_use]
pub fn local_utc_offset(unix_secs: i64) -> i64 {
    if let Ok(tz) = std::env::var("TZ") {
        let trimmed = tz.trim();
        if trimmed.eq_ignore_ascii_case("utc") || trimmed.eq_ignore_ascii_case("gmt") {
            return 0;
        }
        let path = tz_env_path(trimmed);
        if let Ok(bytes) = std::fs::read(&path)
            && let Some(off) = tzif_offset_at(&bytes, unix_secs)
        {
            return off;
        }
    }
    std::fs::read("/etc/localtime")
        .ok()
        .and_then(|bytes| tzif_offset_at(&bytes, unix_secs))
        .unwrap_or(0)
}

fn tz_env_path(tz: &str) -> PathBuf {
    let stripped = tz.strip_prefix(':').unwrap_or(tz);
    if stripped.starts_with('/') {
        PathBuf::from(stripped)
    } else {
        PathBuf::from("/usr/share/zoneinfo").join(stripped)
    }
}

/// Parse an RFC 8536 `TZif` v2/v3 file and return the UTC offset in seconds at `unix_secs`.
#[must_use]
pub fn tzif_offset_at(data: &[u8], unix_secs: i64) -> Option<i64> {
    if data.len() < 44 || &data[..4] != b"TZif" {
        return None;
    }
    let version = data[4];
    let v1 = parse_tzif_header(data, 0)?;
    if version != b'2' && version != b'3' {
        return lookup_tzif_v1(data, 44, v1, unix_secs);
    }
    let v1_body = v1.timecnt * 5 + v1.typecnt * 6 + v1.charcnt + v1.leapcnt * 8 + v1.isstdcnt + v1.isutcnt;
    let v2_off = 44usize.checked_add(v1_body)?;
    let v2 = parse_tzif_header(data, v2_off)?;
    lookup_tzif_v2(data, v2_off + 44, v2, unix_secs)
}

#[derive(Clone, Copy)]
struct TzifHeader {
    isutcnt: usize,
    isstdcnt: usize,
    leapcnt: usize,
    timecnt: usize,
    typecnt: usize,
    charcnt: usize,
}

fn parse_tzif_header(data: &[u8], off: usize) -> Option<TzifHeader> {
    let slice = data.get(off..off + 44)?;
    if &slice[..4] != b"TZif" {
        return None;
    }
    let u32_at = |i: usize| -> Option<usize> {
        let b: [u8; 4] = slice.get(i..i + 4)?.try_into().ok()?;
        usize::try_from(u32::from_be_bytes(b)).ok()
    };
    Some(TzifHeader {
        isutcnt: u32_at(20)?,
        isstdcnt: u32_at(24)?,
        leapcnt: u32_at(28)?,
        timecnt: u32_at(32)?,
        typecnt: u32_at(36)?,
        charcnt: u32_at(40)?,
    })
}

fn lookup_tzif_v1(data: &[u8], body: usize, h: TzifHeader, unix_secs: i64) -> Option<i64> {
    let times_end = body.checked_add(h.timecnt * 4)?;
    let types_end = times_end.checked_add(h.timecnt)?;
    let ttinfo_start = types_end;
    let mut chosen = 0usize;
    for i in 0..h.timecnt {
        let b: [u8; 4] = data.get(body + i * 4..body + i * 4 + 4)?.try_into().ok()?;
        let t = i64::from(i32::from_be_bytes(b));
        if t <= unix_secs {
            chosen = usize::from(*data.get(times_end + i)?);
        } else {
            break;
        }
    }
    read_ttinfo_utoff(data, ttinfo_start, h.typecnt, chosen)
}

fn lookup_tzif_v2(data: &[u8], body: usize, h: TzifHeader, unix_secs: i64) -> Option<i64> {
    let times_end = body.checked_add(h.timecnt * 8)?;
    let types_end = times_end.checked_add(h.timecnt)?;
    let ttinfo_start = types_end;
    let mut chosen = 0usize;
    for i in 0..h.timecnt {
        let b: [u8; 8] = data.get(body + i * 8..body + i * 8 + 8)?.try_into().ok()?;
        let t = i64::from_be_bytes(b);
        if t <= unix_secs {
            chosen = usize::from(*data.get(times_end + i)?);
        } else {
            break;
        }
    }
    read_ttinfo_utoff(data, ttinfo_start, h.typecnt, chosen)
}

fn read_ttinfo_utoff(data: &[u8], start: usize, typecnt: usize, idx: usize) -> Option<i64> {
    if idx >= typecnt {
        return None;
    }
    let pos = start.checked_add(idx * 6)?;
    let b: [u8; 4] = data.get(pos..pos + 4)?.try_into().ok()?;
    Some(i64::from(i32::from_be_bytes(b)))
}
