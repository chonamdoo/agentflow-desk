use af_desk_db::budget_periods::BudgetPeriods;
use af_desk_db::migrate::DbError;
use chrono::{DateTime, Datelike, FixedOffset, Timelike, Utc};

pub const INVALID_TIMEZONE_MESSAGE: &str =
    "알 수 없는 시간대입니다. 목록에서 지역을 선택해 주세요.";

pub fn parse_timezone_rule_field(
    obj: &serde_json::Map<String, serde_json::Value>,
) -> Result<Option<&'static str>, (&'static str, String)> {
    match obj.get("timezoneRule") {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(raw)) => {
            af_desk_db::workflow_routine_webhook::parse_timezone_rule(raw)
                .map(Some)
                .ok_or_else(|| {
                    (
                        "invalid_timezone_rule",
                        "timezoneRule must be 'legacy' or 'local'".to_string(),
                    )
                })
        }
        Some(_) => Err((
            "invalid_timezone_rule",
            "timezoneRule must be 'legacy' or 'local'".to_string(),
        )),
    }
}

pub fn validate_local_timezone_value(
    tz_val: Option<&serde_json::Value>,
) -> Result<(), (&'static str, String)> {
    match tz_val {
        None | Some(serde_json::Value::Null) => Ok(()),
        Some(serde_json::Value::String(s)) => {
            let tz_raw = s.trim();
            if !tz_raw.is_empty() && CronTimezone::resolve_local(Some(tz_raw)).is_none() {
                Err(("invalid_timezone", INVALID_TIMEZONE_MESSAGE.to_string()))
            } else {
                Ok(())
            }
        }
        Some(_) => Err(("invalid_timezone", INVALID_TIMEZONE_MESSAGE.to_string())),
    }
}

pub fn validate_routine_timezone_input(routine: &serde_json::Value) -> Result<(), DbError> {
    let Some(obj) = routine.as_object() else {
        return Ok(());
    };
    let invalid = |(code, message)| DbError::InvalidInput { code, message };
    if parse_timezone_rule_field(obj).map_err(invalid)?
        != Some(af_desk_db::workflow_routine_webhook::TIMEZONE_RULE_LEGACY)
    {
        validate_local_timezone_value(obj.get("timezone")).map_err(invalid)?;
    }
    Ok(())
}

pub fn validate_local_cron_trigger_timezone(
    trigger: &serde_json::Value,
    existing_trigger: Option<&serde_json::Value>,
    default_local: bool,
) -> Result<(), (&'static str, String)> {
    let Some(obj) = trigger.as_object() else {
        return Ok(());
    };
    let is_cron = obj
        .get("type")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|t| t.eq_ignore_ascii_case("cron"));
    if !is_cron {
        return Ok(());
    }
    let existing_is_cron = existing_trigger
        .and_then(|t| t.get("type"))
        .and_then(serde_json::Value::as_str)
        .is_some_and(|t| t.eq_ignore_ascii_case("cron"));
    let effective_rule = match parse_timezone_rule_field(obj)? {
        Some(rule) => rule,
        None if default_local || (existing_trigger.is_some() && !existing_is_cron) => {
            af_desk_db::workflow_routine_webhook::TIMEZONE_RULE_LOCAL
        }
        None => existing_trigger
            .and_then(|t| t.get("timezoneRule"))
            .and_then(serde_json::Value::as_str)
            .and_then(af_desk_db::workflow_routine_webhook::parse_timezone_rule)
            .unwrap_or(af_desk_db::workflow_routine_webhook::TIMEZONE_RULE_LEGACY),
    };
    if effective_rule == af_desk_db::workflow_routine_webhook::TIMEZONE_RULE_LOCAL {
        validate_local_timezone_value(obj.get("timezone"))?;
    }
    Ok(())
}

pub fn budget_periods(tz_name: Option<&str>, now: DateTime<Utc>) -> Result<BudgetPeriods, DbError> {
    match CronTimezone::resolve(tz_name) {
        CronTimezone::Iana(tz) => BudgetPeriods::at(&tz, now),
        CronTimezone::Local => BudgetPeriods::at(&chrono::Local, now),
        CronTimezone::Fixed(offset) => BudgetPeriods::at(&offset, now),
    }
}

