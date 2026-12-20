use super::ReadError;
use crate::routes_batch3::{Batch3Context, connectors_runtime as rt, personal_oauth};
use af_desk_db::personal_connections::{ReadPermit, ReadPrincipal, actions::CalendarCreatePayload};
use chrono::{
    DateTime, Duration, FixedOffset, LocalResult, NaiveDate, NaiveDateTime, SecondsFormat,
    TimeZone, Utc,
};
use chrono_tz::Tz;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(crate) const SCOPE: &str = "https://www.googleapis.com/auth/calendar.freebusy";
pub(crate) const WRITE_SCOPE: &str = "https://www.googleapis.com/auth/calendar.events";
pub(crate) const API_BASE: &str = "https://www.googleapis.com";
const ENDPOINT: &str = "https://www.googleapis.com/calendar/v3/freeBusy";
pub(super) const OP: &str = "calendar.availability";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Window {
    calendars: Vec<String>,
    time_zone: String,
    start: DateTime<FixedOffset>,
    end: DateTime<FixedOffset>,
    min_minutes: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Response {
    kind: String,
    time_min: DateTime<Utc>,
    time_max: DateTime<Utc>,
    calendars: Calendars,
    #[serde(default)]
    groups: std::collections::BTreeMap<String, Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Calendars {
    primary: Option<Value>,
}

#[derive(Deserialize)]
struct Busy {
    start: DateTime<Utc>,
    end: DateTime<Utc>,
}

#[derive(Deserialize)]
struct Day {
    busy: Vec<Busy>,
    #[serde(default)]
    errors: Vec<Value>,
}

fn gaps(
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    min: Duration,
    days: impl IntoIterator<Item = Day>,
) -> Option<Vec<(DateTime<Utc>, DateTime<Utc>)>> {
    let mut blocks = Vec::new();
    let mut seen = false;
    for day in days {
        seen = true;
        if !day.errors.is_empty() || day.busy.len() > 4096 {
            return None;
        }
        for b in day.busy {
            if b.start >= b.end {
                return None;
            }
            if b.start < end && b.end > start {
                blocks.push((b.start.max(start), b.end.min(end)));
            }
        }
    }
    if !seen {
        return None;
    }
    blocks.sort_unstable();
    let mut free = Vec::new();
    let mut cursor = start;
    for (begin, finish) in blocks {
        if begin - cursor >= min {
            free.push((cursor, begin));
        }
        cursor = cursor.max(finish);
    }
    if end - cursor >= min {
        free.push((cursor, end));
    }
    Some(free)
}

impl Window {
    fn zone(&self) -> Result<Tz, ReadError> {
        let zone = self
            .time_zone
            .parse::<Tz>()
            .map_err(|_| ReadError::Invalid)?;
        if self.calendars != ["primary"]
            || self.start >= self.end
            || self.end - self.start > Duration::days(31)
            || !(1..=1440).contains(&self.min_minutes)
            || [self.start, self.end].iter().any(|t| {
                t.with_timezone(&zone).fixed_offset().offset() != t.offset()
                    || t.timestamp_subsec_nanos() != 0
                    || !(0..=253402214399).contains(&t.timestamp())
            })
        {
            return Err(ReadError::Invalid);
        }
        Ok(zone)
    }

    fn result(&self, zone: Tz, raw: &[u8]) -> Result<Value, ReadError> {
        let data: Response = serde_json::from_slice(raw).map_err(|_| ReadError::Unavailable)?;
        if data.kind != "calendar#freeBusy"
            || data.time_min != self.start
            || data.time_max != self.end
            || !data.groups.is_empty()
        {
            return Err(ReadError::Unavailable);
        }
        let free = data
            .calendars
            .primary
            .and_then(|v| serde_json::from_value::<Day>(v).ok())
            .and_then(|day| {
                gaps(
                    data.time_min,
                    data.time_max,
                    Duration::minutes(self.min_minutes),
                    [day],
                )
            });
        let missing = free.is_none();
        let stamp = |t: DateTime<Utc>| {
            t.with_timezone(&zone)
                .to_rfc3339_opts(SecondsFormat::AutoSi, true)
        };
        let items: Vec<_> = free
            .unwrap_or_default()
            .into_iter()
            .map(|(start, end)| json!({"start":stamp(start),"end":stamp(end)}))
            .collect();
        let result = json!({"status":if missing{"partial"}else{"ok"},"items":items,"timeZone":self.time_zone,"observedAt":Utc::now(),"source":uuid::Uuid::new_v4().to_string(),"missing":usize::from(missing),"missingCalendars":if missing{vec!["primary"]}else{vec![]},"nextCursor":null,"untrusted":true});
        if serde_json::to_vec(&result)
            .map_err(|_| ReadError::Unavailable)?
            .len()
            > super::MAX_BODY
        {
            return Err(ReadError::Unavailable);
        }
        Ok(result)
    }
}

pub(super) async fn execute(
    ctx: &Batch3Context<'_>,
    who: &ReadPrincipal,
    id: &str,
    args: Value,
) -> Result<Value, ReadError> {
    let window: Window = serde_json::from_value(args).map_err(|_| ReadError::Invalid)?;
    let zone = window.zone()?;
    let (permit, (token, observation)) = ctx
        .db
        .with_personal_read(id, who, OP, None, |p: ReadPermit| {
            if p.kind != "google_calendar" {
                return Err(ReadError::Denied);
            }
            let token = personal_oauth::google_access(ctx, &p)?;
            Ok((p, token))
        })
        .map_err(|_| ReadError::Changed)??;
    let payload=json!({"timeMin":window.start,"timeMax":window.end,"timeZone":"UTC","items":[{"id":"primary"}],"calendarExpansionMax":1}).to_string();
    let url = personal_oauth::endpoint(ctx, ENDPOINT);
    let mut headers = [
        ("Authorization".into(), format!("Bearer {}", token.as_str())),
        ("Content-Type".into(), "application/json".into()),
    ];
    let mut changed = false;
    let response =
        rt::guarded_connector_request("POST", &url, &headers, Some(&payload), ctx, |cmd| {
            let child = ctx
                .db
                .with_personal_read(id, who, OP, Some(&permit), |_| cmd.spawn());
            changed = child.is_err();
            child
                .ok()
                .and_then(Result::ok)
                .ok_or_else(|| rt::ConnectorHttpFailure {
                    status: http::StatusCode::FORBIDDEN,
                    code: "read_not_sent",
                    message: "Read not sent".into(),
                })
        })
        .await;
    af_vault::Zeroize::zeroize(&mut headers[0].1);
    let response = response.map_err(|_| {
        if changed {
            ReadError::Changed
        } else {
            ReadError::Unavailable
        }
    })?;
    ctx.db
        .with_personal_read(id, who, OP, Some(&permit), |_| {
            observation.note(response.status)
        })
        .map_err(|_| ReadError::Changed)?;
    match response.status {
        200 => window.result(zone, &response.body),
        401 => Err(ReadError::Reauthenticate),
        403 if personal_oauth::quota_limited(&response.body) => Err(ReadError::Unavailable),
        403 => Err(ReadError::Denied),
        _ => Err(ReadError::Unavailable),
    }
}

pub(crate) struct CalendarValidationError {
    pub code: &'static str,
    pub message: String,
}

pub(crate) struct CalendarEventResult {
    pub external_ref: String,
    pub external_link: Option<String>,
    pub confirmed_start: Option<String>,
    pub confirmed_end: Option<String>,
}

fn resolve_timed_field(
    raw: &str,
    field: &str,
    zone: Tz,
    tz_label: &str,
) -> Result<DateTime<FixedOffset>, CalendarValidationError> {
    let trimmed = raw.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        if dt.timestamp_subsec_nanos() != 0 || !(0..=253402214399).contains(&dt.timestamp()) {
            return Err(CalendarValidationError {
                code: "invalid_action_payload",
                message: format!("{field} must be a whole-second RFC 3339 timestamp"),
            });
        }
        if dt.with_timezone(&zone).fixed_offset().offset() != dt.offset() {
            return Err(CalendarValidationError {
                code: "invalid_local_time",
                message: format!(
                    "{field} offset does not match IANA timeZone {tz_label} at that instant"
                ),
            });
        }
        return Ok(dt);
    }
    if let Ok(naive) = NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%dT%H:%M:%S") {
        return match zone.from_local_datetime(&naive) {
            LocalResult::Single(dt) => Ok(dt.fixed_offset()),
            LocalResult::None => Err(CalendarValidationError {
                code: "invalid_local_time",
                message: format!(
                    "{field} does not exist in {tz_label} due to daylight saving transition"
                ),
            }),
            LocalResult::Ambiguous(early, late) => Err(CalendarValidationError {
                code: "ambiguous_local_time",
                message: format!(
                    "{field} is ambiguous in {tz_label}; disambiguate with explicit offset: {} or {}",
                    early.to_rfc3339(),
                    late.to_rfc3339()
                ),
            }),
        };
    }
    Err(CalendarValidationError {
        code: "invalid_action_payload",
        message: format!("{field} must be RFC 3339 with offset or local YYYY-MM-DDTHH:MM:SS"),
    })
}

