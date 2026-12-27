use std::collections::BTreeMap;

use af_factory_core::{
    ItemEvent, ItemState, StageData, WatchResult, next as next_factory_item_state,
};
use chrono::DateTime;
use serde::Serialize;
use serde_json::Value;

const CANONICAL_STAGE_ORDER: &[&str] = &[
    "candidate",
    "ignored",
    "queued",
    "building",
    "verifying",
    "ready",
    "held",
    "watching",
    "merged",
    "failed",
    "rejected",
    "reverted",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemStageDurationEntry {
    pub stage: String,
    pub entered_at: String,
    pub exited_at: Option<String>,
    pub duration_ms: i64,
    pub visits: u32,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemStageDurationReport {
    pub stage_durations: Vec<ItemStageDurationEntry>,
    pub total_duration_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScorecardStageDurationEntry {
    pub stage: String,
    pub item_count: i64,
    pub total_duration_ms: i64,
    pub avg_duration_ms: i64,
    pub median_duration_ms: i64,
    pub max_duration_ms: i64,
}

pub fn parse_factory_timestamp_ms(raw: &str) -> Option<i64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.timestamp_millis());
    }
    let num = trimmed.parse::<i64>().ok()?;
    if num.abs() < 100_000_000_000 {
        Some(num.saturating_mul(1000))
    } else {
        Some(num)
    }
}

fn is_terminal_or_resting_stage(stage: &str) -> bool {
    matches!(stage, "merged" | "rejected" | "reverted" | "failed")
}

fn stage_sort_rank(stage: &str) -> usize {
    CANONICAL_STAGE_ORDER
        .iter()
        .position(|s| *s == stage)
        .unwrap_or(CANONICAL_STAGE_ORDER.len())
}

fn infer_stage_after_event(event: &ItemEvent, prev_stage: &str) -> &'static str {
    match event {
        ItemEvent::IssueSeen { trusted, .. } => {
            if *trusted {
                "queued"
            } else {
                "ignored"
            }
        }
        ItemEvent::Admitted { .. }
        | ItemEvent::Retry { .. }
        | ItemEvent::ReviseRequested { .. } => "queued",
        ItemEvent::StartInitiated
        | ItemEvent::StartAccepted { .. }
        | ItemEvent::SpecRequested { .. }
        | ItemEvent::SpecDecided { .. } => "building",
        ItemEvent::StartDeferred { .. } | ItemEvent::KillSwitchAborted { .. } => "queued",
        ItemEvent::StartRefused { .. } | ItemEvent::RunEnded { .. } => "failed",
        ItemEvent::RunDone { .. } | ItemEvent::Published { .. } | ItemEvent::Rereview { .. } => {
            "verifying"
        }
        ItemEvent::PublishFailed
        | ItemEvent::ItemBudgetExceeded { .. }
        | ItemEvent::ReviewEscalated { .. } => "held",
        ItemEvent::GatesEvaluated { report, .. } => {
            if !report.passed {
                "held"
            } else {
                "verifying"
            }
        }
        ItemEvent::CiObserved { status } => match status {
            af_factory_core::CiStatus::Green | af_factory_core::CiStatus::NoneAfterGrace => "ready",
            af_factory_core::CiStatus::Red => "held",
            af_factory_core::CiStatus::Pending => "verifying",
        },
        ItemEvent::HeadMoved { .. } => "verifying",
        ItemEvent::MergedObserved { watch_main_ci, .. } => {
            if *watch_main_ci {
                "watching"
            } else {
                "merged"
            }
        }
        ItemEvent::WatchStarted { .. }
        | ItemEvent::HealthChecked { .. }
        | ItemEvent::WatchNeedsHuman { .. }
        | ItemEvent::RevertIntended
        | ItemEvent::RevertCalled
        | ItemEvent::RevertNotCreated { .. }
        | ItemEvent::RevertLookupMissed
        | ItemEvent::RevertLinked { .. }
        | ItemEvent::RevertCompared { .. } => "watching",
        ItemEvent::WatchDecided { outcome, .. } => match outcome.result {
            WatchResult::Watching | WatchResult::Failed => "watching",
            WatchResult::Passed | WatchResult::Unknown => "merged",
        },
        ItemEvent::WatchingCompleted => "merged",
        ItemEvent::RevertedObserved { .. } => "reverted",
        ItemEvent::PrClosedObserved | ItemEvent::IssueClosedObserved | ItemEvent::Dismiss => {
            "rejected"
        }
        ItemEvent::ProviderSelected { .. } => CANONICAL_STAGE_ORDER
            .iter()
            .copied()
            .find(|stage| *stage == prev_stage)
            .unwrap_or("queued"),
        ItemEvent::Resume => match prev_stage {
            "held" => "verifying",
            _ => "queued",
        },
        ItemEvent::RunObserved { .. } => match prev_stage {
            "building" | "verifying" | "ready" | "held" | "watching" => match prev_stage {
                "building" => "building",
                "verifying" => "verifying",
                "ready" => "ready",
                "held" => "held",
                _ => "watching",
            },
            _ => "building",
        },
    }
}

