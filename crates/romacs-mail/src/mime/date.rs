//! Pure RFC 5322 / RFC 2822 date parser returning Unix seconds.

/// Convert a Gregorian calendar date `(year, month 1..=12, day 1..=31)` to days since 1970-01-01.
/// Uses Howard Hinnant's civil-to-days algorithm.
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

/// Parse an RFC 5322/2822 `Date` header value into Unix seconds, or `None` if unrecognizable.
#[must_use]
pub fn parse_rfc2822_date(input: &str) -> Option<i64> {
    let cleaned = strip_comments(input);
    let tokens: Vec<&str> = cleaned
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .collect();
    if tokens.len() < 4 {
        return None;
    }
    let start = usize::from(is_weekday(tokens[0]));
    let rest = tokens.get(start..)?;
    if rest.len() >= 4 {
        if let Some(ts) = parse_standard_order(rest) {
            return Some(ts);
        }
        if let Some(ts) = parse_asctime_order(rest) {
            return Some(ts);
        }
    }
    None
}

fn parse_standard_order(tokens: &[&str]) -> Option<i64> {
    let day: u32 = tokens.first()?.parse().ok()?;
    let month = parse_month(tokens.get(1)?)?;
    let year = normalize_year(tokens.get(2)?.parse::<i64>().ok()?)?;
    let (h, m, s) = parse_hms(tokens.get(3)?)?;
    let tz_offset = tokens.get(4).map_or(0, |tok| parse_tz_offset(tok));
    compose_unix(year, month, day, h, m, s, tz_offset)
}

fn parse_asctime_order(tokens: &[&str]) -> Option<i64> {
    let month = parse_month(tokens.first()?)?;
    let day: u32 = tokens.get(1)?.parse().ok()?;
    let (h, m, s) = parse_hms(tokens.get(2)?)?;
    let year = normalize_year(tokens.get(3)?.parse::<i64>().ok()?)?;
    let tz_offset = tokens.get(4).map_or(0, |tok| parse_tz_offset(tok));
    compose_unix(year, month, day, h, m, s, tz_offset)
}

fn compose_unix(
    year: i64,
    month: u32,
    day: u32,
    hour: u32,
    min: u32,
    sec: u32,
    tz_offset: i64,
) -> Option<i64> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || min > 59 || sec > 60 {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let secs = days * 86_400 + i64::from(hour) * 3600 + i64::from(min) * 60 + i64::from(sec);
    Some(secs - tz_offset)
}

fn normalize_year(raw: i64) -> Option<i64> {
    match raw {
        0..=49 => Some(2000 + raw),
        50..=99 => Some(1900 + raw),
        1900..=9999 => Some(raw),
        _ => None,
    }
}

fn parse_hms(token: &str) -> Option<(u32, u32, u32)> {
    let mut parts = token.split(':');
    let h: u32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let s: u32 = parts.next().map_or(Some(0), |sec| sec.parse().ok())?;
    Some((h, m, s))
}

fn parse_month(token: &str) -> Option<u32> {
    let prefix = token.get(..3)?;
    match prefix.to_ascii_lowercase().as_str() {
        "jan" => Some(1),
        "feb" => Some(2),
        "mar" => Some(3),
        "apr" => Some(4),
        "may" => Some(5),
        "jun" => Some(6),
        "jul" => Some(7),
        "aug" => Some(8),
        "sep" => Some(9),
        "oct" => Some(10),
        "nov" => Some(11),
        "dec" => Some(12),
        _ => None,
    }
}

fn is_weekday(token: &str) -> bool {
    let Some(prefix) = token.get(..3) else {
        return false;
    };
    matches!(
        prefix.to_ascii_lowercase().as_str(),
        "mon" | "tue" | "wed" | "thu" | "fri" | "sat" | "sun"
    )
}

fn parse_tz_offset(token: &str) -> i64 {
    let bytes = token.as_bytes();
    if bytes.len() == 5
        && (bytes[0] == b'+' || bytes[0] == b'-')
        && bytes[1..5].iter().all(u8::is_ascii_digit)
        && let (Ok(hh), Ok(mm)) = (token[1..3].parse::<i64>(), token[3..5].parse::<i64>()) {
            let sign = if bytes[0] == b'-' { -1 } else { 1 };
            return sign * (hh * 3600 + mm * 60);
        }
    match token.to_ascii_uppercase().as_str() {
        "EST" | "CDT" => -5 * 3600,
        "EDT" => -4 * 3600,
        "CST" | "MDT" => -6 * 3600,
        "MST" | "PDT" => -7 * 3600,
        "PST" => -8 * 3600,
        "CET" | "BST" | "WEST" => 3600,
        "CEST" | "EET" => 2 * 3600,
        "EEST" | "MSK" => 3 * 3600,
        "JST" => 9 * 3600,
        _ => 0,
    }
}

fn strip_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut depth = 0u32;
    for ch in input.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}
