use desk_protocol::orchestration::swarm_batches::PlannedWorkflow;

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

pub fn explain_plan_refusal_ko(code: &str, raw: &str) -> Option<String> {
    let text = match code {
        "composition_changed" => {
            "계획을 만든 뒤 작업 흐름이 바뀌었거나 지워져 시작하지 않았어요. PM에게 새 계획을 요청해 주세요."
        }
        "composition_not_shown" => {
            "이 앱이 계획에 든 작업 흐름을 보여 주지 못해 승인하지 않았어요. 앱을 업데이트한 뒤 다시 승인해 주세요."
        }
        "composition_not_found" => {
            "계획에 적힌 작업 흐름을 찾지 못했어요. PM에게 새 계획을 요청해 주세요."
        }
        "composition_invalid" => {
            "계획에 적힌 작업 흐름을 지금은 쓸 수 없어요. 자세한 까닭을 확인한 뒤 PM에게 새 계획을 요청해 주세요."
        }
        "composition_needs_managed" => {
            "이 작업 흐름은 관리 모드로만 시작할 수 있어요. PM에게 다른 흐름으로 새 계획을 요청해 주세요."
        }
        _ => return None,
    };
    if raw.trim().is_empty() {
        return Some(text.to_string());
    }
    Some(format!("{text} 자세히: {}", raw.trim()))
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
        for (status, code, expected) in [
            (409, "composition_changed", "바뀌었거나 지워져"),
            (409, "composition_not_shown", "보여 주지 못해"),
            (400, "composition_not_found", "찾지 못했어요"),
            (400, "composition_invalid", "지금은 쓸 수 없어요"),
            (409, "composition_needs_managed", "관리 모드로만"),
        ] {
            let text = format_swarm_error_ko(&DeskError::HttpStatus {
                status,
                message: json!({"error": {"code": code, "message": "raw server reason"}})
                    .to_string(),
            });
            assert!(text.contains(expected), "{code}: {text}");
            assert!(
                text.ends_with("자세히: raw server reason"),
                "{code}: {text}"
            );
        }
        assert_eq!(explain_plan_refusal_ko("af_start_failed", "raw"), None);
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
            assert!(text.contains("바뀌었거나 지워져"), "{text}");
            assert!(text.contains("자세히: raw server reason"), "{text}");
        }
    }
}
