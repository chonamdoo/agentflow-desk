use desk_protocol::{
    DeskClient, DeskError, PatchBotWorkflowRequest, WorkflowDefinitionRecord, WorkflowTriggerSpec,
};
use gpui::Context;
use serde_json::{Value, json};

use super::workflow_modal::{WorkflowModal, WorkflowModalState, WorkflowTriggerChoice};
use crate::composer::ComposerBuffer;

const BRANCHES: [&str; 2] = ["thenNextIndex", "elseNextIndex"];
const BRANCH_GONE: &str = "분기 대상은 현재 단계보다 뒤의 단계여야 합니다. 저장하지 않고 닫으면 이전 단계가 그대로 남습니다.";
pub(super) const NEW_BRANCH_GONE: &str =
    "분기 단계가 가리키던 단계가 없어졌습니다. 분기 단계를 지우고 다시 더해 주세요.";

fn branch_goal(step: &Value, branch: &str) -> Option<usize> {
    usize::try_from(step.get(branch)?.as_u64()?).ok()
}

fn is_rule(step: &Value) -> bool {
    step.get("kind").and_then(Value::as_str) == Some("decide_rule")
}

pub(super) fn keep_branch_goals(
    steps: &mut [Value],
    came_from: &[Option<usize>],
    steps_before: usize,
) {
    let end = steps.len();
    for (index, (step, was)) in steps.iter_mut().zip(came_from).enumerate() {
        let Some(was) = was.filter(|_| is_rule(step)) else {
            continue;
        };
        for branch in BRANCHES {
            let goal = branch_goal(step, branch)
                .filter(|goal| *goal > was && *goal <= steps_before)
                .and_then(|goal| {
                    if goal == steps_before {
                        Some(end)
                    } else {
                        came_from.iter().position(|from| *from == Some(goal))
                    }
                })
                .filter(|goal| *goal > index);
            step[branch] = json!(goal);
        }
    }
}

pub(super) fn check_branch_goals(steps: &[Value], gone: &str) -> Result<(), String> {
    let valid = steps.iter().enumerate().all(|(index, step)| {
        !is_rule(step)
            || BRANCHES.iter().all(|branch| {
                branch_goal(step, branch).is_some_and(|goal| goal > index && goal <= steps.len())
            })
    });
    if valid { Ok(()) } else { Err(gone.to_string()) }
}

pub(super) fn untouched(field: &ComposerBuffer, saved: &str) -> bool {
    let mut shown = ComposerBuffer::with_max_bytes(field.max_bytes());
    shown.replace_text_in_range(None, saved);
    shown.text() == field.text()
}

impl WorkflowModalState {
    fn trigger_untouched(&self, saved: &WorkflowTriggerSpec) -> bool {
        match (self.trigger_choice, saved) {
            (WorkflowTriggerChoice::Manual, WorkflowTriggerSpec::Manual)
            | (WorkflowTriggerChoice::Watch, WorkflowTriggerSpec::Watch { .. })
            | (WorkflowTriggerChoice::Event, WorkflowTriggerSpec::Event { .. }) => true,
            (WorkflowTriggerChoice::Schedule, WorkflowTriggerSpec::Schedule { cron, .. }) => {
                untouched(&self.cron_composer, cron)
            }
            _ => false,
        }
    }

    fn changed_trigger(
        &self,
        saved: &WorkflowTriggerSpec,
    ) -> Result<Option<WorkflowTriggerSpec>, String> {
        if !self.triggers_skills_available() || self.trigger_untouched(saved) {
            return Ok(None);
        }
        let mut next = self.picked_trigger()?;
        if let (
            WorkflowTriggerSpec::Schedule { timezone, .. },
            WorkflowTriggerSpec::Schedule { timezone: kept, .. },
        ) = (&mut next, saved)
        {
            timezone.clone_from(kept);
        }
        Ok(Some(next))
    }

