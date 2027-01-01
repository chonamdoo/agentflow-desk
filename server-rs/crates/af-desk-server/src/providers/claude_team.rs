use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::live_progress::CLAUDE_HAND_BACK_TOOL;
use super::team_records::{
    RecordDigest, RecordSummary, TeamRecordSpec, TeamSpec, child_dirs, is_record_id,
};

pub const UNSHIP_TRIGGER: &str = "Remove claude_team.rs and its TeamSpec in the claude descriptor once the stream's last totals and teammate results fill the card by themselves (ADR-0041 §7.4). After removal the behavior must equal AFDESK_B_OFF=1.";

pub const TEAM: TeamSpec = TeamSpec {
    command: None,
    records: Some(TeamRecordSpec {
        locate,
        digest: || Box::new(ClaudeTeammate::default()),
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

#[derive(Default)]
struct ClaudeTeammate {
    spent: HashMap<String, u64>,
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
        let usage = &message["usage"];
        if let Some(id) = message["id"].as_str()
            && usage.is_object()
        {
            let spent = [
                "input_tokens",
                "cache_creation_input_tokens",
                "cache_read_input_tokens",
                "output_tokens",
            ]
            .iter()
            .filter_map(|key| usage[*key].as_u64())
            .sum();
            self.spent.insert(id.to_string(), spent);
            self.found.tokens = Some(self.spent.values().sum());
        }
    }

    fn start_turn(&mut self) {
        self.spent.clear();
        self.found.tokens = None;
        self.found.text = None;
    }

    fn summary(&self) -> RecordSummary {
        self.found.clone()
    }
}
