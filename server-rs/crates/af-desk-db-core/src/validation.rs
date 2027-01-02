use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

use crate::error::DbError;

pub const MAX_PAGE_LIMIT: usize = 200;
pub const MAX_CONCURRENT_JOBS_CAP: usize = 16;

pub fn clamp_page_limit(limit: usize) -> usize {
    limit.clamp(1, MAX_PAGE_LIMIT)
}

#[cfg(test)]
pub fn bound_max_concurrent_jobs(requested: usize, max_cap: Option<usize>) -> usize {
    let effective_cap = max_cap
        .unwrap_or(MAX_CONCURRENT_JOBS_CAP)
        .clamp(1, MAX_CONCURRENT_JOBS_CAP);
    requested.clamp(1, effective_cap)
}

pub fn truncate_utf8_chars(s: &str, max_chars: usize) -> &str {
    if max_chars == 0 {
        return "";
    }
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

pub fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if max_bytes == 0 || s.is_empty() {
        return "";
    }
    if s.len() <= max_bytes {
        return s;
    }
    let mut cut = 0usize;
    for (idx, ch) in s.char_indices() {
        let end = idx + ch.len_utf8();
        if end <= max_bytes {
            cut = end;
        } else {
            break;
        }
    }
    &s[..cut]
}

pub fn truncate_preview_ellipsis(s: &str, max_chars: usize) -> String {
    let prefix = truncate_utf8_chars(s, max_chars);
    if prefix.len() == s.len() {
        s.to_string()
    } else {
        format!("{prefix}...")
    }
}

fn is_combining_diacritic(c: char) -> bool {
    matches!(
        c,
        '\u{0300}'..='\u{036F}'
            | '\u{1AB0}'..='\u{1AFF}'
            | '\u{1DC0}'..='\u{1DFF}'
            | '\u{20D0}'..='\u{20FF}'
            | '\u{FE20}'..='\u{FE2F}'
    )
}

