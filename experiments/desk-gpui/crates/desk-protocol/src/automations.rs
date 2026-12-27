use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::bots::{null_as_default, percent_encode_path_segment};
use crate::client::DeskClient;
use crate::error::DeskError;

pub const AUTOMATION_EVENT_KINDS: &[&str] = &[
    "session.finished",
    "session.failed",
    "session.needs_input",
    "session.pr_feedback",
    "pr.opened",
    "pr.merged",
    "pr.checks_failed",
    "pr.review_requested",
    "issue.opened",
    "issue.labeled",
    "issue.commented",
];

pub const DEFAULT_AUTOMATION_EVENT: &str = "pr.checks_failed";

pub const AUTOMATION_OVERLAP_POLICIES: &[&str] = &["skip-if-running", "queue", "run-anyway"];

pub fn canonical_automation_event_name(event: &str) -> &str {
    match event.trim() {
        "github.issue.opened" => "issue.opened",
        other => other,
    }
}

pub fn event_filter_fields(event: &str) -> &'static [&'static str] {
    let canonical = canonical_automation_event_name(event);
    if canonical.starts_with("issue.") {
        &["labels", "authors"]
    } else if canonical.starts_with("pr.") {
        &["branches", "authors", "labels"]
    } else {
        &[]
    }
}

pub fn parse_comma_filter_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect()
}

