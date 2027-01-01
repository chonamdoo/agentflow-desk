use std::collections::HashSet;
use std::path::{Path, PathBuf};

use chrono::{Duration, Local, TimeZone};
use serde_json::Value;

use super::team_records::{RecordDigest, RecordSummary, RecordedEnd, TeamRecordSpec, TeamSpec};

pub const UNSHIP_TRIGGER: &str = "Remove codex_team.rs and its TeamSpec in the codex descriptor once Codex turns run on app-server and its thread notifications carry each teammate's name, model, end state, tokens and last message (ADR-0041 §7.4). After removal the behavior must equal AFDESK_B_OFF=1.";

pub const TEAM: TeamSpec = TeamSpec {
    command: None,
    records: Some(TeamRecordSpec {
        locate,
        digest: || Box::new(CodexTeammate::default()),
    }),
};

fn locate(root: &Path, _lead: Option<&str>, member: &str) -> Option<PathBuf> {
    let started = uuid::Uuid::parse_str(member).ok()?.get_timestamp()?;
    let (secs, _) = started.to_unix();
    let day = Local.timestamp_opt(i64::try_from(secs).ok()?, 0).single()?;
    let suffix = format!("-{member}.jsonl");
    [0, -1, 1].into_iter().find_map(|offset| {
        let dir = root.join("sessions").join(
            (day + Duration::days(offset))
                .format("%Y/%m/%d")
                .to_string(),
        );
        std::fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            (name.starts_with("rollout-") && name.ends_with(&suffix)).then(|| entry.path())
        })
    })
}

#[derive(Default)]
struct CodexTeammate {
    own_turns: HashSet<String>,
    found: RecordSummary,
    saw_header: bool,
    spent: u64,
    spent_before: u64,
}

impl CodexTeammate {
    fn is_own_turn(&self, payload: &Value) -> bool {
        payload["turn_id"]
            .as_str()
            .is_some_and(|turn| self.own_turns.contains(turn))
    }
}

impl RecordDigest for CodexTeammate {
    fn absorb(&mut self, record: &Value) {
        let payload = &record["payload"];
        let text = |key: &str| {
            payload[key]
                .as_str()
                .filter(|text| !text.trim().is_empty())
                .map(str::to_string)
        };
        match (record["type"].as_str(), payload["type"].as_str()) {
            (Some("session_meta"), _) if !self.saw_header => {
                self.saw_header = true;
                self.found.name = text("agent_path")
                    .and_then(|path| path.rsplit('/').next().map(str::to_string))
                    .filter(|name| !name.is_empty())
                    .or_else(|| text("agent_nickname"));
                self.found.role = payload
                    .pointer("/source/subagent/thread_spawn/agent_role")
                    .and_then(Value::as_str)
                    .map(str::to_string);
            }
            (Some("turn_context"), _) if self.is_own_turn(payload) => {
                self.found.model = text("model").or(self.found.model.take());
            }
            (Some("event_msg"), Some("task_started"))
                if payload["turn_attribution"]["parent_turn_id"].is_string() =>
            {
                self.own_turns.extend(text("turn_id"));
                self.found.end = RecordedEnd::Running;
            }
            (Some("event_msg"), Some("task_complete")) if self.is_own_turn(payload) => {
                self.found.end = RecordedEnd::Finished;
                self.found.text = text("last_agent_message").or(self.found.text.take());
                let spent = payload["duration_ms"].as_u64();
                self.found.duration_ms = match (self.found.duration_ms, spent) {
                    (Some(before), Some(now)) => Some(before + now),
                    (before, now) => now.or(before),
                };
            }
            (Some("event_msg"), Some("turn_aborted")) if self.is_own_turn(payload) => {
                self.found.end = RecordedEnd::Interrupted;
            }
            (Some("event_msg"), Some("token_count")) if !self.own_turns.is_empty() => {
                if let Some(spent) = payload
                    .pointer("/info/total_token_usage/total_tokens")
                    .and_then(Value::as_u64)
                {
                    self.spent = spent;
                    self.found.tokens = Some(spent.saturating_sub(self.spent_before));
                }
            }
            _ => {}
        }
    }

    fn start_turn(&mut self) {
        self.spent_before = self.spent;
        self.found.tokens = None;
        self.found.duration_ms = None;
        self.found.text = None;
        if self.found.end != RecordedEnd::Running {
            self.found.end = RecordedEnd::NotSeen;
        }
    }

    fn summary(&self) -> RecordSummary {
        self.found.clone()
    }
}
