use reqwest::Method;
use serde::{Deserialize, Deserializer, Serialize};

use crate::client::DeskClient;
use crate::error::DeskError;

fn null_to_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Summary of a bot routine returned by `GET /api/schedules/calendar`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleRoutineItem {
    #[serde(default, deserialize_with = "null_to_default")]
    pub routine_id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub bot_id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub bot_name: String,
    #[serde(default)]
    pub bot_avatar_key: Option<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub title: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub schedule_mode: String,
    #[serde(default)]
    pub cron: Option<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub schedule_summary: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub timezone: String,
    #[serde(default)]
    pub timezone_rule: Option<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub paused: bool,
    #[serde(default, deserialize_with = "null_to_default")]
    pub state: String,
    #[serde(default)]
    pub next_run_at_ms: Option<i64>,
}

/// Single historical or projected schedule occurrence within the queried calendar range.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleOccurrenceItem {
    #[serde(default, deserialize_with = "null_to_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub routine_id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub bot_id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub bot_name: String,
    #[serde(default)]
    pub bot_avatar_key: Option<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub title: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub scheduled_at_ms: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub status: String,
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub schedule_summary: String,
}

/// Soonest running or upcoming schedule entry for the right-hand sidebar.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleUpcomingItem {
    #[serde(default, deserialize_with = "null_to_default")]
    pub routine_id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub bot_id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub bot_name: String,
    #[serde(default)]
    pub bot_avatar_key: Option<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub title: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub scheduled_at_ms: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub status: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub schedule_summary: String,
}

