use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::events::{CiStatus, ItemEvent};
use crate::state::Timestamp;

pub const REVERT_WINDOW_SECONDS: i64 = 14 * 86_400;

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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FactoryMetrics {
    pub total_items: u64,
    pub merged_count: u64,
    pub reverted_within_14d_count: u64,
    pub revert_rate_14d: Option<f64>,
    pub ready_count: u64,
    pub first_try_ready_count: u64,
    pub first_try_pass_rate: Option<f64>,
    pub human_interventions: u64,
    pub intake_to_ready_seconds: Vec<u64>,
    pub median_intake_to_ready_seconds: Option<u64>,
    pub total_reviewable_lines: u64,
    pub total_reviewable_files: u64,
    pub total_cost_usd: f64,
}

pub fn parse_reverted_sha_from_commit_message(message: &str) -> Option<String> {
    const PREFIX: &str = "This reverts commit ";
    for line in message.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix(PREFIX) else {
            continue;
        };
        let token = rest
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_end_matches('.');
        if token.len() >= 7 && token.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(token.to_ascii_lowercase());
        }
    }
    None
}

pub fn compute_metrics(
    events: &[EventRecord],
    merged: &[MergedCommit],
    reverts: &[RevertCommit],
    costs: &[ItemCostRecord],
) -> FactoryMetrics {
    let mut seen_items: BTreeSet<&str> = BTreeSet::new();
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
                retried_items.insert(id);
                human_interventions = human_interventions.saturating_add(1);
            }
            ItemEvent::Resume => {
                human_interventions = human_interventions.saturating_add(1);
            }
            ItemEvent::GatesEvaluated { report, .. } => {
                latest_gate_size.insert(id, (report.reviewable_lines, report.reviewable_files));
            }
            ItemEvent::CiObserved {
                status: CiStatus::Green | CiStatus::NoneAfterGrace,
            } => {
                ready_at.entry(id).or_insert(rec.at);
            }
            _ => {}
        }
    }

    let mut reverted_within_14d_count = 0u64;
    for commit in merged {
        seen_items.insert(commit.item_id.as_str());
        let merge_sha_lower = commit.merge_sha.trim().to_ascii_lowercase();
        let was_reverted = reverts.iter().any(|rev| {
            let rev_sha = rev.reverted_sha.trim().to_ascii_lowercase();
            let sha_matches = !rev_sha.is_empty()
                && (merge_sha_lower == rev_sha || merge_sha_lower.starts_with(&rev_sha));
            let delta = rev.reverted_at.saturating_sub(commit.merged_at);
            sha_matches && (0..=REVERT_WINDOW_SECONDS).contains(&delta)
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

    let ready_count = u64::try_from(ready_at.len()).unwrap_or(u64::MAX);
    let first_try_ready_count = u64::try_from(
        ready_at
            .keys()
            .filter(|id| !retried_items.contains(*id))
            .count(),
    )
    .unwrap_or(u64::MAX);
    let first_try_pass_rate = if ready_count == 0 {
        None
    } else {
        Some((first_try_ready_count as f64) / (ready_count as f64))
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

    FactoryMetrics {
        total_items: u64::try_from(seen_items.len()).unwrap_or(u64::MAX),
        merged_count,
        reverted_within_14d_count,
        revert_rate_14d,
        ready_count,
        first_try_ready_count,
        first_try_pass_rate,
        human_interventions,
        intake_to_ready_seconds,
        median_intake_to_ready_seconds,
        total_reviewable_lines,
        total_reviewable_files,
        total_cost_usd,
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
