use desk_protocol::{WorktreeCleanupOutcome, WorktreeCleanupStatus};

const ARCHIVED: &str = "대화를 보관했어요.";
const REMOVED_NOW: &str =
    "작업 폴더를 바로 정리했어요. 대화를 복구해도 삭제한 폴더는 돌아오지 않아요.";
const REMOVE_FAILED: &str = "작업 폴더는 아직 지우지 못했어요.";
const OUTCOME_UNKNOWN: &str = "작업 폴더 정리 결과를 확인하지 못했어요.";
const EXTERNAL: &str = "외부에서 등록한 폴더를 보존했습니다.";
const DIRTY: &str = "커밋되지 않은 변경이나 추적되지 않은 파일이 있어 삭제할 수 없습니다.";
const PRESERVED_SAFE: &str = "안전상 워크트리 폴더를 보존했습니다.";

fn reason_sentence(reason: &str) -> Option<&'static str> {
    Some(match reason {
        "external_origin" => EXTERNAL,
        "unknown_origin" => "생성 출처를 확인할 수 없어 폴더를 보존했습니다.",
        "unapproved_repository" | "unsafe_worktree" => PRESERVED_SAFE,
        "identity_unavailable" => "등록 지문을 확인할 수 없어 안전하게 삭제할 수 없습니다.",
        "identity_mismatch" | "path_changed" => "경로나 워크트리가 바뀌어 작업 폴더를 남겼어요.",
        "active_session" => "이 경로를 사용하는 실행 중인 세션이나 턴이 있어 삭제할 수 없습니다.",
        "open_terminal" => "보관할 때 열린 터미널이 있어 작업 폴더를 남겼어요.",
        "dirty_files" => DIRTY,
        "ignored_files" => "Git이 무시하는 파일이 있어 삭제할 수 없습니다.",
        "git_locked" | "cleanup_busy" | "open_handles" => {
            "Git 잠금 또는 다른 정리 작업이 진행 중이어서 삭제할 수 없습니다."
        }
        "missing" => "등록된 워크트리 폴더를 찾을 수 없습니다.",
        "inspection_failed" => "워크트리 안전 검사를 완료할 수 없어 폴더를 보존했습니다.",
        "session_unarchived" => "세션을 먼저 보관한 뒤 워크트리를 삭제할 수 있습니다.",
        "already_removed" => "이미 삭제가 완료된 워크트리입니다.",
        _ => return None,
    })
}

fn kept_reason(outcome: &WorktreeCleanupOutcome, detail: Option<&str>) -> String {
    let fallback = if outcome.status == WorktreeCleanupStatus::SkippedExternal {
        EXTERNAL
    } else {
        DIRTY
    };
    let known = outcome.reason.as_deref().and_then(reason_sentence);
    match (known, detail) {
        (None, Some(detail)) => detail.to_string(),
        (Some(sentence), Some(detail)) if outcome.reason.as_deref() == Some("unsafe_worktree") => {
            format!("{sentence} {detail}")
        }
        (known, _) => known.unwrap_or(fallback).to_string(),
    }
}

