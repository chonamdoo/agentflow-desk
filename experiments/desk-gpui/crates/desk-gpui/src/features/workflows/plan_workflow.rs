use desk_protocol::orchestration::swarm_batches::PlannedWorkflow;

use crate::ui_components::nara::NaraDisplayLang;

const SHORT_SHA_LEN: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanWorkflowText {
    pub name: String,
    pub source: String,
}

impl PlanWorkflowText {
    pub fn new(workflow: &PlannedWorkflow) -> Self {
        let ending = match workflow.disposition.as_deref() {
            Some("report") => " · 보고서로 끝남",
            Some("pr") => " · PR로 끝남",
            _ => "",
        };
        let short_sha: String = workflow.sha256.chars().take(SHORT_SHA_LEN).collect();
        Self {
            name: format!("작업 흐름: {}{ending}", workflow.label),
            source: format!("{} · {short_sha}", workflow.selector),
        }
    }
}

pub fn explain_plan_refusal(
    code: &str,
    raw: &str,
    after_approval: bool,
    lang: NaraDisplayLang,
) -> Option<String> {
    let text = match (code, after_approval) {
        ("composition_changed", true) => lang.text(
            "승인한 작업 흐름이 바뀌었거나 지워져 시작하지 않았어요. 흐름 파일을 되돌리고 다시 시도해 주세요. 바뀐 흐름을 쓰려면 변경이 하나일 때는 PM에게 다시 요청해 start_session으로 시작하고, 둘 이상일 때는 PM에게 새 계획을 받아 승인해 주세요.",
            "The workflow for this approved change was changed or removed, so it was not started. Restore the file and try again. To use the changed workflow, ask the PM again to start a single change with start_session, or ask the PM for a new plan to approve for two or more changes.",
        ),
        ("composition_changed", false) => lang.text(
            "계획을 만든 뒤 작업 흐름이 바뀌었거나 지워져 시작하지 않았어요. 흐름 파일을 되돌리고 다시 승인하거나, PM에게 새 계획을 요청해 주세요.",
            "The workflow was changed or removed after this plan was made, so nothing was started. Restore the workflow file and approve again, or ask the PM for a new plan.",
        ),
        ("composition_not_shown", _) => lang.text(
            "이 앱이 계획에 든 작업 흐름을 보여 주지 못해 승인하지 않았어요. 앱을 업데이트한 뒤 다시 승인해 주세요.",
            "This app did not show the workflow in this plan, so it was not approved. Update the app, then approve again.",
        ),
        ("composition_not_found", _) => lang.text(
            "계획에 적힌 작업 흐름을 찾지 못했어요. 흐름 파일을 되돌리거나 복원한 뒤 다시 시도하거나, PM에게 새 계획을 요청해 주세요.",
            "The workflow in this plan could not be found. Restore the workflow file and try again, or ask the PM for a new plan.",
        ),
        ("composition_invalid", _) => lang.text(
            "계획에 적힌 작업 흐름을 지금은 쓸 수 없어요. 흐름 파일을 원래대로 되돌린 뒤 다시 시도하거나, PM에게 새 계획을 요청해 주세요.",
            "The workflow in this plan cannot be used right now. Restore the workflow file and try again, or ask the PM for a new plan.",
        ),
        ("composition_required", _) => lang.text(
            "이 프로젝트에 기본 작업 흐름이 없어 시작할 수 없어요. PM에게 작업 흐름을 골라 새 계획을 내 달라고 해 주세요.",
            "This project has no default workflow, so nothing can start. Ask the PM to pick a workflow and make a new plan.",
        ),
        ("composition_needs_managed", _) => lang.text(
            "이 작업 흐름은 관리 모드로만 시작할 수 있어요. PM에게 다른 흐름으로 새 계획을 요청해 주세요.",
            "This workflow can only start as a managed run. Ask the PM for a new plan with another workflow.",
        ),
        _ => return None,
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Some(text.to_string());
    }
    Some(format!(
        "{text} {}: {trimmed}",
        lang.text("자세히", "Details")
    ))
}

#[cfg(test)]
mod tests {
    use desk_protocol::orchestration::{SwarmBatchDecisionAction, SwarmBatchSliceDetail};
    use desk_protocol::{DeskError, HostMode};
    use serde_json::{Value, json};

    use super::*;
    use crate::swarm_batches::{SwarmActionGuardInput, SwarmBatchesState, format_swarm_error_ko};

    fn slice_from_wire(composition: Value) -> SwarmBatchSliceDetail {
        serde_json::from_value(json!({
            "ref": "a",
            "sliceId": "slice-a",
            "status": "proposed",
            "provider": "claude",
            "model": "claude-sonnet-4-5",
            "composition": composition,
        }))
        .expect("slice from the server")
    }

