use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use af_desk_db::write_usage::RecoveredUsage;
use af_desk_db::{ThreadOrigin, ThreadTotal, TokenCells};
use chrono::{DateTime, Utc};
use serde_json::Value;

use super::live_progress::{NormalizedProgressEvent, SubagentState};
use crate::cli_turn_types::{CliUsageSnapshot, TeamCells, UsagePrecision};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MemberUsage {
    #[default]
    Unread,
    Read(TokenCells),
}

#[derive(Debug, Clone, Copy)]
pub enum TeamShare {
    InLeaderResult,
    AddedToLeader,
    OwnThreads {
        total: fn(record: &Value) -> Option<TokenCells>,
        origin: fn(thread: &str, turn_started_at: DateTime<Utc>) -> ThreadOrigin,
    },
}

#[derive(Debug, Clone)]
pub struct CutTurn {
    pub root: PathBuf,
    pub lead: String,
    pub started_at: DateTime<Utc>,
    pub mates: Vec<String>,
}

pub type RecoverCutTurn = fn(turn: &CutTurn) -> Option<RecoveredUsage>;

#[derive(Debug, Clone, Copy)]
struct Spent {
    cells: TokenCells,
    precision: UsagePrecision,
}

#[derive(Debug, Clone, Default)]
pub struct TeamUsage {
    members: BTreeMap<String, Spent>,
}

pub type TeamUsageSink = Arc<Mutex<TeamUsage>>;

pub fn read_sink<T: Clone>(sink: &Mutex<T>) -> T {
    sink.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

impl TeamUsage {
    pub fn absorb(&mut self, event: &NormalizedProgressEvent) {
        let NormalizedProgressEvent::Subagent {
            child_id,
            status,
            member,
            ..
        } = event
        else {
            return;
        };
        let before = self
            .members
            .get(child_id)
            .map_or_else(TokenCells::default, |spent| spent.cells);
        let (cells, precision) = match member.usage {
            MemberUsage::Read(cells) if *status != SubagentState::Unconfirmed => {
                (before.max_each(cells), UsagePrecision::Exact)
            }
            MemberUsage::Read(cells) => (before.max_each(cells), UsagePrecision::Approximate),
            MemberUsage::Unread => (before, UsagePrecision::Approximate),
        };
        self.members
            .insert(child_id.clone(), Spent { cells, precision });
    }

    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    fn sum(&self) -> TokenCells {
        self.members
            .values()
            .fold(TokenCells::default(), |sum, spent| sum.plus(spent.cells))
    }

    fn precision(&self) -> UsagePrecision {
        self.members
            .values()
            .fold(UsagePrecision::Exact, |all, spent| all.and(spent.precision))
    }

    pub fn join_finished(
        &self,
        share: TeamShare,
        turn_started_at: DateTime<Utc>,
        leader: &mut CliUsageSnapshot,
    ) {
        if self.members.is_empty() {
            return;
        }
        leader.team = match share {
            TeamShare::InLeaderResult => return,
            TeamShare::AddedToLeader => TeamCells::Added(self.sum()),
            TeamShare::OwnThreads { origin, .. } => TeamCells::Threads(
                self.members
                    .iter()
                    .filter(|(_, spent)| spent.cells.total() > 0)
                    .map(|(thread, spent)| ThreadTotal {
                        thread_id: thread.clone(),
                        origin: origin(thread, turn_started_at),
                        total: spent.cells,
                    })
                    .collect(),
            ),
        };
        leader.precision = leader.precision.and(self.precision());
    }

    pub fn join_unfinished(
        &self,
        share: TeamShare,
        turn_started_at: DateTime<Utc>,
        leader: &mut CliUsageSnapshot,
    ) {
        if !matches!(share, TeamShare::InLeaderResult) {
            self.join_finished(share, turn_started_at, leader);
            return;
        }
        let in_stream = leader.cells_seen_in_stream();
        let apart = leader.leader_cells_in_stream().plus(self.sum());
        let spent = if apart.total() > in_stream.total() {
            apart
        } else {
            in_stream
        };
        if spent != leader.cells() {
            leader.set_cells(spent);
        }
    }
}
