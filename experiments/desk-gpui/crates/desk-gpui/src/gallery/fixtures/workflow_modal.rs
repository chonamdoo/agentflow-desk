use std::sync::Arc;

use desk_protocol::{
    HostMode, WorkflowDefinitionBody, WorkflowDefinitionRecord, WorkflowStepKind,
    WorkflowTriggerSpec,
};
use gpui::{AppContext, IntoElement};

use super::{gallery_entries, sv};
use crate::features::workflows::workflow_modal::{
    WORKFLOW_SKILL_CANDIDATES, WorkflowModal, WorkflowTriggerChoice,
};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};

const SOURCES: &[&str] = &["features/workflows/workflow_modal.rs"];
const LONG_ERROR_MSG: &str = "https://ci.internal.example.com/pipelines/nightly-audit/workflows/schema-validation.json 검증 단계에서 필수 필드가 누락되었습니다.";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(WorkflowModal, SOURCES;
    "typical", Typical, typical, || sv(&["새 다단계 워크플로우 만들기", "수동 실행", "id:wf-trigger-section", "id:wf-skills-section", "!text:+ AI 단계 (ai)", "!text:+ 검토 (review)", "+ 코딩 작업 맡기기 (delegate_af)"]), None;
    "capability-hidden", Typical, capability_hidden, || sv(&["새 다단계 워크플로우 만들기", "워크플로우 저장", "!id:wf-trigger-section", "!id:wf-cron-field", "!id:wf-skills-section", "!text:+ AI 단계 (ai)", "!text:+ 검토 (review)", "!text:+ 코딩 작업 맡기기 (delegate_af)"]), None;
    "edit-dense", Dense, edit_dense, || sv(&["다단계 워크플로우 편집", "주기 스케줄", "자동 완료 검증", "id:wf-cron-field"]), None;
    "blocked", Blocked, blocked, || sv(&["새 다단계 워크플로우 만들기", "E-Stop 상태에서는 저장할 수 없습니다."]), None;
    "long-text", LongText, long_text, || sv(&["새 다단계 워크플로우 만들기", LONG_ERROR_MSG]), None;
);

fn typical(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state
            .reset_for_bot("bot-pm".into(), None, HostMode::Normal, false);
        m.state
            .name_composer
            .replace_text_in_range(None, "주간 변경 요약");
        m.state
            .desc_composer
            .replace_text_in_range(None, "PR과 테스트 상태를 정리합니다.");
        m.state.skill_ids = vec![WORKFLOW_SKILL_CANDIDATES[0].into()];
    })
}

fn capability_hidden(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state
            .set_capabilities(Some(super::adr35_section5_disabled_caps()));
        m.state
            .reset_for_bot("bot-pm".into(), None, HostMode::Normal, false);
        m.state.trigger_choice = WorkflowTriggerChoice::Schedule;
        m.state
            .name_composer
            .replace_text_in_range(None, "숨김 검증 흐름");
    })
}

fn edit_dense(fx: &mut FixtureCx) -> GalleryView {
    let record = WorkflowDefinitionRecord {
        workflow_id: "wf-nightly".into(),
        bot_id: "bot-pm".into(),
        version: 2,
        name: "야간 품질 점검".into(),
        description: "매일 밤 lint와 테스트를 점검합니다.".into(),
        enabled: true,
        trigger: WorkflowTriggerSpec::Schedule {
            cron: "0 23 * * 1-5".into(),
            timezone: Some("Asia/Seoul".into()),
        },
        skill_ids: vec![
            WORKFLOW_SKILL_CANDIDATES[0].into(),
            WORKFLOW_SKILL_CANDIDATES[2].into(),
        ],
        definition: WorkflowDefinitionBody {
            workflow_id: "wf-nightly".into(),
            version: 2,
            bot_id: "bot-pm".into(),
            name: Some("야간 품질 점검".into()),
            steps: vec![
                WorkflowStepKind::Check.default_step_json(0),
                WorkflowStepKind::DelegateAf.default_step_json(1),
                WorkflowStepKind::AskOwner.default_step_json(2),
            ],
            ..Default::default()
        },
        ..Default::default()
    };
    modal_view(fx, move |m| {
        m.state
            .reset_for_bot("bot-pm".into(), Some(&record), HostMode::Normal, false);
        m.state.trigger_choice = WorkflowTriggerChoice::Schedule;
    })
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state
            .reset_for_bot("bot-pm".into(), None, HostMode::BootHold, true);
        m.state.error_message = Some("E-Stop 상태에서는 저장할 수 없습니다.".into());
    })
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state
            .reset_for_bot("bot-pm".into(), None, HostMode::Normal, false);
        m.state.add_step(WorkflowStepKind::DelegateAf);
        m.state.error_message = Some(LONG_ERROR_MSG.into());
    })
}

fn modal_view(
    fx: &mut FixtureCx,
    configure: impl FnOnce(&mut WorkflowModal) + 'static,
) -> GalleryView {
    let theme = fx.theme;
    let modal = fx.app.new(|cx| {
        let mut modal = WorkflowModal::new(cx, Arc::new(|_| {}), Arc::new(|| {}));
        modal.theme_mode = theme;
        modal
            .state
            .set_capabilities(Some(super::all_available_caps()));
        configure(&mut modal);
        modal
    });
    Box::new(move || modal.clone().into_any_element())
}