    fn shown(composition: Value) -> Option<PlanWorkflowText> {
        slice_from_wire(composition)
            .composition
            .as_ref()
            .map(PlanWorkflowText::new)
    }

    #[test]
    fn shows_the_workflow_that_the_server_sends_with_a_plan() {
        let sent: Value = serde_json::from_str(include_str!(
            "../../../../../../../design/fixtures/pm-plan-workflow.json"
        ))
        .expect("shared fixture");
        assert_eq!(
            shown(sent),
            Some(PlanWorkflowText {
                name: "작업 흐름: ad-copy · PR로 끝남".to_string(),
                source: ".agent-flow/compositions/ad-copy.yaml · 903c6b7b73db".to_string(),
            })
        );
        assert_eq!(
            shown(json!({
                "selector": "figure-out",
                "label": "조사 보고서",
                "disposition": "report",
                "sha256": "0f1e2d3c4b5a6978",
            }))
            .expect("report workflow")
            .name,
            "작업 흐름: 조사 보고서 · 보고서로 끝남"
        );
        assert_eq!(
            shown(json!({
                "selector": "later",
                "label": "나중 흐름",
                "disposition": "another-ending",
                "sha256": "0f1e",
            })),
            Some(PlanWorkflowText {
                name: "작업 흐름: 나중 흐름".to_string(),
                source: "later · 0f1e".to_string(),
            })
        );
        assert_eq!(shown(Value::Null), None);
    }

    #[test]
    fn explains_a_refused_workflow_and_keeps_the_original_reason() {
        for (status, code, expected_ko, expected_en) in [
            (
                409,
                "composition_changed",
                "되돌리고 다시 승인하거나",
                "Restore the workflow file and approve again",
            ),
            (
                409,
                "composition_not_shown",
                "보여 주지 못해",
                "Update the app, then approve again",
            ),
            (
                400,
                "composition_not_found",
                "되돌리거나 복원한 뒤 다시 시도하거나",
                "Restore the workflow file and try again",
            ),
            (
                400,
                "composition_invalid",
                "원래대로 되돌린 뒤 다시 시도하거나",
                "Restore the workflow file and try again",
            ),
            (
                409,
                "composition_needs_managed",
                "관리 모드로만",
                "only start as a managed run",
            ),
        ] {
            let ko = format_swarm_error_ko(&DeskError::HttpStatus {
                status,
                message: json!({"error": {"code": code, "message": "raw server reason"}})
                    .to_string(),
            });
            assert!(ko.contains(expected_ko), "{code}: {ko}");
            assert!(ko.ends_with("자세히: raw server reason"), "{code}: {ko}");

            let en = explain_plan_refusal(code, "raw server reason", false, NaraDisplayLang::En)
                .expect("english refusal");
            assert!(en.contains(expected_en), "{code}: {en}");
            assert!(en.ends_with("Details: raw server reason"), "{code}: {en}");
            assert!(!en.contains("자세히:"), "{code}: {en}");
        }
        assert_eq!(
            explain_plan_refusal("composition_changed", "   ", false, NaraDisplayLang::En)
                .expect("empty raw"),
            "The workflow was changed or removed after this plan was made, so nothing was started. Restore the workflow file and approve again, or ask the PM for a new plan."
        );
        assert_eq!(
            explain_plan_refusal("af_start_failed", "raw", false, NaraDisplayLang::Ko),
            None
        );
        assert_eq!(
            explain_plan_refusal("af_start_failed", "raw", true, NaraDisplayLang::En),
            None
        );
    }

    #[test]
    fn says_the_workflow_was_shown_only_when_approving_a_plan_that_has_one() {
        let guard = SwarmActionGuardInput {
            connected: true,
            host_mode: HostMode::Normal,
            can_start_work: true,
            bots_estop: false,
        };
        let shown_after = |composition: Value, action: SwarmBatchDecisionAction| {
            let mut state = SwarmBatchesState::default();
            let (project, generation, epoch) = state
                .select_project(Some("proj-1".to_string()))
                .expect("select project");
            let mut slice = slice_from_wire(composition);
            slice.task = Some("작업 A".to_string());
            let listed = serde_json::from_value(json!({"batches": [{
                "batchId": "plan-1",
                "planSha": "sha-1",
                "state": "proposed",
                "baseOid": "oid",
                "slices": [slice],
            }]}))
            .expect("plans from the server");
            assert!(state.apply_list_result(&project, generation, epoch, Ok(listed)));
            let on_the_card = state.present_visible_batches(&[], guard)[0].slices[0]
                .workflow
                .clone();
            let request = state
                .begin_decision("plan-1", "sha-1", action, guard)
                .expect("decision");
            (
                on_the_card.map(|text| text.name),
                request.compositions_shown,
            )
        };
        let workflow = json!({
            "selector": "bugfix",
            "label": "버그 수정",
            "disposition": "pr",
            "sha256": "0f1e",
        });
        let name = Some("작업 흐름: 버그 수정 · PR로 끝남".to_string());
        assert_eq!(
            shown_after(workflow.clone(), SwarmBatchDecisionAction::Approve),
            (name.clone(), true)
        );
        assert_eq!(
            shown_after(workflow, SwarmBatchDecisionAction::Reject),
            (name, false)
        );
        assert_eq!(
            shown_after(Value::Null, SwarmBatchDecisionAction::Approve),
            (None, false)
        );
    }

