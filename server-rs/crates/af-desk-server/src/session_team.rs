use af_desk_db::session_team::{
    TeamReading, TeamScope, TeamState, TeamUsagePrecision, Teammate, TeammateState,
};
use af_desk_db::{DbError, DeskDb};
use serde_json::{Value, json};

use crate::mcp_schema_compat::is_class_b_off;
use crate::providers::SupportedProvider;

pub const TEAM_LIMIT_TOKENS: i64 = 1_000_000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum TeamSight {
    #[default]
    NotApplicable,
    Unobservable,
    Observed(Box<TeamReading>),
}

pub fn observe_team(
    db: &DeskDb,
    session_id: &str,
    provider: &str,
    scope: TeamScope,
) -> Result<TeamSight, DbError> {
    let reads_teammates = !is_class_b_off()
        && SupportedProvider::from_id(provider)
            .is_ok_and(|provider| provider.live_subagent_stream_support().is_supported());
    if !reads_teammates {
        return Ok(TeamSight::Unobservable);
    }
    Ok(TeamSight::Observed(Box::new(
        db.read_session_team(session_id, scope)?,
    )))
}

impl TeamSight {
    fn reading(&self) -> Option<&TeamReading> {
        match self {
            Self::Observed(reading) => Some(reading),
            Self::NotApplicable | Self::Unobservable => None,
        }
    }

    pub fn state(&self) -> Option<TeamState> {
        self.reading()?.team.state
    }

    pub fn is_live(&self) -> bool {
        matches!(
            self.state(),
            Some(TeamState::Running | TeamState::Stopping(_))
        )
    }

    pub fn children_json(&self) -> Value {
        self.reading()
            .map_or(Value::Null, |reading| json!(reading.team.counts()))
    }

    pub fn team_json(&self) -> Value {
        let (Some(reading), Some(state)) = (self.reading(), self.state()) else {
            return Value::Null;
        };
        json!({
            "state": state.as_str(),
            "stopReason": state.stop_reason(),
            "usedTokens": reading.usage.used_tokens,
            "limitTokens": TEAM_LIMIT_TOKENS,
            "usageComplete": reading.usage.precision == TeamUsagePrecision::Exact,
        })
    }

    pub fn members_json(&self) -> Value {
        let members = self
            .reading()
            .map(|reading| reading.team.members.as_slice())
            .unwrap_or_default();
        members
            .iter()
            .map(|member| member_json(member, members))
            .collect()
    }

    pub fn line(&self) -> Option<String> {
        let state = self.state()?;
        let counts = self.reading()?.team.counts();
        let seen: Vec<String> = [
            ("running", counts.running),
            ("waiting", counts.waiting),
            ("blocked", counts.blocked),
            ("done", counts.done),
            ("failed", counts.failed),
            ("cancelled", counts.cancelled),
            ("unconfirmed", counts.unconfirmed),
        ]
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .map(|(name, count)| format!("{name} {count}"))
        .collect();
        if seen.is_empty() {
            return None;
        }
        Some(format!(
            "team={} teammates=\"{}\"",
            state.as_str(),
            seen.join(", ")
        ))
    }
}

fn member_json(member: &Teammate, members: &[Teammate]) -> Value {
    let parent_id = members
        .iter()
        .map(|other| &other.child_thread_id)
        .find(|id| **id == member.parent_thread_id);
    let waiting = match member.state {
        TeammateState::Waiting(wait) => Some(wait.as_str()),
        _ => None,
    };
    json!({
        "id": member.child_thread_id,
        "parentId": parent_id,
        "title": member.title,
        "role": member.role,
        "model": member.model,
        "status": member.state.status(),
        "waiting": waiting,
        "unconfirmed": member.state == TeammateState::Unconfirmed,
        "summary": member.summary,
        "totalTokens": member.total_tokens,
        "startedAt": member.started_at,
        "endedAt": member.ended_at,
    })
}