    pub(super) fn edits(
        &self,
        saved: &WorkflowDefinitionRecord,
    ) -> Result<PatchBotWorkflowRequest, String> {
        let steps_changed = self.steps != saved.definition.steps;
        if steps_changed {
            check_branch_goals(&self.steps, BRANCH_GONE)?;
        }
        let typed = |field: &ComposerBuffer, saved: &str| {
            (!untouched(field, saved)).then(|| field.text().trim().to_string())
        };
        Ok(PatchBotWorkflowRequest {
            name: typed(&self.name_composer, &saved.name),
            description: typed(&self.desc_composer, &saved.description),
            enabled: None,
            trigger: self.changed_trigger(&saved.trigger)?,
            skill_ids: (self.triggers_skills_available() && self.skill_ids != saved.skill_ids)
                .then(|| self.skill_ids.clone()),
            steps: steps_changed.then(|| self.steps.clone()),
        })
    }

    pub(crate) fn adopt_latest(&mut self, latest: &WorkflowDefinitionRecord) {
        self.apply_step_note_to_selected();
        let mine = self.clone();
        let Some(saved) = &mine.saved else {
            return;
        };
        self.reset_for_bot(
            mine.bot_id.clone(),
            Some(latest),
            mine.host_mode,
            mine.estop_active,
        );
        if !untouched(&mine.name_composer, &saved.name) {
            self.name_composer = mine.name_composer.clone();
        }
        if !untouched(&mine.desc_composer, &saved.description) {
            self.desc_composer = mine.desc_composer.clone();
        }
        if !mine.trigger_untouched(&saved.trigger) {
            self.trigger_choice = mine.trigger_choice;
            self.cron_composer = mine.cron_composer.clone();
        }
        if mine.skill_ids != saved.skill_ids {
            self.skill_ids = mine.skill_ids.clone();
        }
        if mine.steps != saved.definition.steps {
            self.steps = mine.steps.clone();
        }
        self.active_field = mine.active_field;
        self.selected_step_idx = mine.selected_step_idx.min(self.steps.len() - 1);
        self.sync_step_note_from_selected();
    }
}

impl WorkflowModal {
    pub(crate) fn show_clash(
        &mut self,
        latest: &WorkflowDefinitionRecord,
        labels: &[&str],
        cx: &mut Context<Self>,
    ) {
        let open = self.state.saved.as_ref().map(|saved| &saved.workflow_id);
        if open != Some(&latest.workflow_id) {
            return;
        }
        self.state.adopt_latest(latest);
        self.state.error_message = Some(format!(
            "편집하는 동안 다른 곳에서 {} 값을 바꿨습니다. 아직 저장하지 않았습니다. 내용을 확인하고 다시 저장하면 이 화면의 값으로 바뀝니다.",
            labels.join(", ")
        ));
        cx.notify();
    }
}

pub(crate) enum WorkflowEditOutcome {
    Saved,
    Clash {
        latest: Box<WorkflowDefinitionRecord>,
        labels: Vec<&'static str>,
    },
}

fn changed_elsewhere(
    saved: &WorkflowDefinitionRecord,
    latest: &WorkflowDefinitionRecord,
    edits: &PatchBotWorkflowRequest,
) -> Vec<&'static str> {
    fn clash<T: PartialEq>(mine: Option<&T>, saved: &T, latest: &T) -> bool {
        mine.is_some_and(|mine| latest != saved && latest != mine)
    }
    [
        (
            clash(edits.name.as_ref(), &saved.name, &latest.name),
            "이름",
        ),
        (
            clash(
                edits.description.as_ref(),
                &saved.description,
                &latest.description,
            ),
            "설명",
        ),
        (
            clash(edits.trigger.as_ref(), &saved.trigger, &latest.trigger),
            "시작 조건",
        ),
        (
            clash(
                edits.skill_ids.as_ref(),
                &saved.skill_ids,
                &latest.skill_ids,
            ),
            "스킬",
        ),
        (
            clash(
                edits.steps.as_ref(),
                &saved.definition.steps,
                &latest.definition.steps,
            ),
            "단계",
        ),
    ]
    .into_iter()
    .filter_map(|(clash, label)| clash.then_some(label))
    .collect()
}

