use std::collections::HashMap;
use std::path::{Path, PathBuf};

use af_desk_db::TokenCells;
use af_desk_db::write_usage::RecoveredUsage;
use serde_json::Value;

use super::live_progress::CLAUDE_HAND_BACK_TOOL;
use super::team_records::{
    RecordDigest, RecordSummary, TeamRecordSpec, TeamSpec, child_dirs, is_record_id,
    read_whole_record, recorded_at,
};
use super::team_usage::{CutTurn, TeamShare};

pub const UNSHIP_TRIGGER: &str = "Remove claude_team.rs and its TeamSpec in the claude descriptor once the stream's last totals and teammate results fill the card by themselves (ADR-0041 §7.4). After removal the behavior must equal AFDESK_B_OFF=1.";

pub const TEAM: TeamSpec = TeamSpec {
    work_session_control: false,
    command: None,
    per_turn_private_dir: false,
    read_only_file_hint: None,
    records: Some(TeamRecordSpec {
        locate,
        digest: || Box::new(ClaudeTeammate::default()),
        share: TeamShare::InLeaderResult,
        recover: Some(recover),
    }),
};

fn locate(root: &Path, lead: Option<&str>, member: &str) -> Option<PathBuf> {
    let lead = lead.filter(|id| is_record_id(id))?;
    let file = format!("agent-{member}.jsonl");
    child_dirs(&root.join("projects"))
        .into_iter()
        .map(|project| project.join(lead).join("subagents"))
        .find_map(|team| {
            std::iter::once(team.clone())
                .chain(child_dirs(&team.join("workflows")))
                .map(|dir| dir.join(&file))
                .find(|path| path.is_file())
        })
}

pub(super) fn answer_text(record: &Value) -> Option<String> {
    let blocks = record["message"]["content"].as_array()?;
    let texts: Vec<&str> = blocks
        .iter()
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str())
        .filter(|text| !text.trim().is_empty())
        .collect();
    (!texts.is_empty()).then(|| texts.join("\n"))
}

fn message_usage(record: &Value) -> Option<(&str, TokenCells)> {
    let message = &record["message"];
    let usage = message["usage"].as_object()?;
    let count = |key: &str| usage.get(key).and_then(Value::as_i64).unwrap_or(0).max(0);
    Some((
        message["id"].as_str()?,
        TokenCells {
            input_tokens: count("input_tokens"),
            output_tokens: count("output_tokens"),
            cache_read_tokens: count("cache_read_input_tokens"),
            cache_write_tokens: count("cache_creation_input_tokens"),
            cache_write_1h_tokens: message["usage"]["cache_creation"]["ephemeral_1h_input_tokens"]
                .as_i64()
                .unwrap_or(0),
            reasoning_tokens: 0,
        },
    ))
}

fn sum(spent: &HashMap<String, TokenCells>) -> TokenCells {
    spent
        .values()
        .fold(TokenCells::default(), |all, one| all.plus(*one))
}

fn recover(turn: &CutTurn) -> Option<RecoveredUsage> {
    let lead = Some(turn.lead.as_str()).filter(|id| is_record_id(id))?;
    let mut spent = HashMap::new();
    for project in child_dirs(&turn.root.join("projects")) {
        let team = project.join(lead).join("subagents");
        let teammates = std::iter::once(team.clone())
            .chain(child_dirs(&team.join("workflows")))
            .flat_map(|dir| std::fs::read_dir(dir).into_iter().flatten().flatten())
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("agent-") && name.ends_with(".jsonl"))
            });
        for path in std::iter::once(project.join(format!("{lead}.jsonl"))).chain(teammates) {
            let _ = read_whole_record(&turn.root, &path, |record| {
                if record["type"] == "assistant"
                    && recorded_at(record).is_some_and(|at| at >= turn.started_at)
                    && let Some((id, cells)) = message_usage(record)
                {
                    let seen: &mut TokenCells = spent.entry(id.to_string()).or_default();
                    *seen = seen.max_each(cells);
                }
            });
        }
    }
    (!spent.is_empty()).then(|| RecoveredUsage::AtLeast(sum(&spent)))
}

#[derive(Default)]
struct ClaudeTeammate {
    spent: HashMap<String, TokenCells>,
    found: RecordSummary,
}

impl RecordDigest for ClaudeTeammate {
    fn absorb(&mut self, record: &Value) {
        if record["type"] != "assistant" {
            return;
        }
        let message = &record["message"];
        let delivered = message["content"].as_array().and_then(|blocks| {
            blocks
                .iter()
                .rev()
                .find_map(|block| match block["name"].as_str()? {
                    "StructuredOutput" => Some(block["input"].to_string()),
                    CLAUDE_HAND_BACK_TOOL => block["input"]["message"].as_str().map(str::to_string),
                    _ => None,
                })
        });
        self.found.text = delivered
            .or_else(|| answer_text(record))
            .or(self.found.text.take());
        self.found.model = message["model"]
            .as_str()
            .filter(|model| !model.starts_with('<'))
            .map(str::to_string)
            .or(self.found.model.take());
        if let Some((id, cells)) = message_usage(record) {
            let seen = self.spent.entry(id.to_string()).or_default();
            *seen = seen.max_each(cells);
            let spent = sum(&self.spent);
            self.found.tokens = u64::try_from(spent.total()).ok();
            self.found.usage = Some(spent);
        }
    }

    fn start_turn(&mut self) {
        self.spent.clear();
        self.found.tokens = None;
        self.found.usage = None;
        self.found.text = None;
    }

    fn summary(&self) -> RecordSummary {
        self.found.clone()
    }
}
