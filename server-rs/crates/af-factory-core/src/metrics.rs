use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::events::{CiStatus, ItemEvent};
use crate::state::Timestamp;

pub const REVERT_WINDOW_SECONDS: i64 = 14 * 86_400;
pub const MIN_SHA_PREFIX_LEN: usize = 12;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventRecord {
    pub item_id: String,
    pub seq: u64,
    pub event: ItemEvent,
    pub at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergedCommit {
    pub item_id: String,
    pub merge_sha: String,
    pub merged_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevertCommit {
    pub reverted_sha: String,
    pub reverted_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ItemCostRecord {
    pub item_id: String,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MetricsExtras {
    pub resolved_inbox_items: u64,
    pub revise_rounds: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FactoryMetrics {
    pub total_items: u64,
    pub attempted_count: u64,
    pub merged_count: u64,
    pub reverted_within_14d_count: u64,
    pub revert_rate_14d: Option<f64>,
    pub ready_count: u64,
    pub first_try_ready_count: u64,
    pub first_try_pass_rate: Option<f64>,
    pub human_interventions: u64,
    #[serde(default)]
    pub resolved_inbox_items: u64,
    pub intake_to_ready_seconds: Vec<u64>,
    pub median_intake_to_ready_seconds: Option<u64>,
    pub total_reviewable_lines: u64,
    pub total_reviewable_files: u64,
    pub total_cost_usd: f64,
    #[serde(default)]
    pub revise_rounds: Option<u64>,
}

pub fn shas_match(left: &str, right: &str) -> bool {
    let a = left.trim().to_ascii_lowercase();
    let b = right.trim().to_ascii_lowercase();
    if a.len() < MIN_SHA_PREFIX_LEN || b.len() < MIN_SHA_PREFIX_LEN {
        return false;
    }
    if !a.chars().all(|c| c.is_ascii_hexdigit()) || !b.chars().all(|c| c.is_ascii_hexdigit()) {
        return false;
    }
    a == b || a.starts_with(&b) || b.starts_with(&a)
}

pub fn parse_reverted_shas_from_commit_message(message: &str) -> Vec<String> {
    const PREFIX: &str = "This reverts commit ";
    let mut out = Vec::new();
    for line in message.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix(PREFIX) else {
            continue;
        };
        let token = rest
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_end_matches(['.', ',']);
        if token.len() >= 7 && token.chars().all(|c| c.is_ascii_hexdigit()) {
            let normalized = token.to_ascii_lowercase();
            if !out.contains(&normalized) {
                out.push(normalized);
            }
        }
    }
    out
}

pub fn parse_reverted_sha_from_commit_message(message: &str) -> Option<String> {
    parse_reverted_shas_from_commit_message(message)
        .into_iter()
        .next()
}

pub fn compute_metrics(
    events: &[EventRecord],
    merged: &[MergedCommit],
    reverts: &[RevertCommit],
    costs: &[ItemCostRecord],
) -> FactoryMetrics {
    compute_metrics_with_extras(events, merged, reverts, costs, MetricsExtras::default())
}

pub fn compute_metrics_with_extras(
    events: &[EventRecord],
    merged: &[MergedCommit],
    reverts: &[RevertCommit],
    costs: &[ItemCostRecord],
    extras: MetricsExtras,
) -> FactoryMetrics {
    let mut seen_items: BTreeSet<&str> = BTreeSet::new();
    let mut attempted_items: BTreeSet<&str> = BTreeSet::new();
    let mut intake_at: BTreeMap<&str, Timestamp> = BTreeMap::new();
    let mut ready_at: BTreeMap<&str, Timestamp> = BTreeMap::new();
    let mut retried_items: BTreeSet<&str> = BTreeSet::new();
    let mut latest_gate_size: BTreeMap<&str, (u32, u32)> = BTreeMap::new();
    let mut human_interventions = 0u64;

    let mut ordered: Vec<&EventRecord> = events.iter().collect();
    ordered.sort_by_key(|rec| (rec.item_id.as_str(), rec.seq, rec.at));

    for rec in ordered {
        let id = rec.item_id.as_str();
        seen_items.insert(id);
        match &rec.event {
            ItemEvent::IssueSeen { .. } => {
                intake_at.entry(id).or_insert(rec.at);
            }
            ItemEvent::Admitted { .. } => {
                intake_at.entry(id).or_insert(rec.at);
                human_interventions = human_interventions.saturating_add(1);
            }
            ItemEvent::Retry { .. } => {
                attempted_items.insert(id);
                retried_items.insert(id);
                human_interventions = human_interventions.saturating_add(1);
            }
            ItemEvent::Resume => {
                human_interventions = human_interventions.saturating_add(1);
            }
            ItemEvent::GatesEvaluated { report, .. } => {
                attempted_items.insert(id);
                latest_gate_size.insert(id, (report.reviewable_lines, report.reviewable_files));
            }
            ItemEvent::CiObserved {
                status: CiStatus::Green | CiStatus::NoneAfterGrace,
            } => {
                attempted_items.insert(id);
                ready_at.entry(id).or_insert(rec.at);
            }
            ItemEvent::StartInitiated
            | ItemEvent::StartAccepted { .. }
            | ItemEvent::StartRefused { .. }
            | ItemEvent::RunObserved { .. }
            | ItemEvent::RunDone { .. }
            | ItemEvent::RunEnded { .. }
            | ItemEvent::Published { .. }
            | ItemEvent::PublishFailed
            | ItemEvent::CiObserved { .. }
            | ItemEvent::HeadMoved { .. }
            | ItemEvent::MergedObserved { .. }
            | ItemEvent::ItemBudgetExceeded { .. }
            | ItemEvent::KillSwitchAborted { .. }
            | ItemEvent::ReviseRequested { .. }
            | ItemEvent::ReviewEscalated { .. } => {
                attempted_items.insert(id);
            }
            _ => {}
        }
    }

    let mut reverted_within_14d_count = 0u64;
    for commit in merged {
        seen_items.insert(commit.item_id.as_str());
        let was_reverted = reverts.iter().any(|rev| {
            let delta = rev.reverted_at.saturating_sub(commit.merged_at);
            shas_match(&commit.merge_sha, &rev.reverted_sha)
                && (0..=REVERT_WINDOW_SECONDS).contains(&delta)
        });
        if was_reverted {
            reverted_within_14d_count = reverted_within_14d_count.saturating_add(1);
        }
    }

    let merged_count = u64::try_from(merged.len()).unwrap_or(u64::MAX);
    let revert_rate_14d = if merged_count == 0 {
        None
    } else {
        Some((reverted_within_14d_count as f64) / (merged_count as f64))
    };

    let attempted_count = u64::try_from(attempted_items.len()).unwrap_or(u64::MAX);
    let ready_count = u64::try_from(ready_at.len()).unwrap_or(u64::MAX);
    let first_try_ready_count = u64::try_from(
        ready_at
            .keys()
            .filter(|id| !retried_items.contains(*id))
            .count(),
    )
    .unwrap_or(u64::MAX);
    let first_try_pass_rate = if attempted_count == 0 {
        None
    } else {
        Some((first_try_ready_count as f64) / (attempted_count as f64))
    };

    let mut intake_to_ready_seconds: Vec<u64> = ready_at
        .iter()
        .filter_map(|(id, ready_ts)| {
            let start = intake_at.get(id)?;
            let delta = ready_ts.saturating_sub(*start);
            u64::try_from(delta).ok()
        })
        .collect();
    intake_to_ready_seconds.sort_unstable();
    let median_intake_to_ready_seconds = median_u64(&intake_to_ready_seconds);

    let mut total_reviewable_lines = 0u64;
    let mut total_reviewable_files = 0u64;
    for (lines, files) in latest_gate_size.values() {
        total_reviewable_lines = total_reviewable_lines.saturating_add(u64::from(*lines));
        total_reviewable_files = total_reviewable_files.saturating_add(u64::from(*files));
    }

    let mut total_cost_usd = 0.0f64;
    for record in costs {
        seen_items.insert(record.item_id.as_str());
        if record.cost_usd.is_finite() && record.cost_usd > 0.0 {
            total_cost_usd += record.cost_usd;
        }
    }

    let human_interventions = human_interventions.saturating_add(extras.resolved_inbox_items);

    FactoryMetrics {
        total_items: u64::try_from(seen_items.len()).unwrap_or(u64::MAX),
        attempted_count,
        merged_count,
        reverted_within_14d_count,
        revert_rate_14d,
        ready_count,
        first_try_ready_count,
        first_try_pass_rate,
        human_interventions,
        resolved_inbox_items: extras.resolved_inbox_items,
        intake_to_ready_seconds,
        median_intake_to_ready_seconds,
        total_reviewable_lines,
        total_reviewable_files,
        total_cost_usd,
        revise_rounds: extras.revise_rounds,
    }
}

fn median_u64(sorted: &[u64]) -> Option<u64> {
    if sorted.is_empty() {
        return None;
    }
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        Some(sorted[mid])
    } else {
        Some(
            (sorted[mid - 1] / 2)
                + (sorted[mid] / 2)
                + ((sorted[mid - 1] % 2 + sorted[mid] % 2) / 2),
        )
    }
}