pub(crate) async fn send_workflow_edits(
    client: &DeskClient,
    saved: &WorkflowDefinitionRecord,
    edits: &PatchBotWorkflowRequest,
) -> Result<WorkflowEditOutcome, DeskError> {
    if edits == &PatchBotWorkflowRequest::default() {
        return Ok(WorkflowEditOutcome::Saved);
    }
    let latest = client
        .get_bot_workflow(&saved.bot_id, &saved.workflow_id)
        .await?;
    let labels = changed_elsewhere(saved, &latest, edits);
    if !labels.is_empty() {
        return Ok(WorkflowEditOutcome::Clash {
            latest: Box::new(latest),
            labels,
        });
    }
    client
        .patch_bot_workflow(&saved.bot_id, &saved.workflow_id, edits)
        .await?;
    Ok(WorkflowEditOutcome::Saved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::workflows::workflow_modal::WorkflowSavePayload;
    use desk_protocol::{
        CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState, HostMode,
        WorkflowDefinitionBody, WorkflowStepKind,
    };

    fn record(trigger: WorkflowTriggerSpec, steps: Vec<Value>) -> WorkflowDefinitionRecord {
        WorkflowDefinitionRecord {
            workflow_id: "wf-1".into(),
            bot_id: "bot-1".into(),
            name: "이름".into(),
            description: "설명".into(),
            enabled: true,
            trigger,
            skill_ids: vec!["skill-not-in-the-app".into()],
            definition: WorkflowDefinitionBody {
                steps,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn ask(name: &str) -> Value {
        json!({"kind": "ask_owner", "stepName": name, "question": format!(" {name} \n"), "later": 1})
    }

    fn rule(then: usize, other: usize) -> Value {
        json!({"kind": "decide_rule", "stepName": "rule", "thenNextIndex": then, "elseNextIndex": other})
    }

    fn opened(saved: &WorkflowDefinitionRecord, host_mode: HostMode) -> WorkflowModalState {
        let mut state = WorkflowModalState::default();
        state.set_capabilities(Some(Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: [
                CapabilityId::BotsWorkflowHandoffSteps,
                CapabilityId::BotsWorkflowTriggersSkills,
            ]
            .into_iter()
            .map(|id| (id.id().to_string(), CapabilityState::Available))
            .collect(),
            ..Default::default()
        }));
        state.reset_for_bot("bot-1".into(), Some(saved), host_mode, false);
        state
    }

    fn patch(state: &mut WorkflowModalState) -> Result<PatchBotWorkflowRequest, String> {
        match state.build_payload()? {
            WorkflowSavePayload::Patch { patch, .. } => Ok(patch),
            WorkflowSavePayload::Create { .. } => panic!("expected an edit"),
        }
    }

    fn typed(text: &str) -> ComposerBuffer {
        let mut field = ComposerBuffer::new();
        field.replace_text_in_range(None, text);
        field
    }

    #[test]
    fn an_edit_sends_only_what_the_person_changed() {
        for trigger in [
            WorkflowTriggerSpec::Manual,
            WorkflowTriggerSpec::Watch {
                watch_id: "mine".into(),
            },
            WorkflowTriggerSpec::Event {
                event: "release".into(),
            },
            WorkflowTriggerSpec::Schedule {
                cron: "0 7 * * *".into(),
                timezone: Some("America/New_York".into()),
            },
        ] {
            let saved = record(trigger, vec![ask("a"), ask("b")]);
            let mut state = opened(&saved, HostMode::BootHold);
            assert_eq!(patch(&mut state), Ok(PatchBotWorkflowRequest::default()));
            state.name_composer = typed("새 이름");
            assert_eq!(
                patch(&mut state),
                Ok(PatchBotWorkflowRequest {
                    name: Some("새 이름".into()),
                    ..Default::default()
                })
            );
        }
    }

    #[test]
    fn a_new_schedule_keeps_the_saved_timezone() {
        let saved = record(
            WorkflowTriggerSpec::Schedule {
                cron: "0 7 * * *".into(),
                timezone: Some("America/New_York".into()),
            },
            vec![ask("a")],
        );
        let mut state = opened(&saved, HostMode::Normal);
        state.cron_composer = typed("30 8 * * *");
        assert_eq!(
            patch(&mut state).expect("edit").trigger,
            Some(WorkflowTriggerSpec::Schedule {
                cron: "30 8 * * *".into(),
                timezone: Some("America/New_York".into()),
            })
        );
    }

    #[test]
    fn branches_follow_their_steps() {
        let saved = record(
            WorkflowTriggerSpec::Manual,
            vec![ask("start"), rule(2, 4), ask("yes"), ask("no")],
        );
        let after = |change: fn(&mut WorkflowModalState)| {
            let mut state = opened(&saved, HostMode::Normal);
            change(&mut state);
            let at = state.steps.iter().position(is_rule).expect("rule");
            (
                at,
                BRANCHES.map(|branch| branch_goal(&state.steps[at], branch)),
                patch(&mut state).map(|patch| patch.steps.is_some()),
            )
        };
        assert_eq!(
            after(|state| state.move_step(2, 1)),
            (1, [Some(3), Some(4)], Ok(true))
        );
        assert_eq!(
            after(|state| state.move_step(1, -1)),
            (0, [Some(2), Some(4)], Ok(true))
        );
        assert_eq!(
            after(|state| state.remove_step(0)),
            (0, [Some(1), Some(3)], Ok(true))
        );
        assert_eq!(
            after(|state| state.add_step(WorkflowStepKind::AskOwner)),
            (1, [Some(2), Some(5)], Ok(true))
        );
        let lost: [fn(&mut WorkflowModalState); 2] =
            [|state| state.remove_step(2), |state| state.move_step(1, 1)];
        for change in lost {
            let (_, goals, sent) = after(change);
            assert_eq!(goals[0], None);
            assert_eq!(sent, Err(BRANCH_GONE.to_string()));
        }
    }

    #[test]
    fn a_step_that_must_run_is_not_skipped_by_a_branch_to_the_end() {
        let saved = record(
            WorkflowTriggerSpec::Manual,
            vec![ask("start"), rule(2, 4), ask("yes"), ask("no")],
        );
        for (kind, end) in [
            (WorkflowStepKind::Check, 4),
            (WorkflowStepKind::DelegateAf, 4),
            (WorkflowStepKind::File, 5),
        ] {
            let mut state = opened(&saved, HostMode::Normal);
            state.add_step(kind);
            assert_eq!(
                BRANCHES.map(|branch| branch_goal(&state.steps[1], branch)),
                [Some(2), Some(end)]
            );
            assert!(patch(&mut state).is_ok());
        }
    }

    #[test]
    fn a_new_workflow_is_not_sent_with_a_lost_branch() {
        let mut state = WorkflowModalState::default();
        state.reset_for_bot("bot-1".into(), None, HostMode::Normal, false);
        state.name_composer = typed("새 작업 흐름");
        state.steps = vec![rule(1, 2), ask("yes")];
        assert!(state.build_payload().is_ok());
        state.move_step(0, 1);
        assert_eq!(
            state.build_payload().map(|_| ()),
            Err(NEW_BRANCH_GONE.to_string())
        );
    }

    #[test]
    fn a_clash_keeps_what_was_typed_and_shows_the_rest_from_the_server() {
        let saved = record(WorkflowTriggerSpec::Manual, vec![ask("a"), ask("b")]);
        let mut state = opened(&saved, HostMode::Normal);
        state.name_composer = typed("내 이름");
        let mine = patch(&mut state).expect("edit");
        let latest = WorkflowDefinitionRecord {
            name: "다른 이름".into(),
            trigger: WorkflowTriggerSpec::Event {
                event: "release".into(),
            },
            ..record(WorkflowTriggerSpec::Manual, vec![ask("c")])
        };
        assert_eq!(changed_elsewhere(&saved, &latest, &mine), ["이름"]);
        state.selected_step_idx = 1;
        state.sync_step_note_from_selected();
        state.adopt_latest(&latest);
        assert_eq!(state.name_composer.text(), "내 이름");
        assert_eq!(state.trigger_choice, WorkflowTriggerChoice::Event);
        assert_eq!(state.steps, latest.definition.steps);
        assert_eq!(state.selected_step_idx, 0);
        assert_eq!(patch(&mut state), Ok(mine.clone()));
        assert!(changed_elsewhere(&latest, &latest, &mine).is_empty());
        let same = WorkflowDefinitionRecord {
            name: "내 이름".into(),
            ..saved.clone()
        };
        assert!(changed_elsewhere(&saved, &same, &mine).is_empty());
    }
}
