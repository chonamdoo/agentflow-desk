use std::path::{Path, PathBuf};

use serde_json::Value;

use super::claude_team::answer_text;
use super::team_records::{
    RecordDigest, RecordSummary, TeamRecordSpec, TeamSpec, child_dirs, is_record_id,
};
use super::team_usage::TeamShare;

pub const UNSHIP_TRIGGER: &str = "Remove grok_team.rs and its TeamSpec in the grok descriptor once Grok reports teammate usage while a teammate runs and serves the full teammate answer over ACP (ADR-0041 §7.4). After removal the behavior must equal AFDESK_B_OFF=1.";

pub const TEAM: TeamSpec = TeamSpec {
    work_session_control: false,
    command: None,
    per_turn_private_dir: false,
    read_only_file_hint: None,
    records: Some(TeamRecordSpec {
        locate,
        digest: || Box::new(GrokTeammate::default()),
        share: TeamShare::InLeaderResult,
        recover: None,
    }),
};

fn locate(root: &Path, lead: Option<&str>, member: &str) -> Option<PathBuf> {
    let lead = lead.filter(|id| is_record_id(id))?;
    child_dirs(&root.join("agent-host").join("projects"))
        .into_iter()
        .map(|project| {
            project
                .join("agent-transcripts")
                .join(lead)
                .join("subagents")
                .join(format!("{member}.jsonl"))
        })
        .find(|path| path.is_file())
}

#[derive(Default)]
struct GrokTeammate {
    found: RecordSummary,
}

impl RecordDigest for GrokTeammate {
    fn absorb(&mut self, record: &Value) {
        if record["role"] == "assistant" {
            self.found.text = answer_text(record).or(self.found.text.take());
        }
    }

    fn start_turn(&mut self) {
        self.found.text = None;
    }

    fn summary(&self) -> RecordSummary {
        self.found.clone()
    }
}