struct StageSpan {
    stage: String,
    entered_at: String,
    exited_at: Option<String>,
    duration_ms: i64,
}

fn build_initial_sim_state(item_id: &str, item_json: &Value) -> Option<ItemState> {
    let mut state: ItemState = serde_json::from_value(item_json.clone()).ok()?;
    state.id = item_id.to_string();
    state.data = StageData::Candidate;
    Some(state)
}

fn collect_spans_from_events(
    item_id: &str,
    item_json: &Value,
    events: &[(i64, ItemEvent, String, Option<i64>)],
    current_stage: &str,
    now_ms: i64,
) -> Vec<StageSpan> {
    let mut sim_state = build_initial_sim_state(item_id, item_json);
    let mut spans: Vec<StageSpan> = Vec::new();
    let mut open: Option<(String, String, Option<i64>)> = None;

    for (_seq, ev, at_str, at_ms) in events {
        let prev_stage = open
            .as_ref()
            .map(|(s, _, _)| s.as_str())
            .unwrap_or("candidate");
        let next_stage = if let Some(ref mut st) = sim_state {
            match next_factory_item_state(st, ev.clone()) {
                Ok(updated) => {
                    let s = updated.stage().as_str().to_string();
                    *st = updated;
                    s
                }
                Err(_) => infer_stage_after_event(ev, prev_stage).to_string(),
            }
        } else {
            infer_stage_after_event(ev, prev_stage).to_string()
        };

        match open.take() {
            None => {
                open = Some((next_stage, at_str.clone(), *at_ms));
            }
            Some((open_stage, entered_at, entered_ms)) => {
                if open_stage == next_stage {
                    open = Some((open_stage, entered_at, entered_ms));
                } else {
                    let dur = match (entered_ms, *at_ms) {
                        (Some(s), Some(e)) => e.saturating_sub(s).max(0),
                        _ => 0,
                    };
                    if !is_terminal_or_resting_stage(&open_stage) || dur > 0 {
                        spans.push(StageSpan {
                            stage: open_stage,
                            entered_at,
                            exited_at: Some(at_str.clone()),
                            duration_ms: dur,
                        });
                    }
                    open = Some((next_stage, at_str.clone(), *at_ms));
                }
            }
        }
    }

    if let Some((open_stage, entered_at, entered_ms)) = open {
        let effective_terminal = is_terminal_or_resting_stage(&open_stage)
            || is_terminal_or_resting_stage(current_stage);
        if !effective_terminal {
            let dur = entered_ms
                .map(|s| now_ms.saturating_sub(s).max(0))
                .unwrap_or(0);
            spans.push(StageSpan {
                stage: open_stage,
                entered_at,
                exited_at: None,
                duration_ms: dur,
            });
        }
    }

    spans
}