pub fn format_comma_filter_list(items: &[String]) -> String {
    items.join(", ")
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationEventFilter {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub branches: Vec<String>,
}

impl AutomationEventFilter {
    pub fn from_trigger_value(trigger: &Value) -> Self {
        let Some(filter) = trigger.get("filter").and_then(Value::as_object) else {
            return Self::default();
        };
        let read_list = |key: &str| -> Vec<String> {
            filter
                .get(key)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        };
        Self {
            labels: read_list("labels"),
            authors: read_list("authors"),
            branches: read_list("branches"),
        }
    }

    pub fn field(&self, key: &str) -> &[String] {
        match key {
            "labels" => &self.labels,
            "authors" => &self.authors,
            "branches" => &self.branches,
            _ => &[],
        }
    }

    pub fn active_count(&self, event: &str) -> usize {
        event_filter_fields(event)
            .iter()
            .filter(|k| !self.field(k).is_empty())
            .count()
    }

    pub fn apply_to_trigger(&self, base: &Value, event: &str) -> Value {
        let canonical = canonical_automation_event_name(event);
        let mut obj = base.as_object().cloned().unwrap_or_else(Map::new);
        obj.remove("cron");
        obj.remove("expression");
        obj.insert("type".to_string(), json!("event"));
        obj.insert("event".to_string(), json!(canonical));
        let supported = event_filter_fields(canonical);
        let mut filter_obj = obj
            .get("filter")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_else(Map::new);
        for key in ["labels", "authors", "branches"] {
            if supported.contains(&key) {
                let items = self.field(key);
                if items.is_empty() {
                    filter_obj.remove(key);
                } else {
                    filter_obj.insert(key.to_string(), json!(items));
                }
            } else {
                filter_obj.remove(key);
            }
        }
        if filter_obj.is_empty() {
            obj.remove("filter");
        } else {
            obj.insert("filter".to_string(), Value::Object(filter_obj));
        }
        Value::Object(obj)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationTriagePolicy {
    pub comment: bool,
    pub close_rejected: bool,
    pub auto_start: bool,
}

impl Default for AutomationTriagePolicy {
    fn default() -> Self {
        Self {
            comment: true,
            close_rejected: false,
            auto_start: false,
        }
    }
}

impl AutomationTriagePolicy {
    pub fn from_action_value(action: &Value) -> Self {
        let Some(policy) = action.get("policy").and_then(Value::as_object) else {
            return Self::default();
        };
        Self {
            comment: policy
                .get("comment")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            close_rejected: policy
                .get("closeRejected")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            auto_start: policy
                .get("autoStart")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }
    }

    pub fn apply_to_policy_object(&self, obj: &mut Map<String, Value>) {
        let mut policy = obj
            .get("policy")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_else(Map::new);
        policy.insert("comment".to_string(), json!(self.comment));
        policy.insert("closeRejected".to_string(), json!(self.close_rejected));
        policy.insert("autoStart".to_string(), json!(self.auto_start));
        obj.insert("policy".to_string(), Value::Object(policy));
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationQuietHours {
    pub start: String,
    pub end: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
}

pub fn is_valid_hhmm(raw: &str) -> bool {
    let trimmed = raw.trim();
    let Some((h, m)) = trimmed.split_once(':') else {
        return false;
    };
    if h.len() != 2 || m.len() != 2 {
        return false;
    }
    let Ok(hour) = h.parse::<u8>() else {
        return false;
    };
    let Ok(minute) = m.parse::<u8>() else {
        return false;
    };
    hour < 24 && minute < 60
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationGuardsConfig {
    pub overlap_policy: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrent: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_per_day: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_hours: Option<AutomationQuietHours>,
    #[serde(default)]
    pub catch_up_missed: bool,
}

impl Default for AutomationGuardsConfig {
    fn default() -> Self {
        Self {
            overlap_policy: "skip-if-running".to_string(),
            max_concurrent: None,
            max_per_day: None,
            quiet_hours: None,
            catch_up_missed: false,
        }
    }
}

impl AutomationGuardsConfig {
    pub fn from_value(guards: &Value) -> Self {
        let Some(obj) = guards.as_object() else {
            return Self::default();
        };
        let overlap_policy = obj
            .get("overlapPolicy")
            .and_then(Value::as_str)
            .filter(|s| AUTOMATION_OVERLAP_POLICIES.contains(s))
            .unwrap_or("skip-if-running")
            .to_string();
        let max_concurrent = obj
            .get("maxConcurrent")
            .and_then(Value::as_u64)
            .filter(|n| *n >= 1);
        let max_per_day = obj.get("maxPerDay").and_then(Value::as_u64);
        let quiet_hours = obj
            .get("quietHours")
            .and_then(Value::as_object)
            .and_then(|q| {
                let start = q.get("start").and_then(Value::as_str)?.trim().to_string();
                let end = q.get("end").and_then(Value::as_str)?.trim().to_string();
                let timezone = q
                    .get("timezone")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                Some(AutomationQuietHours {
                    start,
                    end,
                    timezone,
                })
            });
        let catch_up_missed = obj
            .get("catchUpMissed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Self {
            overlap_policy,
            max_concurrent,
            max_per_day,
            quiet_hours,
            catch_up_missed,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        self.validate_for_scope(true)
    }

    pub fn validate_for_scope(&self, include_extended: bool) -> Result<(), String> {
        if !AUTOMATION_OVERLAP_POLICIES.contains(&self.overlap_policy.as_str()) {
            return Err(format!(
                "지원하지 않는 중복 실행 정책입니다: {}",
                self.overlap_policy
            ));
        }
        if include_extended {
            if let Some(n) = self.max_concurrent
                && n < 1
            {
                return Err("동시 실행 상한은 1 이상이어야 합니다.".to_string());
            }
            if let Some(n) = self.max_per_day
                && n < 1
            {
                return Err("하루 최대 실행 수는 1 이상이어야 합니다.".to_string());
            }
            if let Some(ref q) = self.quiet_hours
                && (!is_valid_hhmm(&q.start) || !is_valid_hhmm(&q.end))
            {
                return Err("조용한 시간은 HH:MM 형식(00:00~23:59)이어야 합니다.".to_string());
            }
        }
        Ok(())
    }

    pub fn apply_to_value(&self, base: &Value, include_extended: bool) -> Value {
        let mut obj = base.as_object().cloned().unwrap_or_else(Map::new);
        obj.insert("overlapPolicy".to_string(), json!(self.overlap_policy));
        if include_extended {
            match self.max_concurrent {
                Some(n) => {
                    obj.insert("maxConcurrent".to_string(), json!(n));
                }
                None => {
                    obj.remove("maxConcurrent");
                }
            }
            match self.max_per_day {
                Some(n) => {
                    obj.insert("maxPerDay".to_string(), json!(n));
                }
                None => {
                    if obj.contains_key("maxPerDay") {
                        obj.insert("maxPerDay".to_string(), Value::Null);
                    }
                }
            }
            match &self.quiet_hours {
                Some(q) => {
                    let mut qobj = obj
                        .get("quietHours")
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_else(Map::new);
                    qobj.insert("start".to_string(), json!(q.start.trim()));
                    qobj.insert("end".to_string(), json!(q.end.trim()));
                    if let Some(ref tz) = q.timezone {
                        qobj.insert("timezone".to_string(), json!(tz));
                    }
                    obj.insert("quietHours".to_string(), Value::Object(qobj));
                }
                None => {
                    if obj.contains_key("quietHours") {
                        obj.insert("quietHours".to_string(), Value::Null);
                    }
                }
            }
            obj.insert("catchUpMissed".to_string(), json!(self.catch_up_missed));
        }
        Value::Object(obj)
    }
}

/// Project automation item returned by `GET /api/automations`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationItemRecord {
    pub automation: Value,
    #[serde(default, deserialize_with = "null_as_default")]
    pub states: Vec<Value>,
    #[serde(default)]
    pub last_run: Option<Value>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub read_only: bool,
}

#[derive(Deserialize)]
struct AutomationsListEnvelope {
    #[serde(default, deserialize_with = "null_as_default")]
    automations: Vec<AutomationItemRecord>,
}

impl DeskClient {
    /// Calls `GET /api/automations` (optionally scoped to `project_id`).
    pub async fn list_automations(
        &self,
        project_id: Option<&str>,
    ) -> Result<Vec<AutomationItemRecord>, DeskError> {
        self.list_automations_filtered(project_id, None).await
    }

    /// Calls `GET /api/automations` with optional `projectId` and `botId` query filters.
    pub async fn list_automations_filtered(
        &self,
        project_id: Option<&str>,
        bot_id: Option<&str>,
    ) -> Result<Vec<AutomationItemRecord>, DeskError> {
        let mut url = self.config().http_url("api/automations")?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("projectId", pid);
            }
            if let Some(bid) = bot_id.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("botId", bid);
            }
        }
        let envelope: AutomationsListEnvelope = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        Ok(envelope.automations)
    }

    /// Calls `POST /api/automations/:id/run` to run a project automation manually.
    pub async fn run_automation(&self, automation_id: &str) -> Result<Value, DeskError> {
        let trimmed = automation_id.trim();
        if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
            return Err(DeskError::InvalidConfig(
                "automation_id must not be empty or relative".to_string(),
            ));
        }
        let encoded = percent_encode_path_segment(trimmed);
        let url = self
            .config()
            .http_url(&format!("api/automations/{encoded}/run"))?;
        let body = json!({});
        self.bots_send_json(Method::POST, url, Some(&body)).await
    }

    /// Calls `GET /api/automations/upcoming` to inspect next scheduled runs.
    pub async fn list_upcoming_automations(&self) -> Result<Value, DeskError> {
        let url = self.config().http_url("api/automations/upcoming")?;
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::config::DeskConfig;

    use super::*;

    #[tokio::test]
    async fn list_automations_filtered_passes_bot_id_query_param() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(req.starts_with("GET /api/automations?projectId=proj-1&botId=bot-9 HTTP/1.1"));
            let body = json!({ "automations": [] }).to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).await.unwrap();
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();
        let items = client
            .list_automations_filtered(Some("proj-1"), Some("bot-9"))
            .await
            .unwrap();
        assert!(items.is_empty());
        server.await.unwrap();
    }

    #[test]
    fn canonical_event_and_filter_fields_match_server_contract() {
        assert_eq!(AUTOMATION_EVENT_KINDS.len(), 11);
        assert!(AUTOMATION_EVENT_KINDS.contains(&"pr.checks_failed"));
        assert!(AUTOMATION_EVENT_KINDS.contains(&"session.finished"));
        assert!(AUTOMATION_EVENT_KINDS.contains(&"issue.opened"));
        assert_eq!(
            canonical_automation_event_name("github.issue.opened"),
            "issue.opened"
        );
        assert_eq!(
            canonical_automation_event_name("  pr.merged  "),
            "pr.merged"
        );
        assert_eq!(event_filter_fields("issue.opened"), &["labels", "authors"]);
        assert_eq!(
            event_filter_fields("pr.checks_failed"),
            &["branches", "authors", "labels"]
        );
        assert!(event_filter_fields("session.finished").is_empty());
    }

    #[test]
    fn event_filter_round_trip_preserves_unknown_keys_and_drops_empty_filter() {
        let base = json!({
            "type": "event",
            "event": "pr.checks_failed",
            "futureTrigger": true,
            "filter": {
                "branches": ["main", "release"],
                "labels": ["ci"],
                "customKey": ["keep"]
            }
        });
        let parsed = AutomationEventFilter::from_trigger_value(&base);
        assert_eq!(parsed.branches, vec!["main", "release"]);
        assert_eq!(parsed.labels, vec!["ci"]);
        assert!(parsed.authors.is_empty());
        assert_eq!(parsed.active_count("pr.checks_failed"), 2);

        let cleared = AutomationEventFilter::default();
        let next = cleared.apply_to_trigger(&base, "pr.checks_failed");
        assert_eq!(next["futureTrigger"], json!(true));
        assert_eq!(next["filter"]["customKey"], json!(["keep"]));
        assert!(next["filter"].get("branches").is_none());
        assert!(next["filter"].get("labels").is_none());

        let bare = json!({ "type": "event", "event": "issue.opened" });
        let without_filter = cleared.apply_to_trigger(&bare, "issue.opened");
        assert!(without_filter.get("filter").is_none());

        let switched_issue = parsed.apply_to_trigger(&base, "issue.opened");
        assert!(switched_issue["filter"].get("branches").is_none());
        assert_eq!(switched_issue["filter"]["labels"], json!(["ci"]));
        assert_eq!(switched_issue["filter"]["customKey"], json!(["keep"]));

        let switched_session = parsed.apply_to_trigger(&base, "session.finished");
        assert!(switched_session["filter"].get("branches").is_none());
        assert!(switched_session["filter"].get("labels").is_none());
        assert!(switched_session["filter"].get("authors").is_none());
        assert_eq!(switched_session["filter"]["customKey"], json!(["keep"]));
    }

    #[test]
    fn triage_policy_and_guards_round_trip_and_validate() {
        let action = json!({
            "type": "triage",
            "instructions": "check",
            "policy": {
                "comment": false,
                "autoStart": true,
                "labels": { "ready": ["go"] }
            }
        });
        let policy = AutomationTriagePolicy::from_action_value(&action);
        assert!(!policy.comment);
        assert!(!policy.close_rejected);
        assert!(policy.auto_start);

        let mut obj = action.as_object().cloned().unwrap();
        AutomationTriagePolicy {
            comment: true,
            close_rejected: true,
            auto_start: false,
        }
        .apply_to_policy_object(&mut obj);
        assert_eq!(obj["policy"]["labels"]["ready"], json!(["go"]));
        assert_eq!(obj["policy"]["comment"], json!(true));
        assert_eq!(obj["policy"]["closeRejected"], json!(true));
        assert_eq!(obj["policy"]["autoStart"], json!(false));

        let guards_val = json!({
            "overlapPolicy": "queue",
            "maxConcurrent": 2,
            "maxPerDay": 10,
            "quietHours": { "start": "22:00", "end": "07:00", "timezone": "UTC" },
            "catchUpMissed": true,
            "futureGuard": 42
        });
        let guards = AutomationGuardsConfig::from_value(&guards_val);
        assert!(guards.validate().is_ok());
        assert_eq!(guards.overlap_policy, "queue");
        assert_eq!(guards.max_concurrent, Some(2));
        assert_eq!(guards.max_per_day, Some(10));
        assert!(guards.catch_up_missed);

        let applied = guards.apply_to_value(&guards_val, true);
        assert_eq!(applied["futureGuard"], json!(42));
        assert_eq!(applied["quietHours"]["timezone"], json!("UTC"));

        let mut bad = guards.clone();
        bad.max_concurrent = Some(0);
        assert!(bad.validate().is_err());
        bad.max_concurrent = Some(1);
        bad.max_per_day = Some(0);
        assert!(bad.validate().is_err());
        bad.max_per_day = Some(1);
        bad.quiet_hours = Some(AutomationQuietHours {
            start: "25:00".to_string(),
            end: "07:00".to_string(),
            timezone: None,
        });
        assert!(bad.validate().is_err());

        let cleared_mc = AutomationGuardsConfig {
            max_concurrent: None,
            quiet_hours: Some(AutomationQuietHours {
                start: "23:00".to_string(),
                end: "06:00".to_string(),
                timezone: Some("UTC".to_string()),
            }),
            ..guards.clone()
        };
        let with_nested = json!({
            "overlapPolicy": "queue",
            "maxConcurrent": 2,
            "quietHours": { "start": "22:00", "end": "07:00", "timezone": "UTC", "futureQuiet": true }
        });
        let updated = cleared_mc.apply_to_value(&with_nested, true);
        assert!(updated.get("maxConcurrent").is_none());
        assert_eq!(updated["quietHours"]["futureQuiet"], json!(true));
        assert_eq!(updated["quietHours"]["start"], json!("23:00"));

        let legacy_zero_day = AutomationGuardsConfig {
            overlap_policy: "queue".to_string(),
            max_per_day: Some(0),
            ..Default::default()
        };
        assert!(legacy_zero_day.validate_for_scope(false).is_ok());
        assert!(legacy_zero_day.validate_for_scope(true).is_err());
    }
}