fn fold_lowercase_char_for_search(c: char) -> Option<&'static str> {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' | 'ǎ' | 'ǻ' | 'ȁ' | 'ȃ' | 'ȧ' | 'ạ'
        | 'ả' | 'ấ' | 'ầ' | 'ẩ' | 'ẫ' | 'ậ' | 'ắ' | 'ằ' | 'ẳ' | 'ẵ' | 'ặ' => {
            Some("a")
        }
        'æ' | 'ǽ' => Some("ae"),
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' | 'ḉ' => Some("c"),
        'ð' | 'ď' | 'đ' | 'ḋ' | 'ḍ' | 'ḏ' | 'ḑ' | 'ḓ' => Some("d"),
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' | 'ȅ' | 'ȇ' | 'ȩ' | 'ḕ' | 'ḗ' | 'ḙ'
        | 'ḛ' | 'ḝ' | 'ẹ' | 'ẻ' | 'ẽ' | 'ế' | 'ề' | 'ể' | 'ễ' | 'ệ' => {
            Some("e")
        }
        'ĝ' | 'ğ' | 'ġ' | 'ģ' | 'ǧ' | 'ǵ' | 'ḡ' => Some("g"),
        'ĥ' | 'ħ' | 'ȟ' | 'ḣ' | 'ḥ' | 'ḧ' | 'ḩ' | 'ḫ' | 'ẖ' => Some("h"),
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' | 'ǐ' | 'ȉ' | 'ȋ' | 'ḭ' | 'ḯ' | 'ỉ'
        | 'ị' => Some("i"),
        'ĳ' => Some("ij"),
        'ĵ' | 'ǰ' => Some("j"),
        'ķ' | 'ĸ' | 'ǩ' | 'ḱ' | 'ḳ' | 'ḵ' => Some("k"),
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' | 'ḷ' | 'ḹ' | 'ḻ' | 'ḽ' => Some("l"),
        'ḿ' | 'ṁ' | 'ṃ' => Some("m"),
        'ñ' | 'ń' | 'ņ' | 'ň' | 'ŉ' | 'ŋ' | 'ǹ' | 'ṅ' | 'ṇ' | 'ṉ' | 'ṋ' => Some("n"),
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' | 'ơ' | 'ǒ' | 'ǫ' | 'ǭ' | 'ǿ' | 'ȍ'
        | 'ȏ' | 'ȫ' | 'ȭ' | 'ȯ' | 'ȱ' | 'ṍ' | 'ṏ' | 'ṑ' | 'ṓ' | 'ọ' | 'ỏ' | 'ố' | 'ồ' | 'ổ'
        | 'ỗ' | 'ộ' | 'ớ' | 'ờ' | 'ở' | 'ỡ' | 'ợ' => Some("o"),
        'œ' => Some("oe"),
        'ṕ' | 'ṗ' => Some("p"),
        'ŕ' | 'ŗ' | 'ř' | 'ȑ' | 'ȓ' | 'ṙ' | 'ṛ' | 'ṝ' | 'ṟ' => Some("r"),
        'ś' | 'ŝ' | 'ş' | 'š' | 'ſ' | 'ș' | 'ṡ' | 'ṣ' | 'ṥ' | 'ṧ' | 'ṩ' => {
            Some("s")
        }
        'ß' => Some("ss"),
        'þ' => Some("th"),
        'ţ' | 'ť' | 'ŧ' | 'ț' | 'ṫ' | 'ṭ' | 'ṯ' | 'ṱ' | 'ẗ' => Some("t"),
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' | 'ư' | 'ǔ' | 'ǖ' | 'ǘ' | 'ǚ'
        | 'ǜ' | 'ȕ' | 'ȗ' | 'ṳ' | 'ṵ' | 'ṷ' | 'ṹ' | 'ṻ' | 'ụ' | 'ủ' | 'ứ' | 'ừ' | 'ử' | 'ữ'
        | 'ự' => Some("u"),
        'ṽ' | 'ṿ' => Some("v"),
        'ŵ' | 'ẁ' | 'ẃ' | 'ẅ' | 'ẇ' | 'ẉ' | 'ẘ' => Some("w"),
        'ẋ' | 'ẍ' => Some("x"),
        'ý' | 'ÿ' | 'ŷ' | 'ȳ' | 'ẏ' | 'ẙ' | 'ỳ' | 'ỵ' | 'ỷ' | 'ỹ' => Some("y"),
        'ź' | 'ż' | 'ž' | 'ẑ' | 'ẓ' | 'ẕ' => Some("z"),
        'ά'
        | 'ἀ'
        | 'ἁ'
        | 'ἂ'
        | 'ἃ'
        | 'ἄ'
        | 'ἅ'
        | 'ἆ'
        | 'ἇ'
        | 'ὰ'
        | 'ᾀ'..='ᾇ'
        | 'ᾰ'
        | 'ᾱ'
        | 'ᾲ'
        | 'ᾳ'
        | 'ᾴ'
        | 'ᾶ'
        | 'ᾷ' => Some("α"),
        'έ' | 'ἐ' | 'ἑ' | 'ἒ' | 'ἓ' | 'ἔ' | 'ἕ' | 'ὲ' => Some("ε"),
        'ή'
        | 'ἠ'
        | 'ἡ'
        | 'ἢ'
        | 'ἣ'
        | 'ἤ'
        | 'ἥ'
        | 'ἦ'
        | 'ἧ'
        | 'ὴ'
        | 'ᾐ'..='ᾗ'
        | 'ῂ'
        | 'ῃ'
        | 'ῄ'
        | 'ῆ'
        | 'ῇ' => Some("η"),
        'ί' | 'ΐ' | 'ϊ' | 'ἰ' | 'ἱ' | 'ἲ' | 'ἳ' | 'ἴ' | 'ἵ' | 'ἶ' | 'ἷ' | 'ὶ' | 'ῐ' | 'ῑ' | 'ῒ'
        | 'ῖ' | 'ῗ' => Some("ι"),
        'ό' | 'ὀ' | 'ὁ' | 'ὂ' | 'ὃ' | 'ὄ' | 'ὅ' | 'ὸ' => Some("ο"),
        'ύ' | 'ΰ' | 'ϋ' | 'ὐ' | 'ὑ' | 'ὒ' | 'ὓ' | 'ὔ' | 'ὕ' | 'ὖ' | 'ὗ' | 'ὺ' | 'ῠ' | 'ῡ' | 'ῢ'
        | 'ῦ' | 'ῧ' => Some("υ"),
        'ώ'
        | 'ὠ'
        | 'ὡ'
        | 'ὢ'
        | 'ὣ'
        | 'ὤ'
        | 'ὥ'
        | 'ὦ'
        | 'ὧ'
        | 'ὼ'
        | 'ᾠ'..='ᾧ'
        | 'ῲ'
        | 'ῳ'
        | 'ῴ'
        | 'ῶ'
        | 'ῷ' => Some("ω"),
        'ё' => Some("е"),
        'й' => Some("и"),
        'ї' => Some("і"),
        _ => None,
    }
}