#[derive(Debug, Clone, Copy)]
pub enum CronTimezone {
    Iana(chrono_tz::Tz),
    Local,
    Fixed(FixedOffset),
}

impl CronTimezone {
    pub fn resolve(tz_name: Option<&str>) -> Self {
        let trimmed = tz_name.map(str::trim).filter(|s| !s.is_empty());
        if let Some(name) = trimmed {
            if let Ok(tz) = name.parse::<chrono_tz::Tz>() {
                return Self::Iana(tz);
            }
            return Self::Fixed(resolve_timezone_offset(Some(name), 0));
        }
        if let Ok(env_tz) = std::env::var("TZ")
            && let Ok(tz) = env_tz.trim().parse::<chrono_tz::Tz>()
        {
            return Self::Iana(tz);
        }
        Self::Local
    }

    pub fn resolve_local(tz_name: Option<&str>) -> Option<Self> {
        let trimmed = tz_name.map(str::trim).filter(|s| !s.is_empty());
        if let Some(name) = trimmed {
            let canonical = match name {
                "Asia/Calcutta" => "Asia/Kolkata",
                "Asia/Saigon" => "Asia/Ho_Chi_Minh",
                "Asia/Katmandu" => "Asia/Kathmandu",
                "Europe/Kiev" => "Europe/Kyiv",
                other => other,
            };
            if let Ok(tz) = canonical.parse::<chrono_tz::Tz>() {
                return Some(Self::Iana(tz));
            }
            if let Some(mins) = parse_utc_offset_minutes(canonical)
                && let Some(off) = FixedOffset::east_opt(mins * 60)
            {
                return Some(Self::Fixed(off));
            }
            if let Some(mins) = named_timezone_offset_minutes(canonical)
                && let Some(off) = FixedOffset::east_opt(mins * 60)
            {
                return Some(Self::Fixed(off));
            }
            return None;
        }
        if let Ok(env_tz) = std::env::var("TZ")
            && let Ok(tz) = env_tz.trim().parse::<chrono_tz::Tz>()
        {
            return Some(Self::Iana(tz));
        }
        Some(Self::Local)
    }

    pub fn naive_local(self, dt_utc: DateTime<Utc>) -> chrono::NaiveDateTime {
        match self {
            Self::Iana(tz) => dt_utc.with_timezone(&tz).naive_local(),
            Self::Local => dt_utc.with_timezone(&chrono::Local).naive_local(),
            Self::Fixed(offset) => dt_utc.with_timezone(&offset).naive_local(),
        }
    }

    pub fn display_label(self, at_utc: DateTime<Utc>) -> String {
        match self {
            Self::Iana(tz) => tz.name().to_string(),
            Self::Local => {
                if let Ok(env_tz) = std::env::var("TZ") {
                    let trimmed = env_tz.trim();
                    if !trimmed.is_empty() && trimmed.parse::<chrono_tz::Tz>().is_ok() {
                        return trimmed.to_string();
                    }
                }
                let mins = self.offset_seconds(at_utc) / 60;
                let sign = if mins >= 0 { '+' } else { '-' };
                let abs = mins.abs();
                format!("UTC{sign}{:02}:{:02}", abs / 60, abs % 60)
            }
            Self::Fixed(offset) => {
                let mins = offset.local_minus_utc() / 60;
                if mins == 0 {
                    "UTC".to_string()
                } else {
                    let sign = if mins >= 0 { '+' } else { '-' };
                    let abs = mins.abs();
                    format!("UTC{sign}{:02}:{:02}", abs / 60, abs % 60)
                }
            }
        }
    }

    pub fn offset_seconds(self, dt_utc: DateTime<Utc>) -> i32 {
        use chrono::Offset;
        match self {
            Self::Iana(tz) => dt_utc.with_timezone(&tz).offset().fix().local_minus_utc(),
            Self::Local => dt_utc
                .with_timezone(&chrono::Local)
                .offset()
                .fix()
                .local_minus_utc(),
            Self::Fixed(offset) => offset.local_minus_utc(),
        }
    }

