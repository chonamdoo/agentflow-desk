use std::path::Path;

use af_desk_db::settings::{AfProgressSettingsData, read_af_progress_settings, read_settings_json};
use af_desk_db::{InboxItemRecord, ProjectedNeedsYouRun, ProjectionReader};
use serde_json::{Value, json};

use crate::features::af_cli::attach::epoch_ms_to_rfc3339;

pub const WAIT_OVERDUE_KIND: &str = "wait_overdue";

struct OverdueWait {
    waiting_kind: &'static str,
    since: String,
    due: String,
    deadline_ms: u64,
}

fn is_still_running(row: &Value) -> bool {
    let text = |key: &str| row.get(key).and_then(Value::as_str);
    text("desired") == Some("live") && !matches!(text("card_state"), Some("PAUSED" | "MERGED"))
}

fn overdue_wait(row: &Value, limits: &AfProgressSettingsData, now_ms: u64) -> Option<OverdueWait> {
    if !is_still_running(row) {
        return None;
    }
    let waiting = row.get("waiting")?;
    let (waiting_kind, deadline_ms) = match waiting.get("kind").and_then(Value::as_str)? {
        "provider_backoff" => ("provider_backoff", limits.provider_backoff_deadline_ms),
        "ci" => ("ci", limits.ci_deadline_ms),
        _ => return None,
    };
    let since_secs = waiting.get("since").and_then(Value::as_u64)?;
    if deadline_ms == 0 || since_secs == 0 {
        return None;
    }
    let since_ms = since_secs.saturating_mul(1000);
    let due_ms = since_ms.saturating_add(deadline_ms);
    if now_ms < due_ms {
        return None;
    }
    Some(OverdueWait {
        waiting_kind,
        since: epoch_ms_to_rfc3339(since_ms)?,
        due: epoch_ms_to_rfc3339(due_ms)?,
        deadline_ms,
    })
}

fn deadline_text(deadline_ms: u64) -> String {
    match (deadline_ms / 60_000, deadline_ms % 60_000 / 1000) {
        (0, 0) => "1초 미만".to_string(),
        (0, seconds) => format!("{seconds}초"),
        (minutes, 0) => format!("{minutes}분"),
        (minutes, seconds) => format!("{minutes}분 {seconds}초"),
    }
}

fn wait_overdue_item(entry: ProjectedNeedsYouRun, wait: OverdueWait) -> InboxItemRecord {
    let waited_for = match wait.waiting_kind {
        "ci" => "CI 결과를",
        _ => "프로바이더가 다시 응답하기를",
    };
    let limit = deadline_text(wait.deadline_ms);
    InboxItemRecord {
        id: format!(
            "af:{}:{}:{WAIT_OVERDUE_KIND}",
            entry.project, entry.card_key
        ),
        kind: WAIT_OVERDUE_KIND.to_string(),
        status: "open".to_string(),
        priority: "high".to_string(),
        notify: "needs_you".to_string(),
        title: format!("오래 기다리는 작업: {}", entry.card_key),
        body: Some(format!(
            "{waited_for} 정한 시간({limit})보다 오래 기다리고 있습니다. 작업을 멈추거나 다시 시작하지 않았습니다."
        )),
        project_id: Some(entry.project.clone()),
        session_id: None,
        thread_id: None,
        item_id: None,
        request_id: entry.request_id,
        issue: None,
        pr: None,
        automation_run_id: None,
        attempts: 1,
        created_at: wait.due.clone(),
        updated_at: wait.due,
        resolved_at: None,
        resolution: Some(json!({
            "af": {
                "project": entry.project,
                "cardKey": entry.card_key,
                "run": entry.run,
                "waitingKind": wait.waiting_kind,
                "waitingSince": wait.since,
                "deadlineMs": wait.deadline_ms,
            }
        })),
        questions: None,
    }
}