pub(crate) fn validate_and_normalize_create_payload(
    payload: &mut Value,
) -> Result<(), CalendarValidationError> {
    let obj = payload
        .as_object_mut()
        .ok_or_else(|| CalendarValidationError {
            code: "invalid_action_payload",
            message: "calendar.create payload must be a JSON object".into(),
        })?;
    let tz_label = obj
        .get("timeZone")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let zone = tz_label
        .parse::<Tz>()
        .map_err(|_| CalendarValidationError {
            code: "invalid_action_payload",
            message: "timeZone must be a valid IANA time zone".into(),
        })?;
    let all_day = match obj.get("allDay") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(CalendarValidationError {
                code: "invalid_action_payload",
                message: "allDay must be a boolean".into(),
            });
        }
    };
    let start_raw = obj
        .get("start")
        .and_then(Value::as_str)
        .ok_or_else(|| CalendarValidationError {
            code: "invalid_action_payload",
            message: "start is required".into(),
        })?
        .to_string();
    let end_raw = obj
        .get("end")
        .and_then(Value::as_str)
        .ok_or_else(|| CalendarValidationError {
            code: "invalid_action_payload",
            message: "end is required".into(),
        })?
        .to_string();
    if all_day {
        let start_date = NaiveDate::parse_from_str(start_raw.trim(), "%Y-%m-%d").map_err(|_| {
            CalendarValidationError {
                code: "invalid_action_payload",
                message: "all-day start must be YYYY-MM-DD".into(),
            }
        })?;
        let end_date = NaiveDate::parse_from_str(end_raw.trim(), "%Y-%m-%d").map_err(|_| {
            CalendarValidationError {
                code: "invalid_action_payload",
                message: "all-day end must be YYYY-MM-DD".into(),
            }
        })?;
        if end_date <= start_date || (end_date - start_date).num_days() > 31 {
            return Err(CalendarValidationError {
                code: "invalid_action_payload",
                message: "all-day end must be after start and within 31 days".into(),
            });
        }
        obj.insert(
            "start".into(),
            Value::String(start_date.format("%Y-%m-%d").to_string()),
        );
        obj.insert(
            "end".into(),
            Value::String(end_date.format("%Y-%m-%d").to_string()),
        );
        return Ok(());
    }
    let start_dt = resolve_timed_field(&start_raw, "start", zone, &tz_label)?;
    let end_dt = resolve_timed_field(&end_raw, "end", zone, &tz_label)?;
    if end_dt <= start_dt || end_dt - start_dt > Duration::days(31) {
        return Err(CalendarValidationError {
            code: "invalid_action_payload",
            message: "end must be after start and within 31 days".into(),
        });
    }
    obj.insert("start".into(), Value::String(start_dt.to_rfc3339()));
    obj.insert("end".into(), Value::String(end_dt.to_rfc3339()));
    Ok(())
}