fn aggregate_spans(spans: Vec<StageSpan>, current_stage: &str) -> ItemStageDurationReport {
    let mut order: Vec<String> = Vec::new();
    let mut map: BTreeMap<String, ItemStageDurationEntry> = BTreeMap::new();
    for span in spans {
        if let Some(existing) = map.get_mut(&span.stage) {
            existing.duration_ms = existing.duration_ms.saturating_add(span.duration_ms);
            existing.visits = existing.visits.saturating_add(1);
            existing.exited_at = span.exited_at;
            existing.active = existing.exited_at.is_none()
                && span.stage == current_stage
                && !is_terminal_or_resting_stage(current_stage);
        } else {
            let active = span.exited_at.is_none()
                && span.stage == current_stage
                && !is_terminal_or_resting_stage(current_stage);
            order.push(span.stage.clone());
            map.insert(
                span.stage.clone(),
                ItemStageDurationEntry {
                    stage: span.stage,
                    entered_at: span.entered_at,
                    exited_at: span.exited_at,
                    duration_ms: span.duration_ms,
                    visits: 1,
                    active,
                },
            );
        }
    }
    let stage_durations: Vec<ItemStageDurationEntry> =
        order.into_iter().filter_map(|k| map.remove(&k)).collect();
    let total_duration_ms = if stage_durations.is_empty() {
        None
    } else {
        Some(
            stage_durations
                .iter()
                .fold(0i64, |acc, s| acc.saturating_add(s.duration_ms)),
        )
    };
    ItemStageDurationReport {
        stage_durations,
        total_duration_ms,
    }
}