    #[test]
    fn names_the_reason_when_a_start_stops_after_approval() {
        let mut state = SwarmBatchesState::default();
        let (project, generation, _) = state
            .select_project(Some("proj-1".to_string()))
            .expect("select project");
        let stopped = json!({
            "slices": [{"sliceId": "slice-a", "state": "submitted", "afRunId": "run-a"}],
            "dispatchError": {"code": "composition_changed", "message": "raw server reason"},
        });

        let _ = state.finish_decision(
            &project,
            "plan-1",
            SwarmBatchDecisionAction::Approve,
            generation,
            Ok(serde_json::from_value(stopped.clone()).expect("decision from the server")),
        );
        let after_approval = state.action_notice().expect("notice").message.clone();
        let _ = state.finish_retry(
            &project,
            "plan-1",
            generation,
            Ok(serde_json::from_value(stopped).expect("retry from the server")),
        );
        let after_retry = state.action_notice().expect("notice").message.clone();

        assert!(after_approval.contains("시작됨 1건"), "{after_approval}");
        for text in [after_approval, after_retry] {
            assert!(text.contains("되돌리고 다시 시도"), "{text}");
            assert!(text.contains("start_session"), "{text}");
            assert!(text.contains("둘 이상일 때는 PM에게 새 계획"), "{text}");
            assert!(text.contains("자세히: raw server reason"), "{text}");
        }
    }

    #[test]
    fn switches_phase_and_language_for_workflow_refusal_notices() {
        let mut state = SwarmBatchesState::default();
        let (project, generation, _) = state
            .select_project(Some("proj-1".to_string()))
            .expect("select project");

        let pre_approval_err = DeskError::HttpStatus {
            status: 409,
            message: json!({"error": {"code": "composition_changed", "message": "changed before"}})
                .to_string(),
        };
        let _ = state.finish_decision(
            &project,
            "plan-1",
            SwarmBatchDecisionAction::Approve,
            generation,
            Err(pre_approval_err),
        );
        let pre_ko = state.action_notice().expect("pre ko").message.clone();
        assert!(pre_ko.contains("되돌리고 다시 승인"), "{pre_ko}");
        assert!(!pre_ko.contains("start_session"), "{pre_ko}");
        assert!(pre_ko.ends_with("자세히: changed before"), "{pre_ko}");

        assert!(state.set_display_lang(NaraDisplayLang::En));
        assert!(!state.set_display_lang(NaraDisplayLang::En));
        let pre_en = state.action_notice().expect("pre en").message.clone();
        assert!(
            pre_en.contains("Restore the workflow file and approve again"),
            "{pre_en}"
        );
        assert!(!pre_en.contains("start_session"), "{pre_en}");
        assert!(pre_en.ends_with("Details: changed before"), "{pre_en}");

        let retry_err = DeskError::HttpStatus {
            status: 409,
            message: json!({"code": "composition_changed", "message": "changed on retry"})
                .to_string(),
        };
        let _ = state.finish_retry(&project, "plan-1", generation, Err(retry_err));
        let retry_en = state.action_notice().expect("retry en").message.clone();
        assert!(
            retry_en.contains("Restore the file and try again"),
            "{retry_en}"
        );
        assert!(retry_en.contains("start_session"), "{retry_en}");
        assert!(retry_en.contains("two or more changes"), "{retry_en}");
        assert!(
            retry_en.ends_with("Details: changed on retry"),
            "{retry_en}"
        );

        assert!(state.set_display_lang(NaraDisplayLang::Ko));
        let retry_ko = state.action_notice().expect("retry ko").message.clone();
        assert!(retry_ko.contains("되돌리고 다시 시도"), "{retry_ko}");
        assert!(retry_ko.contains("start_session"), "{retry_ko}");
        assert!(retry_ko.ends_with("자세히: changed on retry"), "{retry_ko}");

        let _ = state.finish_decision(
            &project,
            "plan-1",
            SwarmBatchDecisionAction::Approve,
            generation,
            Err(DeskError::HttpStatus {
                status: 403,
                message: "forbidden".to_string(),
            }),
        );
        let non_refusal = state.action_notice().expect("non refusal").message.clone();
        assert!(state.set_display_lang(NaraDisplayLang::En));
        assert_eq!(
            state.action_notice().expect("still non refusal").message,
            non_refusal
        );
    }
}