fn day_boundary_utc(date: NaiveDate, zone: Tz, end_bound: bool) -> Result<DateTime<Utc>, String> {
    let midnight = date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| "Invalid calendar date".to_string())?;
    match zone.from_local_datetime(&midnight) {
        LocalResult::Single(dt) => Ok(dt.with_timezone(&Utc)),
        LocalResult::Ambiguous(early, late) => Ok(if end_bound {
            late.with_timezone(&Utc)
        } else {
            early.with_timezone(&Utc)
        }),
        LocalResult::None => {
            let shifted = midnight + Duration::hours(1);
            zone.from_local_datetime(&shifted)
                .earliest()
                .map(|dt| dt.with_timezone(&Utc))
                .ok_or_else(|| "Unable to resolve midnight boundary in timeZone".to_string())
        }
    }
}

pub(crate) fn calendar_create_window_utc(
    payload: &CalendarCreatePayload,
) -> Result<(DateTime<Utc>, DateTime<Utc>), String> {
    let zone = payload
        .time_zone
        .parse::<Tz>()
        .map_err(|_| "Invalid IANA timeZone".to_string())?;
    if payload.all_day {
        let start_date = NaiveDate::parse_from_str(payload.start.trim(), "%Y-%m-%d")
            .map_err(|_| "Invalid all-day start date".to_string())?;
        let end_date = NaiveDate::parse_from_str(payload.end.trim(), "%Y-%m-%d")
            .map_err(|_| "Invalid all-day end date".to_string())?;
        let start_utc = day_boundary_utc(start_date, zone, false)?;
        let end_utc = day_boundary_utc(end_date, zone, true)?;
        if end_utc <= start_utc {
            return Err("All-day end must be after start".to_string());
        }
        return Ok((start_utc, end_utc));
    }
    let start_dt = DateTime::parse_from_rfc3339(payload.start.trim())
        .map_err(|_| "Invalid timed start".to_string())?
        .with_timezone(&Utc);
    let end_dt = DateTime::parse_from_rfc3339(payload.end.trim())
        .map_err(|_| "Invalid timed end".to_string())?
        .with_timezone(&Utc);
    if end_dt <= start_dt {
        return Err("end must be after start".to_string());
    }
    Ok((start_dt, end_dt))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FreeBusyCheckResponse {
    kind: String,
    time_min: DateTime<Utc>,
    time_max: DateTime<Utc>,
    calendars: BTreeMap<String, Day>,
}

pub(crate) fn parse_freebusy_conflict(
    calendar_id: &str,
    time_min: DateTime<Utc>,
    time_max: DateTime<Utc>,
    raw: &[u8],
) -> Result<bool, ()> {
    let data: FreeBusyCheckResponse = serde_json::from_slice(raw).map_err(|_| ())?;
    if data.kind != "calendar#freeBusy" || data.time_min != time_min || data.time_max != time_max {
        return Err(());
    }
    let day = data.calendars.get(calendar_id).ok_or(())?;
    if !day.errors.is_empty() || day.busy.len() > 4096 {
        return Err(());
    }
    for b in &day.busy {
        if b.start >= b.end {
            return Err(());
        }
        if b.start < time_max && b.end > time_min {
            return Ok(true);
        }
    }
    Ok(false)
}

fn sanitize_event_link(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty()
        || trimmed.len() > 2048
        || trimmed.chars().any(char::is_control)
        || !trimmed.starts_with("https://")
    {
        return None;
    }
    Some(trimmed.to_string())
}

fn sanitize_confirmed_time(node: Option<&Value>) -> Option<String> {
    let raw = node?
        .get("dateTime")
        .or_else(|| node?.get("date"))
        .and_then(Value::as_str)?
        .trim();
    if raw.is_empty() || raw.len() > 64 || raw.chars().any(char::is_control) {
        return None;
    }
    Some(raw.to_string())
}

pub(crate) fn extract_calendar_event_result(val: &Value) -> Option<CalendarEventResult> {
    let external_ref = val
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))?
        .to_string();
    let external_link = sanitize_event_link(val.get("htmlLink").and_then(Value::as_str));
    let confirmed_start = sanitize_confirmed_time(val.get("start"));
    let confirmed_end = sanitize_confirmed_time(val.get("end"));
    Some(CalendarEventResult {
        external_ref,
        external_link,
        confirmed_start,
        confirmed_end,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn primary_calendar_synthetic_intersection_does_not_assume_missing_is_free() {
        let start = "2026-12-20T04:00:00Z".parse::<DateTime<Utc>>().unwrap();
        let at = |n| start + Duration::minutes(n);
        let day = |a, b| Day {
            busy: vec![Busy {
                start: at(a),
                end: at(b),
            }],
            errors: vec![],
        };
        let result = |days| gaps(start, at(300), Duration::minutes(60), days);
        assert_eq!(
            result(vec![day(60, 120), day(90, 180)]),
            Some(vec![(start, at(60)), (at(180), at(300))])
        );
        assert_eq!(
            result(vec![day(-60, 0), day(300, 400)]),
            Some(vec![(start, at(300))])
        );
        assert_eq!(
            result(vec![
                day(60, 120),
                Day {
                    busy: vec![],
                    errors: vec![json!({"reason":"notFound"})]
                }
            ]),
            None
        );
    }

    #[test]
    fn sanitize_event_link_accepts_only_clean_https_urls() {
        assert_eq!(
            sanitize_event_link(Some("https://calendar.google.com/calendar/event?eid=abc")),
            Some("https://calendar.google.com/calendar/event?eid=abc".to_string())
        );
        assert_eq!(
            sanitize_event_link(Some("http://calendar.google.com/calendar/event?eid=abc")),
            None
        );
        assert_eq!(
            sanitize_event_link(Some("https://calendar.google.com/event\r\nX-Injected: 1")),
            None
        );
        let too_long = format!("https://calendar.google.com/{}", "a".repeat(2049));
        assert_eq!(sanitize_event_link(Some(&too_long)), None);
        assert_eq!(sanitize_event_link(Some("   ")), None);
        assert_eq!(sanitize_event_link(None), None);
    }
}