pub fn fold_text_for_search(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        for lower in ch.to_lowercase() {
            if is_combining_diacritic(lower) {
                continue;
            }
            if let Some(folded) = fold_lowercase_char_for_search(lower) {
                out.push_str(folded);
            } else {
                out.push(lower);
            }
        }
    }
    out
}

pub struct SearchQueryMatcher {
    terms: Vec<String>,
    literal_fallback: Option<String>,
}

impl SearchQueryMatcher {
    pub fn new(query: &str) -> Self {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Self {
                terms: Vec::new(),
                literal_fallback: None,
            };
        }
        let mut terms = Vec::new();
        for raw_term in trimmed.split_whitespace() {
            let folded = fold_text_for_search(raw_term);
            if !folded.is_empty() {
                terms.push(folded);
            }
        }
        let literal_fallback = if terms.is_empty() {
            Some(trimmed.to_lowercase())
        } else {
            None
        };
        Self {
            terms,
            literal_fallback,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty() && self.literal_fallback.is_none()
    }

    pub fn terms(&self) -> &[String] {
        &self.terms
    }

    pub fn has_literal_fallback(&self) -> bool {
        self.literal_fallback.is_some()
    }

    pub fn matches(&self, text: &str) -> bool {
        if text.is_empty() || self.is_empty() {
            return false;
        }
        if let Some(ref fallback) = self.literal_fallback {
            return text.to_lowercase().contains(fallback);
        }
        let folded_text = fold_text_for_search(text);
        self.terms.iter().all(|term| folded_text.contains(term))
    }
}

pub fn build_utf8_safe_snippet(text: &str, query: &str, max_chars: usize) -> String {
    if text.is_empty() || max_chars == 0 {
        return String::new();
    }
    let trimmed_q = query.trim();
    let match_orig_char = if trimmed_q.is_empty() {
        0
    } else {
        find_folded_char_index(text, trimmed_q).unwrap_or(0)
    };
    let char_start = match_orig_char.saturating_sub(max_chars / 3);
    let start_byte = text
        .char_indices()
        .nth(char_start)
        .map_or(text.len(), |(idx, _)| idx);
    let snippet = truncate_utf8_chars(&text[start_byte..], max_chars);
    if char_start > 0 {
        format!("...{snippet}")
    } else {
        snippet.to_string()
    }
}

fn find_folded_char_index(haystack: &str, query: &str) -> Option<usize> {
    let mut folded_haystack = String::with_capacity(haystack.len());
    let mut byte_to_char_idx = Vec::with_capacity(haystack.len());
    for (orig_char_idx, (_, ch)) in haystack.char_indices().enumerate() {
        for lower in ch.to_lowercase() {
            if is_combining_diacritic(lower) {
                continue;
            }
            if let Some(folded) = fold_lowercase_char_for_search(lower) {
                folded_haystack.push_str(folded);
                byte_to_char_idx.extend(std::iter::repeat_n(orig_char_idx, folded.len()));
            } else {
                let mut buf = [0u8; 4];
                let encoded = lower.encode_utf8(&mut buf);
                folded_haystack.push_str(encoded);
                byte_to_char_idx.extend(std::iter::repeat_n(orig_char_idx, encoded.len()));
            }
        }
    }
    let folded_full = fold_text_for_search(query);
    if !folded_full.is_empty()
        && let Some(pos) = folded_haystack.find(&folded_full)
        && let Some(&idx) = byte_to_char_idx.get(pos)
    {
        return Some(idx);
    }
    let mut earliest: Option<usize> = None;
    for raw_term in query.split_whitespace() {
        let folded_term = fold_text_for_search(raw_term);
        if folded_term.is_empty() {
            continue;
        }
        if let Some(pos) = folded_haystack.find(&folded_term)
            && let Some(&idx) = byte_to_char_idx.get(pos)
        {
            earliest = Some(match earliest {
                Some(cur) => cur.min(idx),
                None => idx,
            });
        }
    }
    if earliest.is_some() {
        return earliest;
    }
    find_case_insensitive_char_index(haystack, query)
}