pub fn compute_item_stage_durations(
    item_id: &str,
    current_stage: &str,
    item_json: &Value,
    raw_events: &[(i64, Value, String)],
    created_at: &str,
    updated_at: &str,
    now_ms: i64,
) -> ItemStageDurationReport {
    let mut parsed_events: Vec<(i64, ItemEvent, String, Option<i64>)> = Vec::new();
    for (seq, raw_ev, at_str) in raw_events {
        if let Ok(ev) = serde_json::from_value::<ItemEvent>(raw_ev.clone()) {
            let at_ms = parse_factory_timestamp_ms(at_str);
            parsed_events.push((*seq, ev, at_str.clone(), at_ms));
        }
    }
    parsed_events.sort_by_key(|(seq, _, _, _)| *seq);

    if !parsed_events.is_empty() {
        let spans =
            collect_spans_from_events(item_id, item_json, &parsed_events, current_stage, now_ms);
        return aggregate_spans(spans, current_stage);
    }

    let start_ms = parse_factory_timestamp_ms(created_at);
    let end_str = item_json
        .get("finishedAt")
        .or_else(|| item_json.get("mergedAt"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(updated_at);
    let end_ms = if is_terminal_or_resting_stage(current_stage) {
        parse_factory_timestamp_ms(end_str)
    } else {
        Some(now_ms)
    };
    let mut spans = Vec::new();
    if let (Some(s), Some(e)) = (start_ms, end_ms) {
        let dur = e.saturating_sub(s).max(0);
        if !is_terminal_or_resting_stage(current_stage) || dur > 0 {
            spans.push(StageSpan {
                stage: current_stage.to_string(),
                entered_at: created_at.to_string(),
                exited_at: if is_terminal_or_resting_stage(current_stage) {
                    Some(end_str.to_string())
                } else {
                    None
                },
                duration_ms: dur,
            });
        }
    }
    aggregate_spans(spans, current_stage)
}

pub fn compute_scorecard_stage_durations(
    finished_item_ids: &[String],
    events_by_item: &BTreeMap<String, Vec<(i64, Value, String)>>,
    raw_items_by_id: &BTreeMap<String, (String, Value, String, String)>,
    now_ms: i64,
) -> Vec<ScorecardStageDurationEntry> {
    let mut durations_by_stage: BTreeMap<String, Vec<i64>> = BTreeMap::new();

    for item_id in finished_item_ids {
        let Some((current_stage, item_json, created_at, updated_at)) = raw_items_by_id.get(item_id)
        else {
            continue;
        };
        let raw_events = events_by_item
            .get(item_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        let report = compute_item_stage_durations(
            item_id,
            current_stage,
            item_json,
            raw_events,
            created_at,
            updated_at,
            now_ms,
        );
        for entry in report.stage_durations {
            if is_terminal_or_resting_stage(&entry.stage) {
                continue;
            }
            durations_by_stage
                .entry(entry.stage)
                .or_default()
                .push(entry.duration_ms.max(0));
        }
    }

    let mut out: Vec<ScorecardStageDurationEntry> = durations_by_stage
        .into_iter()
        .map(|(stage, mut vals)| {
            vals.sort_unstable();
            let count = vals.len() as i64;
            let total: i64 = vals.iter().fold(0i64, |acc, v| acc.saturating_add(*v));
            let avg = if count > 0 { total / count } else { 0 };
            let median = if vals.is_empty() {
                0
            } else if vals.len() % 2 == 1 {
                vals[vals.len() / 2]
            } else {
                let hi = vals[vals.len() / 2];
                let lo = vals[vals.len() / 2 - 1];
                lo.saturating_add(hi) / 2
            };
            let max = vals.last().copied().unwrap_or(0);
            ScorecardStageDurationEntry {
                stage,
                item_count: count,
                total_duration_ms: total,
                avg_duration_ms: avg,
                median_duration_ms: median,
                max_duration_ms: max,
            }
        })
        .collect();
    out.sort_by_key(|entry| stage_sort_rank(&entry.stage));
    out
}

#[cfg(test)]
mod tests {
    use af_factory_core::{IssueRef, ItemEvent, WorkType, admit_issue};
    use serde_json::{Value, json};

    use super::{compute_item_stage_durations, compute_scorecard_stage_durations};

    fn sample_item_json(id: &str) -> Value {
        let state = admit_issue(
            id,
            IssueRef {
                repo: "owner/repo".to_string(),
                number: 1,
                title: "Fix latency".to_string(),
                author: "maintainer".to_string(),
                labels: vec![],
                created_at: 1_700_000_000,
            },
            true,
            WorkType::Bug,
            Some("req-1".to_string()),
        )
        .expect("admit");
        serde_json::to_value(state).expect("json")
    }

    #[test]
    fn item_stage_durations_aggregates_revisits_and_active_stage() {
        let item_json = sample_item_json("item-1");
        let evs = vec![
            (
                1,
                serde_json::to_value(ItemEvent::IssueSeen {
                    trusted: true,
                    work_type: WorkType::Bug,
                    request_id: Some("req-1".to_string()),
                })
                .unwrap(),
                "2026-12-08T00:00:00Z".to_string(),
            ),
            (
                2,
                serde_json::to_value(ItemEvent::StartInitiated).unwrap(),
                "2026-12-08T00:01:00Z".to_string(),
            ),
            (
                3,
                serde_json::to_value(ItemEvent::RunDone {
                    sha: "abc".to_string(),
                })
                .unwrap(),
                "2026-12-08T00:04:00Z".to_string(),
            ),
            (
                4,
                serde_json::to_value(ItemEvent::Retry {
                    new_request_id: "req-2".to_string(),
                    board_check: Default::default(),
                })
                .unwrap(),
                "2026-12-08T00:05:00Z".to_string(),
            ),
            (
                5,
                serde_json::to_value(ItemEvent::StartInitiated).unwrap(),
                "2026-12-08T00:05:30Z".to_string(),
            ),
        ];
        let now_ms = chrono::DateTime::parse_from_rfc3339("2026-12-08T00:07:30Z")
            .unwrap()
            .timestamp_millis();
        let report = compute_item_stage_durations(
            "item-1",
            "building",
            &item_json,
            &evs,
            "2026-12-08T00:00:00Z",
            "2026-12-08T00:05:30Z",
            now_ms,
        );

        assert_eq!(report.stage_durations.len(), 3);
        let queued = &report.stage_durations[0];
        assert_eq!(queued.stage, "queued");
        assert_eq!(queued.visits, 2);
        assert_eq!(queued.duration_ms, 90_000);
        assert!(!queued.active);

        let building = &report.stage_durations[1];
        assert_eq!(building.stage, "building");
        assert_eq!(building.visits, 2);
        assert_eq!(building.duration_ms, 300_000);
        assert!(building.active);
        assert_eq!(building.exited_at, None);

        let verifying = &report.stage_durations[2];
        assert_eq!(verifying.stage, "verifying");
        assert_eq!(verifying.visits, 1);
        assert_eq!(verifying.duration_ms, 60_000);
        assert_eq!(report.total_duration_ms, Some(450_000));
    }

    #[test]
    fn scorecard_stage_durations_computes_median_avg_and_max() {
        let mut events_by_item = std::collections::BTreeMap::new();
        let mut items_by_id = std::collections::BTreeMap::new();
        let item1 = sample_item_json("i-1");
        let item2 = sample_item_json("i-2");

        items_by_id.insert(
            "i-1".to_string(),
            (
                "merged".to_string(),
                item1,
                "2026-12-08T00:00:00Z".to_string(),
                "2026-12-08T00:05:00Z".to_string(),
            ),
        );
        items_by_id.insert(
            "i-2".to_string(),
            (
                "merged".to_string(),
                item2,
                "2026-12-08T00:00:00Z".to_string(),
                "2026-12-08T00:10:00Z".to_string(),
            ),
        );
        events_by_item.insert(
            "i-1".to_string(),
            vec![
                (
                    1,
                    serde_json::to_value(ItemEvent::IssueSeen {
                        trusted: true,
                        work_type: WorkType::Bug,
                        request_id: Some("req-1".to_string()),
                    })
                    .unwrap(),
                    "2026-12-08T00:00:00Z".to_string(),
                ),
                (
                    2,
                    serde_json::to_value(ItemEvent::StartInitiated).unwrap(),
                    "2026-12-08T00:01:00Z".to_string(),
                ),
                (
                    3,
                    serde_json::to_value(ItemEvent::MergedObserved {
                        sha: "deadbeef".to_string(),
                        watch_main_ci: false,
                        at: 1_700_000_300,
                    })
                    .unwrap(),
                    "2026-12-08T00:03:00Z".to_string(),
                ),
            ],
        );
        events_by_item.insert(
            "i-2".to_string(),
            vec![
                (
                    1,
                    serde_json::to_value(ItemEvent::IssueSeen {
                        trusted: true,
                        work_type: WorkType::Bug,
                        request_id: Some("req-2".to_string()),
                    })
                    .unwrap(),
                    "2026-12-08T00:00:00Z".to_string(),
                ),
                (
                    2,
                    serde_json::to_value(ItemEvent::StartInitiated).unwrap(),
                    "2026-12-08T00:03:00Z".to_string(),
                ),
                (
                    3,
                    serde_json::to_value(ItemEvent::MergedObserved {
                        sha: "cafebabe".to_string(),
                        watch_main_ci: false,
                        at: 1_700_000_600,
                    })
                    .unwrap(),
                    "2026-12-08T00:09:00Z".to_string(),
                ),
            ],
        );

        let stats = compute_scorecard_stage_durations(
            &["i-1".to_string(), "i-2".to_string()],
            &events_by_item,
            &items_by_id,
            1_700_001_000_000,
        );
        assert_eq!(stats.len(), 2);
        assert_eq!(stats[0].stage, "queued");
        assert_eq!(stats[0].item_count, 2);
        assert_eq!(stats[0].median_duration_ms, 120_000);
        assert_eq!(stats[1].stage, "building");
        assert_eq!(stats[1].item_count, 2);
        assert_eq!(stats[1].avg_duration_ms, 240_000);
        assert_eq!(stats[1].max_duration_ms, 360_000);
    }

    #[test]
    fn fallback_handles_items_without_events() {
        let report = compute_item_stage_durations(
            "legacy-1",
            "building",
            &json!({}),
            &[],
            "2026-12-08T00:00:00Z",
            "2026-12-08T00:02:00Z",
            chrono::DateTime::parse_from_rfc3339("2026-12-08T00:02:00Z")
                .unwrap()
                .timestamp_millis(),
        );
        assert_eq!(report.stage_durations.len(), 1);
        assert_eq!(report.stage_durations[0].stage, "building");
        assert_eq!(report.stage_durations[0].duration_ms, 120_000);
        assert!(report.stage_durations[0].active);
    }
}