pub(crate) fn kept_folder_notice(outcome: &WorktreeCleanupOutcome) -> Option<(String, bool)> {
    let detail = outcome
        .message
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty());
    match outcome.status {
        WorktreeCleanupStatus::Removed => {
            let text = match detail {
                Some(detail) => format!("{ARCHIVED} {REMOVED_NOW} {detail}"),
                None => format!("{ARCHIVED} {REMOVED_NOW}"),
            };
            Some((text, false))
        }
        WorktreeCleanupStatus::KeptChanges | WorktreeCleanupStatus::SkippedExternal => Some((
            format!("{ARCHIVED} {}", kept_reason(outcome, detail)),
            false,
        )),
        WorktreeCleanupStatus::Failed => {
            let text = match detail {
                Some(detail) => format!("{ARCHIVED} {REMOVE_FAILED} {detail}"),
                None => format!("{ARCHIVED} {REMOVE_FAILED}"),
            };
            Some((text, true))
        }
        WorktreeCleanupStatus::Unknown => {
            let text = match detail {
                Some(detail) => format!("{ARCHIVED} {OUTCOME_UNKNOWN} {detail}"),
                None => format!("{ARCHIVED} {OUTCOME_UNKNOWN}"),
            };
            Some((text, true))
        }
        WorktreeCleanupStatus::None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn notice(worktree: Value) -> Option<(String, bool)> {
        let outcome: WorktreeCleanupOutcome =
            serde_json::from_value(worktree).unwrap_or_else(|err| panic!("{err}"));
        kept_folder_notice(&outcome)
    }

    fn info(text: &str) -> Option<(String, bool)> {
        Some((format!("{ARCHIVED} {text}"), false))
    }

    #[test]
    fn a_kept_folder_says_the_same_reason_as_the_web() {
        let cases = [
            (
                json!({"status":"skipped_external","reason":"external_origin","message":"registered elsewhere"}),
                EXTERNAL.to_string(),
            ),
            (
                json!({"status":"kept_changes","reason":"dirty_files","message":"uncommitted changes"}),
                DIRTY.to_string(),
            ),
            (
                json!({"status":"kept_changes","reason":"unsafe_worktree","message":" contains submodules "}),
                format!("{PRESERVED_SAFE} contains submodules"),
            ),
            (
                json!({"status":"kept_changes","reason":"unsafe_worktree","message":"  "}),
                PRESERVED_SAFE.to_string(),
            ),
            (
                json!({"status":"kept_changes","reason":null,"message":"moved back"}),
                "moved back".to_string(),
            ),
            (
                json!({"status":"kept_changes","reason":"a_later_reason","message":"a later sentence"}),
                "a later sentence".to_string(),
            ),
            (
                json!({"status":"kept_changes","reason":"unsafe_worktree","message":"Pull request acme/demo#7 is still open, so the worktree was kept"}),
                format!(
                    "{PRESERVED_SAFE} Pull request acme/demo#7 is still open, so the worktree was kept"
                ),
            ),
            (
                json!({"status":"kept_changes","reason":"inspection_failed","message":"Could not confirm the pull request state (github CLI binary not found), so the worktree was kept"}),
                "워크트리 안전 검사를 완료할 수 없어 폴더를 보존했습니다.".to_string(),
            ),
            (json!({"status":"kept_changes"}), DIRTY.to_string()),
            (json!({"status":"skipped_external"}), EXTERNAL.to_string()),
        ];
        for (worktree, shown) in cases {
            assert_eq!(notice(worktree.clone()), info(&shown), "{worktree}");
        }
    }

    #[test]
    fn reasons_without_review_ui_state_the_folder_was_kept() {
        let cases = [
            (
                json!({"status":"kept_changes","reason":"open_terminal","message":"A terminal was open when archiving started, so the worktree was kept"}),
                "보관할 때 열린 터미널이 있어 작업 폴더를 남겼어요.",
            ),
            (
                json!({"status":"kept_changes","reason":"identity_mismatch","message":"The git registration points to another worktree, so the worktree was kept"}),
                "경로나 워크트리가 바뀌어 작업 폴더를 남겼어요.",
            ),
            (
                json!({"status":"kept_changes","reason":"path_changed","message":"The worktree was replaced during verification, so it was kept"}),
                "경로나 워크트리가 바뀌어 작업 폴더를 남겼어요.",
            ),
        ];
        for (worktree, shown) in cases {
            assert_eq!(notice(worktree.clone()), info(shown), "{worktree}");
        }
    }

    #[test]
    fn a_folder_that_could_not_be_removed_is_a_warning() {
        assert_eq!(
            notice(json!({"status":"failed","message":"disk busy"})),
            Some((format!("{ARCHIVED} {REMOVE_FAILED} disk busy"), true))
        );
    }

    #[test]
    fn removed_none_and_unknown_outcomes_match_server_state() {
        assert_eq!(notice(json!({ "status": "none" })), None);
        assert_eq!(
            notice(json!({ "status": "removed" })),
            Some((format!("{ARCHIVED} {REMOVED_NOW}"), false))
        );
        assert_eq!(
            notice(json!({ "status": "removed", "message": "extra detail" })),
            Some((format!("{ARCHIVED} {REMOVED_NOW} extra detail"), false))
        );
        assert_eq!(
            notice(json!({ "status": "a_later_status" })),
            Some((format!("{ARCHIVED} {OUTCOME_UNKNOWN}"), true))
        );
        assert_eq!(
            notice(json!({ "status": "a_later_status", "message": "not confirmed" })),
            Some((format!("{ARCHIVED} {OUTCOME_UNKNOWN} not confirmed"), true))
        );
    }
}