fn find_case_insensitive_char_index(haystack: &str, needle: &str) -> Option<usize> {
    let lower_needle = needle.to_lowercase();
    if lower_needle.is_empty() {
        return Some(0);
    }
    let mut lower_haystack = String::with_capacity(haystack.len());
    let mut byte_to_char_idx = Vec::with_capacity(haystack.len());
    for (orig_char_idx, (_, ch)) in haystack.char_indices().enumerate() {
        for lch in ch.to_lowercase() {
            let mut buf = [0u8; 4];
            let encoded = lch.encode_utf8(&mut buf);
            lower_haystack.push_str(encoded);
            for _ in 0..encoded.len() {
                byte_to_char_idx.push(orig_char_idx);
            }
        }
    }
    let pos = lower_haystack.find(&lower_needle)?;
    byte_to_char_idx.get(pos).copied()
}

pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

pub fn days_in_month(year: i32, month: u32) -> Option<u32> {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Some(31),
        4 | 6 | 9 | 11 => Some(30),
        2 => Some(if is_leap_year(year) { 29 } else { 28 }),
        _ => None,
    }
}

fn invalid_datetime(message: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code: "invalid_datetime",
        message: message.into(),
    }
}

pub fn validate_calendar_date(raw: &str) -> Result<(i32, u32, u32), DbError> {
    let s = raw.trim();
    let parts: Vec<&str> = s.split('-').collect();
    if parts.len() != 3 || parts[0].len() != 4 || parts[1].len() != 2 || parts[2].len() != 2 {
        return Err(invalid_datetime(format!("Invalid calendar date: {raw}")));
    }
    if !parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit())) {
        return Err(invalid_datetime(format!("Invalid calendar date: {raw}")));
    }
    let year: i32 = parts[0]
        .parse()
        .map_err(|_| invalid_datetime(format!("Invalid year in date: {raw}")))?;
    let month: u32 = parts[1]
        .parse()
        .map_err(|_| invalid_datetime(format!("Invalid month in date: {raw}")))?;
    let day: u32 = parts[2]
        .parse()
        .map_err(|_| invalid_datetime(format!("Invalid day in date: {raw}")))?;
    let max_day = days_in_month(year, month)
        .ok_or_else(|| invalid_datetime(format!("Invalid month {month} in date: {raw}")))?;
    if day == 0 || day > max_day {
        return Err(invalid_datetime(format!(
            "Invalid day {day} for {year:04}-{month:02}: {raw}"
        )));
    }
    Ok((year, month, day))
}

pub fn validate_clock_time(raw: &str) -> Result<(u32, u32, u32), DbError> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(invalid_datetime("Time must not be empty"));
    }
    let core = strip_tz_suffix(s)?;
    let core_no_frac = match core.split_once('.') {
        Some((main, frac)) => {
            if frac.is_empty() || !frac.bytes().all(|b| b.is_ascii_digit()) {
                return Err(invalid_datetime(format!(
                    "Invalid fractional seconds: {raw}"
                )));
            }
            main
        }
        None => core,
    };
    let parts: Vec<&str> = core_no_frac.split(':').collect();
    if !matches!(parts.len(), 2 | 3)
        || parts[0].len() != 2
        || parts[1].len() != 2
        || (parts.len() == 3 && parts[2].len() != 2)
        || !parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(invalid_datetime(format!("Invalid clock time: {raw}")));
    }
    let hour: u32 = parts[0]
        .parse()
        .map_err(|_| invalid_datetime(format!("Invalid hour in time: {raw}")))?;
    let minute: u32 = parts[1]
        .parse()
        .map_err(|_| invalid_datetime(format!("Invalid minute in time: {raw}")))?;
    let second: u32 = if parts.len() == 3 {
        parts[2]
            .parse()
            .map_err(|_| invalid_datetime(format!("Invalid second in time: {raw}")))?
    } else {
        0
    };
    if hour > 23 {
        return Err(invalid_datetime(format!(
            "Hour {hour} out of range 00..=23: {raw}"
        )));
    }
    if minute > 59 {
        return Err(invalid_datetime(format!(
            "Minute {minute} out of range 00..=59: {raw}"
        )));
    }
    if second > 59 {
        return Err(invalid_datetime(format!(
            "Second {second} out of range 00..=59: {raw}"
        )));
    }
    Ok((hour, minute, second))
}

