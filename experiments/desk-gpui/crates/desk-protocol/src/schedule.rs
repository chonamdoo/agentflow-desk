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

impl DeskClient {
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
}