/// Response payload from `GET /api/schedules/calendar`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleCalendarResponse {
    #[serde(default, deserialize_with = "null_to_default")]
    pub timezone: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub start_ms: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub end_ms: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub routines: Vec<ScheduleRoutineItem>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub occurrences: Vec<ScheduleOccurrenceItem>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub upcoming: Vec<ScheduleUpcomingItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SchedulePreviewRequest {
    pub timezone_rule: String,
    pub timezone: String,
    pub schedule_mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_of_day: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub days_of_week: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub day_of_month: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interval_minutes: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interval_hours: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cron: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SchedulePreviewResponse {
    pub timezone_rule: String,
    pub timezone: String,
    pub next_runs_ms: Vec<i64>,
}

fn validate_schedule_preview_request(req: &SchedulePreviewRequest) -> Result<(), DeskError> {
    if req.timezone_rule != "local" {
        return Err(DeskError::InvalidConfig(
            "schedule preview requires timezoneRule='local'".to_string(),
        ));
    }
    if req.timezone.trim().is_empty() {
        return Err(DeskError::InvalidConfig(
            "schedule preview requires timezone".to_string(),
        ));
    }
    if !matches!(
        req.schedule_mode.as_str(),
        "daily" | "weekdays" | "weekly" | "monthly" | "interval" | "custom"
    ) {
        return Err(DeskError::InvalidConfig(
            "unsupported schedule preview mode".to_string(),
        ));
    }
    Ok(())
}

fn validate_schedule_preview_response(
    req: &SchedulePreviewRequest,
    resp: &SchedulePreviewResponse,
) -> Result<(), DeskError> {
    if resp.timezone_rule != "local" {
        return Err(DeskError::Protocol(
            "schedule preview response timezoneRule mismatch".to_string(),
        ));
    }
    if resp.timezone != req.timezone {
        return Err(DeskError::Protocol(
            "schedule preview response timezone mismatch".to_string(),
        ));
    }
    if resp.next_runs_ms.len() > 3 {
        return Err(DeskError::Protocol(
            "schedule preview response exceeded 3 runs".to_string(),
        ));
    }
    if !resp.next_runs_ms.windows(2).all(|w| w[0] < w[1]) {
        return Err(DeskError::Protocol(
            "schedule preview response nextRunsMs is not strictly ascending".to_string(),
        ));
    }
    Ok(())
}

impl DeskClient {
    pub async fn preview_schedule(
        &self,
        req: &SchedulePreviewRequest,
    ) -> Result<SchedulePreviewResponse, DeskError> {
        validate_schedule_preview_request(req)?;
        let url = self.config().http_url("api/schedules/preview")?;
        let resp: SchedulePreviewResponse =
            self.bots_send_json(Method::POST, url, Some(req)).await?;
        validate_schedule_preview_response(req, &resp)?;
        Ok(resp)
    }

    /// Calls `GET /api/schedules/calendar` for the specified UTC millisecond window and local timezone offset.
    pub async fn get_schedule_calendar(
        &self,
        start_ms: i64,
        end_ms: i64,
        tz_offset_minutes: i32,
        upcoming_limit: usize,
    ) -> Result<ScheduleCalendarResponse, DeskError> {
        if end_ms < start_ms {
            return Err(DeskError::InvalidConfig(
                "schedule calendar end_ms must be >= start_ms".to_string(),
            ));
        }
        let clamped_limit = upcoming_limit.clamp(1, 200);
        let mut url = self.config().http_url("api/schedules/calendar")?;
        url.query_pairs_mut()
            .append_pair("startMs", &start_ms.to_string())
            .append_pair("endMs", &end_ms.to_string())
            .append_pair("tzOffsetMinutes", &tz_offset_minutes.to_string())
            .append_pair("upcomingLimit", &clamped_limit.to_string());
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::config::DeskConfig;

    #[test]
    fn schedule_calendar_response_deserializes_resiliently_with_missing_and_null_fields() {
        let minimal: ScheduleCalendarResponse = serde_json::from_str("{}").expect("empty object");
        assert!(minimal.timezone.is_empty());
        assert_eq!(minimal.start_ms, 0);
        assert_eq!(minimal.end_ms, 0);
        assert!(minimal.routines.is_empty());
        assert!(minimal.occurrences.is_empty());
        assert!(minimal.upcoming.is_empty());

        let with_nulls: ScheduleCalendarResponse = serde_json::from_value(json!({
            "timezone": null,
            "startMs": 1_763_856_000_000_i64,
            "endMs": 1_764_460_800_000_i64,
            "routines": [{
                "routineId": "rt-1",
                "botId": "bot-1",
                "botName": "리서치 봇",
                "botAvatarKey": null,
                "title": "아침 브리핑",
                "scheduleMode": "daily",
                "cron": null,
                "scheduleSummary": "매일 09:00",
                "timezone": "Asia/Seoul",
                "paused": false,
                "state": "enabled",
                "nextRunAtMs": null,
                "unknownExtraField": true
            }],
            "occurrences": [{
                "id": "occ-1",
                "routineId": "rt-1",
                "botId": "bot-1",
                "botName": "리서치 봇",
                "title": "아침 브리핑",
                "scheduledAtMs": 1_764_000_000_000_i64,
                "status": "upcoming",
                "runId": null
            }],
            "upcoming": null
        }))
        .expect("resilient decode");

        assert_eq!(with_nulls.routines.len(), 1);
        assert_eq!(with_nulls.routines[0].routine_id, "rt-1");
        assert_eq!(with_nulls.routines[0].bot_avatar_key, None);
        assert_eq!(with_nulls.occurrences.len(), 1);
        assert_eq!(with_nulls.occurrences[0].status, "upcoming");
        assert!(with_nulls.upcoming.is_empty());
    }

    #[tokio::test]
    async fn get_schedule_calendar_queries_contract_endpoint_and_rejects_inverted_window() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = tokio::io::AsyncReadExt::read(&mut stream, &mut buf)
                .await
                .unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(
                req.starts_with(
                    "GET /api/schedules/calendar?startMs=1763856000000&endMs=1764460800000&tzOffsetMinutes=540&upcomingLimit=25 HTTP/1.1"
                ),
                "unexpected request line: {req}"
            );
            assert!(
                req.contains("authorization: Bearer test-token")
                    || req.contains("Authorization: Bearer test-token")
            );

            let resp_body = json!({
                "timezone": "Asia/Seoul",
                "startMs": 1_763_856_000_000_i64,
                "endMs": 1_764_460_800_000_i64,
                "routines": [{
                    "routineId": "rt-daily",
                    "botId": "bot-alpha",
                    "botName": "개발 봇",
                    "botAvatarKey": "preset:2",
                    "title": "주간 요약",
                    "scheduleMode": "weekly",
                    "cron": "0 9 * * 1",
                    "scheduleSummary": "매주 월 09:00",
                    "timezone": "Asia/Seoul",
                    "paused": false,
                    "state": "enabled",
                    "nextRunAtMs": 1_764_000_000_000_i64
                }],
                "occurrences": [{
                    "id": "occ-rt-daily-1",
                    "routineId": "rt-daily",
                    "botId": "bot-alpha",
                    "botName": "개발 봇",
                    "botAvatarKey": "preset:2",
                    "title": "주간 요약",
                    "scheduledAtMs": 1_764_000_000_000_i64,
                    "status": "completed",
                    "runId": "run-123",
                    "scheduleSummary": "매주 월 09:00"
                }],
                "upcoming": [{
                    "routineId": "rt-daily",
                    "botId": "bot-alpha",
                    "botName": "개발 봇",
                    "botAvatarKey": "preset:2",
                    "title": "주간 요약",
                    "scheduledAtMs": 1_764_200_000_000_i64,
                    "status": "upcoming",
                    "scheduleSummary": "매주 월 09:00"
                }]
            })
            .to_string();

            let http_resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            tokio::io::AsyncWriteExt::write_all(&mut stream, http_resp.as_bytes())
                .await
                .unwrap();
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        assert!(matches!(
            client.get_schedule_calendar(200, 100, 540, 20).await,
            Err(DeskError::InvalidConfig(_))
        ));

        let resp = client
            .get_schedule_calendar(1_763_856_000_000, 1_764_460_800_000, 540, 25)
            .await
            .unwrap();
        assert_eq!(resp.timezone, "Asia/Seoul");
        assert_eq!(resp.routines.len(), 1);
        assert_eq!(resp.routines[0].title, "주간 요약");
        assert_eq!(resp.occurrences.len(), 1);
        assert_eq!(resp.occurrences[0].run_id.as_deref(), Some("run-123"));
        assert_eq!(resp.upcoming.len(), 1);
        assert_eq!(resp.upcoming[0].status, "upcoming");

        server.await.unwrap();
    }

    #[tokio::test]
    async fn run_bot_routine_posts_empty_json_and_rejects_invalid_routine_id() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = tokio::io::AsyncReadExt::read(&mut stream, &mut buf)
                .await
                .unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(
                req.starts_with("POST /api/bots/bot-1/routines/rt-9/run HTTP/1.1"),
                "unexpected request: {req}"
            );
            assert!(req.ends_with("{}"));
            let resp_body = json!({ "runId": "run-live-1", "status": "queued" }).to_string();
            let http_resp = format!(
                "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            tokio::io::AsyncWriteExt::write_all(&mut stream, http_resp.as_bytes())
                .await
                .unwrap();
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();
        assert!(matches!(
            client.run_bot_routine("bot-1", "..").await,
            Err(DeskError::InvalidConfig(_))
        ));
        let created = client.run_bot_routine("bot-1", "rt-9").await.unwrap();
        assert_eq!(created["runId"], "run-live-1");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn preview_schedule_posts_minimal_json_and_validates_response() {
        let req = SchedulePreviewRequest {
            timezone_rule: "local".to_string(),
            timezone: "Asia/Seoul".to_string(),
            schedule_mode: "daily".to_string(),
            time_of_day: Some("09:00".to_string()),
            days_of_week: None,
            day_of_month: None,
            interval_minutes: None,
            interval_hours: None,
            cron: None,
        };
        let encoded = serde_json::to_value(&req).unwrap();
        assert_eq!(
            encoded,
            json!({
                "timezoneRule": "local",
                "timezone": "Asia/Seoul",
                "scheduleMode": "daily",
                "timeOfDay": "09:00"
            })
        );

        let ok_resp = SchedulePreviewResponse {
            timezone_rule: "local".to_string(),
            timezone: "Asia/Seoul".to_string(),
            next_runs_ms: vec![1_798_502_400_000, 1_798_588_800_000, 1_798_675_200_000],
        };
        assert!(validate_schedule_preview_response(&req, &ok_resp).is_ok());

        let empty_resp = SchedulePreviewResponse {
            timezone_rule: "local".to_string(),
            timezone: "Asia/Seoul".to_string(),
            next_runs_ms: vec![],
        };
        assert!(validate_schedule_preview_response(&req, &empty_resp).is_ok());

        let wrong_rule = SchedulePreviewResponse {
            timezone_rule: "legacy".to_string(),
            ..ok_resp.clone()
        };
        assert!(matches!(
            validate_schedule_preview_response(&req, &wrong_rule),
            Err(DeskError::Protocol(_))
        ));

        let wrong_tz = SchedulePreviewResponse {
            timezone: "UTC".to_string(),
            ..ok_resp.clone()
        };
        assert!(matches!(
            validate_schedule_preview_response(&req, &wrong_tz),
            Err(DeskError::Protocol(_))
        ));

        let too_many = SchedulePreviewResponse {
            next_runs_ms: vec![1, 2, 3, 4],
            ..ok_resp.clone()
        };
        assert!(matches!(
            validate_schedule_preview_response(&req, &too_many),
            Err(DeskError::Protocol(_))
        ));

        let non_ascending = SchedulePreviewResponse {
            next_runs_ms: vec![10, 10, 20],
            ..ok_resp
        };
        assert!(matches!(
            validate_schedule_preview_response(&req, &non_ascending),
            Err(DeskError::Protocol(_))
        ));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = tokio::io::AsyncReadExt::read(&mut stream, &mut buf)
                .await
                .unwrap();
            let raw = String::from_utf8_lossy(&buf[..n]);
            assert!(
                raw.starts_with("POST /api/schedules/preview HTTP/1.1"),
                "unexpected request: {raw}"
            );
            let (_, body) = raw.split_once("\r\n\r\n").expect("http body");
            let parsed: serde_json::Value = serde_json::from_str(body).expect("json body");
            assert_eq!(
                parsed,
                json!({
                    "timezoneRule": "local",
                    "timezone": "Asia/Seoul",
                    "scheduleMode": "daily",
                    "timeOfDay": "09:00"
                })
            );
            let resp_body = json!({
                "timezoneRule": "local",
                "timezone": "Asia/Seoul",
                "nextRunsMs": [1_798_502_400_000_i64, 1_798_588_800_000_i64]
            })
            .to_string();
            let http_resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            tokio::io::AsyncWriteExt::write_all(&mut stream, http_resp.as_bytes())
                .await
                .unwrap();
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();
        let resp = client.preview_schedule(&req).await.unwrap();
        assert_eq!(
            resp.next_runs_ms,
            vec![1_798_502_400_000_i64, 1_798_588_800_000_i64]
        );
        server.await.unwrap();
    }
}