fn strip_tz_suffix(s: &str) -> Result<&str, DbError> {
    if let Some(stripped) = s.strip_suffix('Z').or_else(|| s.strip_suffix('z')) {
        return Ok(stripped);
    }
    if let Some(pos) = s.rfind(['+', '-']) {
        let offset = &s[pos + 1..];
        let Some((oh, om)) = offset.split_once(':') else {
            return Err(invalid_datetime(format!("Invalid timezone offset in: {s}")));
        };
        if oh.len() != 2
            || om.len() != 2
            || !oh.bytes().all(|b| b.is_ascii_digit())
            || !om.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(invalid_datetime(format!("Invalid timezone offset in: {s}")));
        }
        let h: u32 = oh
            .parse()
            .map_err(|_| invalid_datetime(format!("Invalid timezone hour in: {s}")))?;
        let m: u32 = om
            .parse()
            .map_err(|_| invalid_datetime(format!("Invalid timezone minute in: {s}")))?;
        if h > 23 || m > 59 {
            return Err(invalid_datetime(format!(
                "Timezone offset out of range in: {s}"
            )));
        }
        return Ok(&s[..pos]);
    }
    Ok(s)
}

pub fn validate_strict_datetime(raw: &str) -> Result<(), DbError> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(invalid_datetime("Datetime must not be empty"));
    }
    if let Some((date_part, time_part)) = s.split_once(['T', 't', ' ']) {
        validate_calendar_date(date_part)?;
        validate_clock_time(time_part)?;
        return Ok(());
    }
    if s.contains(':') {
        validate_clock_time(s)?;
        return Ok(());
    }
    validate_calendar_date(s)?;
    Ok(())
}

pub fn validate_schedule_payload_dates(payload: &Value) -> Result<(), DbError> {
    let Some(obj) = payload.as_object() else {
        return Ok(());
    };
    for key in [
        "runAt",
        "startAt",
        "endAt",
        "scheduledAt",
        "nextRunAt",
        "notBefore",
        "until",
        "date",
        "startDate",
        "endDate",
        "from",
        "to",
    ] {
        if let Some(val) = obj.get(key)
            && !val.is_null()
        {
            let Some(s) = val.as_str() else {
                return Err(invalid_datetime(format!(
                    "Field '{key}' must be a valid date/time string"
                )));
            };
            if !s.trim().is_empty() {
                validate_strict_datetime(s)?;
            }
        }
    }
    for key in [
        "time",
        "at",
        "runTime",
        "quietStart",
        "quietEnd",
        "start",
        "end",
    ] {
        if let Some(val) = obj.get(key)
            && !val.is_null()
        {
            let Some(s) = val.as_str() else {
                return Err(invalid_datetime(format!(
                    "Field '{key}' must be a valid time string"
                )));
            };
            if !s.trim().is_empty() {
                validate_clock_time(s)?;
            }
        }
    }
    if let Some(quiet) = obj.get("quietHours")
        && quiet.is_object()
    {
        validate_schedule_payload_dates(quiet)?;
    }
    if let Some(sched) = obj.get("schedule")
        && sched.is_object()
    {
        validate_schedule_payload_dates(sched)?;
    }

    let year_opt = match obj.get("year") {
        Some(v) if !v.is_null() => Some(
            v.as_i64()
                .and_then(|n| i32::try_from(n).ok())
                .filter(|&y| (1..=9999).contains(&y))
                .ok_or_else(|| invalid_datetime("Invalid schedule year"))?,
        ),
        _ => None,
    };
    let month_opt = match obj.get("month") {
        Some(v) if !v.is_null() => {
            let m = v
                .as_i64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|&m| (1..=12).contains(&m))
                .ok_or_else(|| invalid_datetime("Month must be in 1..=12"))?;
            Some(m)
        }
        _ => None,
    };
    if let Some(day_val) = obj.get("day").or_else(|| obj.get("dayOfMonth"))
        && !day_val.is_null()
    {
        let day = day_val
            .as_i64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|&d| d >= 1)
            .ok_or_else(|| invalid_datetime("Day must be a positive integer"))?;
        let max_day = match month_opt {
            Some(m) => days_in_month(year_opt.unwrap_or(2024), m).unwrap_or(31),
            None => 31,
        };
        if day > max_day {
            return Err(invalid_datetime(format!(
                "Day {day} exceeds maximum {max_day} for the specified month"
            )));
        }
    }
    if let Some(hour_val) = obj.get("hour")
        && !hour_val.is_null()
    {
        let h = hour_val
            .as_i64()
            .filter(|&h| (0..=23).contains(&h))
            .ok_or_else(|| invalid_datetime("Hour must be in 0..=23"))?;
        let _ = h;
    }
    if let Some(min_val) = obj.get("minute")
        && !min_val.is_null()
    {
        let m = min_val
            .as_i64()
            .filter(|&m| (0..=59).contains(&m))
            .ok_or_else(|| invalid_datetime("Minute must be in 0..=59"))?;
        let _ = m;
    }
    if let Some(sec_val) = obj.get("second")
        && !sec_val.is_null()
    {
        let s = sec_val
            .as_i64()
            .filter(|&s| (0..=59).contains(&s))
            .ok_or_else(|| invalid_datetime("Second must be in 0..=59"))?;
        let _ = s;
    }
    Ok(())
}