pub fn overdue_wait_items(data_dir: &Path, now_ms: u64) -> Vec<InboxItemRecord> {
    let limits = read_af_progress_settings(&read_settings_json(data_dir));
    ProjectionReader::for_data_dir(data_dir)
        .list_board_entries()
        .into_iter()
        .filter_map(|entry| {
            let wait = overdue_wait(entry.row_json.as_ref()?, &limits, now_ms)?;
            Some(wait_overdue_item(entry, wait))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SINCE_SECS: u64 = 1_766_000_000;
    const SINCE_MS: u64 = SINCE_SECS * 1000;
    const MINUTE_MS: u64 = 60_000;

    fn row(kind: &str, since: Value) -> Value {
        json!({
            "desired": "live",
            "card_state": "WORKING",
            "waiting": { "kind": kind, "since": since, "retry_at": null, "retries": 0 }
        })
    }

    fn is_overdue(kind: &str, limits: &AfProgressSettingsData, now_ms: u64) -> bool {
        overdue_wait(&row(kind, json!(SINCE_SECS)), limits, now_ms).is_some()
    }

    #[test]
    fn each_wait_uses_its_own_saved_deadline_and_zero_turns_it_off() {
        let limits = AfProgressSettingsData::default();
        for (kind, minutes) in [("provider_backoff", 30), ("ci", 60)] {
            let due = SINCE_MS + minutes * MINUTE_MS;
            assert!(!is_overdue(kind, &limits, due - 1), "{kind}");
            assert!(is_overdue(kind, &limits, due), "{kind}");
        }

        let saved = read_af_progress_settings(&json!({
            "af": { "progress": { "providerBackoffDeadlineMs": 0, "ciDeadlineMs": 1000 } }
        }));
        assert!(!is_overdue("provider_backoff", &saved, u64::MAX));
        assert!(is_overdue("ci", &saved, SINCE_MS + 1000));
    }

    #[test]
    fn every_registered_provider_and_an_unknown_one_are_reported_alike() {
        let limits = AfProgressSettingsData::default();
        for provider in af_desk_db::settings::KNOWN_PROVIDER_IDS
            .iter()
            .chain(&["never-seen-cli"])
        {
            for kind in ["provider_backoff", "ci"] {
                let mut run = row(kind, json!(SINCE_SECS));
                run["provider"] = json!(provider);
                assert!(
                    overdue_wait(&run, &limits, u64::MAX).is_some(),
                    "{provider} {kind}"
                );
            }
        }
    }

    #[test]
    fn a_paused_or_finished_run_is_not_reported() {
        let limits = AfProgressSettingsData::default();
        for (desired, card_state, reported) in [
            ("live", "WORKING", true),
            ("live", "IDLE", true),
            ("live", "PR_OPEN", true),
            ("live", "PAUSED", false),
            ("live", "MERGED", false),
            ("paused", "PAUSED", false),
            ("aborted", "ABORTING", false),
            ("aborted", "CANCELLED", false),
            ("done", "READY_TO_MERGE", false),
        ] {
            for kind in ["provider_backoff", "ci"] {
                let mut run = row(kind, json!(SINCE_SECS));
                run["desired"] = json!(desired);
                run["card_state"] = json!(card_state);
                assert_eq!(
                    overdue_wait(&run, &limits, u64::MAX).is_some(),
                    reported,
                    "{desired} {card_state} {kind}"
                );
            }
        }
    }

    #[test]
    fn the_shown_deadline_keeps_the_seconds() {
        for (deadline_ms, shown) in [
            (500, "1초 미만"),
            (45_000, "45초"),
            (90_000, "1분 30초"),
            (3_600_000, "60분"),
        ] {
            assert_eq!(deadline_text(deadline_ms), shown);
        }
    }

    #[test]
    fn other_waits_and_unknown_start_times_are_not_reported() {
        let limits = AfProgressSettingsData::default();
        for kind in ["none", "human", "controller", "brand_new_wait"] {
            assert!(!is_overdue(kind, &limits, u64::MAX), "{kind}");
        }
        for since in [json!(0), json!(null), json!("2026-12-23T00:00:00Z")] {
            assert!(
                overdue_wait(&row("ci", since.clone()), &limits, u64::MAX).is_none(),
                "{since}"
            );
        }
        assert!(overdue_wait(&json!({}), &limits, u64::MAX).is_none());
    }
}
