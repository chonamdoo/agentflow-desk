use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use af_desk_db::write_usage::RecoveredUsage;
use af_desk_db::{ThreadOrigin, ThreadTotal, TokenCells};
use chrono::{DateTime, Duration, Local, TimeZone, Utc};
use serde_json::Value;

use super::team_records::{
    RecordDigest, RecordError, RecordSummary, RecordedEnd, TeamRecordSpec, TeamSpec,
    read_whole_record, recorded_at,
};
use super::team_usage::{CutTurn, TeamShare};

pub const UNSHIP_TRIGGER: &str = "Remove codex_team.rs and its TeamSpec in the codex descriptor once Codex turns run on app-server and its thread notifications carry each teammate's name, model, end state, tokens and last message (ADR-0041 §7.4). After removal the behavior must equal AFDESK_B_OFF=1.";

pub const TEAM: TeamSpec = TeamSpec {
    work_session_control: true,
    command: None,
    per_turn_private_dir: false,
    read_only_file_hint: None,
    records: Some(TeamRecordSpec {
        locate,
        digest: || Box::new(CodexTeammate::default()),
        share: TeamShare::OwnThreads {
            total: thread_total,
            origin: thread_origin,
        },
        recover: Some(recover),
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

pub(super) fn cells(usage: &Value) -> Option<TokenCells> {
    let count = |key: &str, wire: &str| {
        usage[key]
            .as_i64()
            .or_else(|| usage[wire].as_i64())
            .map(|tokens| tokens.max(0))
    };
    let cached = count("cached_input_tokens", "cachedInputTokens").unwrap_or(0);
    Some(TokenCells {
        input_tokens: count("input_tokens", "inputTokens")?
            .saturating_sub(cached)
            .max(0),
        output_tokens: count("output_tokens", "outputTokens")?,
        cache_read_tokens: cached,
        cache_write_tokens: count("cache_write_input_tokens", "cacheWriteInputTokens").unwrap_or(0),
        cache_write_1h_tokens: 0,
        reasoning_tokens: count("reasoning_output_tokens", "reasoningOutputTokens").unwrap_or(0),
    })
}

fn thread_total(record: &Value) -> Option<TokenCells> {
    let payload = &record["payload"];
    (record["type"] == "event_msg" && payload["type"] == "token_count")
        .then(|| cells(&payload["info"]["total_token_usage"]))
        .flatten()
}

fn thread_origin(thread: &str, turn_started_at: DateTime<Utc>) -> ThreadOrigin {
    let started = uuid::Uuid::parse_str(thread)
        .ok()
        .and_then(|id| id.get_timestamp())
        .and_then(|at| i64::try_from(at.to_unix().0).ok());
    if started.is_some_and(|secs| secs < turn_started_at.timestamp()) {
        ThreadOrigin::Resumed
    } else {
        ThreadOrigin::Started
    }
}

#[derive(Default)]
struct CutThread {
    total: Option<TokenCells>,
    roots: HashSet<String>,
    turns: BTreeMap<(String, String), TokenCells>,
}

impl CutThread {
    fn read(turn: &CutTurn, thread: &str) -> Result<Self, RecordError> {
        let path = locate(&turn.root, None, thread).ok_or(RecordError::Missing)?;
        let mut read = Self::default();
        read_whole_record(&turn.root, &path, |record| {
            if recorded_at(record).is_some_and(|at| at >= turn.started_at) {
                read.absorb(record);
            }
        })?;
        Ok(read)
    }

    fn absorb(&mut self, record: &Value) {
        let payload = &record["payload"];
        if let Some(total) = thread_total(record) {
            self.total = Some(total);
        } else if record["type"] == "token_usage_record"
            && let (Some(root), Some(turn), Some(spent)) = (
                payload["root_turn_id"].as_str(),
                payload["turn_id"].as_str(),
                cells(&payload["turn_token_usage"]),
            )
        {
            self.roots.insert(root.to_string());
            self.turns
                .insert((root.to_string(), turn.to_string()), spent);
        }
    }

    fn spent_under(&self, roots: &HashSet<String>) -> Option<TokenCells> {
        if self.turns.is_empty() && self.total.is_none() {
            return Some(TokenCells::default());
        }
        let mut own = self
            .turns
            .iter()
            .filter(|((root, _), _)| roots.contains(root))
            .map(|(_, spent)| *spent)
            .peekable();
        own.peek()?;
        Some(own.fold(TokenCells::default(), TokenCells::plus))
    }
}

fn recover(turn: &CutTurn) -> Option<RecoveredUsage> {
    let leader = CutThread::read(turn, &turn.lead).ok()?;
    let mates: Vec<Option<CutThread>> = turn
        .mates
        .iter()
        .map(|thread| CutThread::read(turn, thread).ok())
        .collect();
    let whole = leader.spent_under(&leader.roots).and_then(|lead| {
        mates.iter().try_fold(lead, |sum, mate| {
            Some(sum.plus(mate.as_ref()?.spent_under(&leader.roots)?))
        })
    });
    let threads = std::iter::once(&turn.lead).chain(&turn.mates);
    let totals = threads
        .zip(std::iter::once(Some(&leader)).chain(mates.iter().map(Option::as_ref)))
        .filter_map(|(thread, read)| {
            Some(ThreadTotal {
                thread_id: thread.clone(),
                origin: thread_origin(thread, turn.started_at),
                total: read?.total?,
            })
        })
        .collect();
    Some(RecoveredUsage::Threads {
        totals,
        turn: whole,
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
                self.found.usage = thread_total(record).or(self.found.usage);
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