const PLAN_BODY_KEYS: &[&str] = &[
    "plan",
    "content",
    "markdown",
    "text",
    "rawInput",
    "raw_input",
];

fn empty_plan_error() -> DbError {
    DbError::InvalidInput {
        code: "empty_plan_approval",
        message: "Plan body is empty and cannot be approved".to_string(),
    }
}

fn normalize_plan_text(raw: &str) -> String {
    raw.chars()
        .filter_map(|c| match c {
            ' ' | '\t' | '\n' | '\r' => Some(c),
            _ if c.is_whitespace() => Some(' '),
            '\u{061c}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{feff}'
            | '\u{e0000}'..='\u{e007f}' => None,
            _ if c.is_control() => None,
            _ => Some(c),
        })
        .collect()
}

fn unfence_plan(text: &str) -> &str {
    let Some(inner) = text.strip_prefix("```") else {
        return text;
    };
    let inner = inner.strip_suffix("```").unwrap_or(inner).trim();
    for tag in ["markdown", "json", "text", "md"] {
        if let Some(prefix) = inner.get(..tag.len())
            && prefix.eq_ignore_ascii_case(tag)
        {
            let body = &inner[tag.len()..];
            if body.is_empty() || body.starts_with([' ', '\t', '\r', '\n', '{', '[']) {
                return body.trim();
            }
        }
    }
    inner
}

fn has_plan_text(raw: &str) -> bool {
    let normalized = normalize_plan_text(raw);
    let body = unfence_plan(normalized.trim());
    if body.is_empty() {
        return false;
    }
    match serde_json::from_str::<Value>(body) {
        Ok(value) => has_plan_value(&value),
        Err(_) => true,
    }
}

fn has_plan_value(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
        Value::String(text) => has_plan_text(text),
        Value::Array(items) => items.iter().any(has_plan_value),
        Value::Object(map) => PLAN_BODY_KEYS
            .iter()
            .filter_map(|key| map.get(*key))
            .any(has_plan_value),
    }
}

fn is_plan_tool(name: &str) -> bool {
    let name: String = name
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '_' | '-'))
        .map(|c| c.to_ascii_lowercase())
        .collect();
    matches!(name.as_str(), "exitplanmode" | "planapproval" | "plan")
}

pub fn validate_plan_tool(name: &str, kind: Option<&str>, input: &Value) -> Result<(), DbError> {
    if (is_plan_tool(name) || kind.is_some_and(is_plan_tool)) && !has_plan_value(input) {
        return Err(empty_plan_error());
    }
    Ok(())
}

fn approval_fields<'a>(data: &'a Value, keys: [&str; 2]) -> impl Iterator<Item = &'a Value> {
    keys.into_iter()
        .filter_map(|key| data.get(key))
        .filter(|v| !v.is_null() && !v.as_str().is_some_and(|s| s.trim().is_empty()))
}

fn plan_title(title: &str) -> bool {
    let label = title
        .split(['(', ':', '['])
        .next()
        .unwrap_or_default()
        .trim();
    is_plan_tool(label)
        || label.starts_with("계획 승인")
        || label.to_ascii_lowercase().starts_with("plan approval")
}

