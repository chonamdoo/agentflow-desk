use super::ReadError;
use crate::routes_batch3::{Batch3Context, connectors_runtime as rt, personal_oauth};
use af_desk_db::personal_connections::{ReadPermit, ReadPrincipal};
use chrono::{DateTime, Duration, FixedOffset, SecondsFormat, Utc};
use chrono_tz::Tz;
use serde::Deserialize;
use serde_json::{Value, json};

pub(crate) const SCOPE: &str = "https://www.googleapis.com/auth/calendar.freebusy";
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
}