    pub fn format_local(self, dt_utc: DateTime<Utc>, fmt: &str) -> String {
        match self {
            Self::Iana(tz) => dt_utc.with_timezone(&tz).format(fmt).to_string(),
            Self::Local => dt_utc.with_timezone(&chrono::Local).format(fmt).to_string(),
            Self::Fixed(offset) => dt_utc.with_timezone(&offset).format(fmt).to_string(),
        }
    }

    pub fn components(self, dt_utc: DateTime<Utc>) -> (usize, u32, u32, usize, usize) {
        match self {
            Self::Iana(tz) => {
                let local = dt_utc.with_timezone(&tz);
                (
                    local.month() as usize,
                    local.day(),
                    local.weekday().num_days_from_sunday(),
                    local.hour() as usize,
                    local.minute() as usize,
                )
            }
            Self::Local => {
                let local = dt_utc.with_timezone(&chrono::Local);
                (
                    local.month() as usize,
                    local.day(),
                    local.weekday().num_days_from_sunday(),
                    local.hour() as usize,
                    local.minute() as usize,
                )
            }
            Self::Fixed(offset) => {
                let local = dt_utc.with_timezone(&offset);
                (
                    local.month() as usize,
                    local.day(),
                    local.weekday().num_days_from_sunday(),
                    local.hour() as usize,
                    local.minute() as usize,
                )
            }
        }
    }
}

/// Resolves a timezone string (IANA preset or `UTC±HH:MM`) to a `FixedOffset`, falling back to `fallback_offset_minutes`.
pub fn resolve_timezone_offset(tz_name: Option<&str>, fallback_offset_minutes: i32) -> FixedOffset {
    let fallback_mins = fallback_offset_minutes.clamp(-720, 840);
    if let Some(raw) = tz_name.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(mins) = named_timezone_offset_minutes(raw)
            && let Some(off) = FixedOffset::east_opt(mins * 60)
        {
            return off;
        }
        if let Some(mins) = parse_utc_offset_minutes(raw)
            && let Some(off) = FixedOffset::east_opt(mins * 60)
        {
            return off;
        }
    }
    FixedOffset::east_opt(fallback_mins * 60)
        .unwrap_or_else(|| FixedOffset::east_opt(0).expect("UTC offset"))
}

pub fn named_timezone_offset_minutes(name: &str) -> Option<i32> {
    match name.to_ascii_lowercase().as_str() {
        "asia/seoul" | "asia/tokyo" | "kst" | "jst" => Some(540),
        "utc" | "etc/utc" | "gmt" | "europe/london" => Some(0),
        "america/los_angeles" | "pst" => Some(-480),
        "america/denver" | "mst" => Some(-420),
        "america/chicago" | "cst" => Some(-360),
        "america/new_york" | "est" => Some(-300),
        "europe/berlin" | "europe/paris" | "cet" => Some(60),
        "asia/shanghai" | "asia/singapore" | "asia/hong_kong" => Some(480),
        "australia/sydney" => Some(600),
        _ => None,
    }
}

pub fn parse_utc_offset_minutes(raw: &str) -> Option<i32> {
    let stripped = raw
        .strip_prefix("UTC")
        .or_else(|| raw.strip_prefix("utc"))
        .or_else(|| raw.strip_prefix("GMT"))
        .or_else(|| raw.strip_prefix("gmt"))
        .unwrap_or(raw)
        .trim();
    if stripped.is_empty() {
        return None;
    }
    let (sign, rest) = if let Some(r) = stripped.strip_prefix('+') {
        (1, r)
    } else {
        let r = stripped.strip_prefix('-')?;
        (-1, r)
    };
    let (h_str, m_str) = match rest.split_once(':') {
        Some((h, m)) => (h, m),
        None => (rest, "0"),
    };
    let hours: i32 = h_str.parse().ok()?;
    let mins: i32 = m_str.parse().ok()?;
    if !(0..=14).contains(&hours) || !(0..=59).contains(&mins) {
        return None;
    }
    let total = sign * (hours * 60 + mins);
    (-720..=840).contains(&total).then_some(total)
}