fn requires_plan_body(data: &Value, inbox_title: &str) -> bool {
    let action = data
        .get("action")
        .and_then(Value::as_str)
        .and_then(normalized_id);
    let [name, kind] = [["toolName", "tool_name"], ["toolKind", "tool_kind"]]
        .map(|keys| approval_fields(data, keys).find_map(Value::as_str));
    if action.is_some_and(|s| s.eq_ignore_ascii_case("plan"))
        || name.is_some_and(is_plan_tool)
        || kind.is_some_and(is_plan_tool)
    {
        return true;
    }
    matches!(action, None | Some("tool" | "other"))
        && (plan_title(inbox_title)
            || data
                .get("title")
                .and_then(Value::as_str)
                .is_some_and(plan_title)
            || (action.is_none() && name.is_none() && kind.is_none()))
}

fn normalized_id(id: &str) -> Option<&str> {
    let id = id.trim();
    (!id.is_empty()).then_some(id)
}

fn matches_approval_request(
    data: &Value,
    expected: Option<&str>,
    linked: bool,
) -> Result<bool, DbError> {
    let [camel, snake] = ["requestId", "request_id"].map(|key| {
        data.get(key)
            .and_then(Value::as_str)
            .and_then(normalized_id)
    });
    if !linked && !expected.is_some_and(|id| camel == Some(id) || snake == Some(id)) {
        return Ok(false);
    }
    if camel.zip(snake).is_some_and(|(a, b)| a != b)
        || expected.zip(camel.or(snake)).is_some_and(|(a, b)| a != b)
    {
        return Err(DbError::Conflict {
            code: "request_id_mismatch",
            message: "Linked approval request identifiers disagree".to_string(),
        });
    }
    Ok(true)
}

pub fn validate_inbox_approval(
    conn: &Connection,
    session_id: Option<&str>,
    item_id: Option<&str>,
    request_id: Option<&str>,
    title: &str,
) -> Result<(), DbError> {
    let item_id = item_id.and_then(normalized_id);
    let request_id = request_id.and_then(normalized_id);
    if let Some(session_id) = session_id
        && (item_id.is_some() || request_id.is_some())
    {
        let selector = if item_id.is_some() {
            "AND id = ?2"
        } else {
            "ORDER BY position DESC, id DESC"
        };
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT thread_id, turn_id, position, data FROM items \
             WHERE session_id = ?1 AND (kind = 'approval_request' OR \
               CASE WHEN json_valid(data) THEN json_extract(data, '$.kind') END = 'approval_request') {selector}"
        ))?;
        let mut rows = stmt.query(rusqlite::params_from_iter(
            [Some(session_id), item_id].into_iter().flatten(),
        ))?;
        while let Some(row) = rows.next()? {
            let data =
                serde_json::from_str(&row.get::<_, String>(3)?).map_err(|_| empty_plan_error())?;
            if matches_approval_request(&data, request_id, item_id.is_some())? {
                if !requires_plan_body(&data, title) {
                    return Ok(());
                }
                return validate_approval_body(conn, session_id, row, &data);
            }
        }
    }
    if item_id.is_some() || plan_title(title) {
        return Err(empty_plan_error());
    }
    Ok(())
}

fn validate_approval_body(
    conn: &Connection,
    session_id: &str,
    row: &rusqlite::Row<'_>,
    data: &Value,
) -> Result<(), DbError> {
    if approval_fields(data, ["toolInput", "tool_input"])
        .next()
        .is_some_and(has_plan_value)
    {
        return Ok(());
    }
    let thread_id: String = row.get(0)?;
    let turn_id: String = row.get(1)?;
    let position: i64 = row.get(2)?;
    let previous: Option<String> = conn
        .query_row(
            "SELECT data FROM items WHERE session_id = ?1 AND thread_id = ?2 AND turn_id = ?3 \
             AND (kind = 'plan' OR CASE WHEN json_valid(data) THEN json_extract(data, '$.kind') END = 'plan') \
             AND position < ?4 ORDER BY position DESC, id DESC LIMIT 1",
            params![session_id, thread_id, turn_id, position],
            |r| r.get(0),
        )
        .optional()?;
    let plan = previous
        .as_deref()
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
    if !plan
        .as_ref()
        .and_then(|v| v.get("text"))
        .and_then(Value::as_str)
        .is_some_and(has_plan_text)
    {
        return Err(empty_plan_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn truncates_utf8_without_splitting_multibyte_chars() {
        let s = "  안녕🚀세계\n";
        assert_eq!(truncate_utf8_chars(s, 0), "");
        assert_eq!(truncate_utf8_chars(s, 4), "  안녕");
        assert_eq!(truncate_utf8_chars(s, 5), "  안녕🚀");
        assert_eq!(truncate_utf8_chars(s, 100), s);
        assert_eq!(truncate_utf8_bytes("한글", 4), "한");
        assert_eq!(
            truncate_preview_ellipsis("  코드\n  들여쓰기\n", 5),
            "  코드\n..."
        );
    }

    #[test]
    fn search_snippet_handles_unicode_case_expansion_and_preserves_indentation() {
        let text = "İİİ  indented line\n    nested_match();\n";
        let snippet = build_utf8_safe_snippet(text, "nested_match", 60);
        assert!(snippet.contains("    nested_match();\n"));

        let leading = "    let x = 1;\n";
        let lead_snip = build_utf8_safe_snippet(leading, "let", 40);
        assert_eq!(lead_snip, "    let x = 1;\n");
    }

    #[test]
    fn search_matcher_folds_diacritics_and_matches_reversed_terms_literally() {
        assert_eq!(fold_text_for_search("Café au lait"), "cafe au lait");
        assert_eq!(fold_text_for_search("Cafe\u{0301} au lait"), "cafe au lait");
        assert_eq!(fold_text_for_search("Straße İstanbul"), "strasse istanbul");
        assert_eq!(
            fold_text_for_search("한글 100% foo_bar"),
            "한글 100% foo_bar"
        );

        for q in [
            "cafe",
            "CAFÉ",
            "Cafe\u{0301}",
            "lait cafe",
            "lait café",
            "Café au lait",
        ] {
            assert!(
                SearchQueryMatcher::new(q).matches("Café au lait"),
                "expected query `{q}` to match"
            );
        }
        assert!(!SearchQueryMatcher::new("lait espresso").matches("Café au lait"));
        assert!(!SearchQueryMatcher::new("cafe OR espresso").matches("Café au lait"));
        assert!(!SearchQueryMatcher::new("cafe*").matches("Café au lait"));
        assert!(!SearchQueryMatcher::new("\u{0301}").matches("plain ascii text"));
        assert!(SearchQueryMatcher::new("\u{0301}").matches("Cafe\u{0301}"));

        let long_text = format!("{} Café au lait", "x".repeat(260));
        let unaccented_snip = build_utf8_safe_snippet(&long_text, "cafe", 80);
        assert!(unaccented_snip.contains("Café au lait"));
        let reversed_snip = build_utf8_safe_snippet(&long_text, "lait cafe", 80);
        assert!(reversed_snip.contains("Café au lait"));
    }

    #[test]
    fn strict_calendar_and_time_rejects_impossible_dates_and_times() {
        assert!(validate_strict_datetime("2024-02-29").is_ok());
        assert!(validate_strict_datetime("2024-02-29T23:59:59Z").is_ok());
        assert!(validate_strict_datetime("2026-03-15T09:30:00+09:00").is_ok());

        for bad in [
            "2026-02-30",
            "2025-02-29",
            "2026-13-01",
            "2026-00-10",
            "2026-04-00",
            "2026-04-31",
            "2026-03-15T25:00:00Z",
            "2026-03-15T24:00:00Z",
            "2026-03-15T12:60:00Z",
            "25:00",
        ] {
            let err = validate_strict_datetime(bad).expect_err("must reject invalid datetime");
            assert!(
                matches!(
                    err,
                    DbError::InvalidInput {
                        code: "invalid_datetime",
                        ..
                    }
                ),
                "expected invalid_datetime for {bad}, got {err:?}"
            );
        }
    }

    #[test]
    fn schedule_payload_rejects_invalid_numeric_fields_and_caps_bounds() {
        assert!(validate_schedule_payload_dates(&json!({ "month": 2, "day": 30 })).is_err());
        assert!(
            validate_schedule_payload_dates(&json!({ "year": 2025, "month": 2, "day": 29 }))
                .is_err()
        );
        assert!(
            validate_schedule_payload_dates(&json!({ "year": 2024, "month": 2, "day": 29 }))
                .is_ok()
        );
        assert!(validate_schedule_payload_dates(&json!({ "hour": 25, "minute": 0 })).is_err());
        assert_eq!(clamp_page_limit(0), 1);
        assert_eq!(clamp_page_limit(500), 200);
        assert_eq!(bound_max_concurrent_jobs(0, None), 1);
        assert_eq!(bound_max_concurrent_jobs(99, None), MAX_CONCURRENT_JOBS_CAP);
        assert_eq!(bound_max_concurrent_jobs(10, Some(4)), 4);
    }
}
