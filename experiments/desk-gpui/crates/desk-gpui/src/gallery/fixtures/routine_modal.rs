use std::sync::Arc;

use desk_protocol::{
    BotRoutineSummary, HostMode, WorkflowDefinitionBody, WorkflowDefinitionRecord,
};
use gpui::{AppContext, IntoElement};

use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::routine_modal::{RoutineModal, SchedulePresetMode};

const SOURCES: &[&str] = &["routine_modal.rs", "routine_modal/words.rs"];

const LONG_WORKFLOW_NAME: &str = "매우긴연결워크플로우이름-배포전회귀검증및보안감사파이프라인-01";
const LONG_WORKFLOW_LABEL: &str =
    "연결 흐름: 매우긴연결워크플로우이름-배포전회귀검증및보안감사파이프라인-01";
const LONG_ERR_MSG: &str = "https://ci.internal.example.com/pipelines/nightly-regression/summary.json 실행 주기를 확인해 주세요.";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(RoutineModal, SOURCES;
    "typical", Typical, typical, || sv(&["새 스케줄 만들기", "말로 적기", "아래 칸 채우기", "스케줄 저장", "취소"]), None;
    "edit-weekly", Dense, edit_weekly, || sv(&["스케줄 편집", "스케줄 수정", "스케줄 삭제"]), None;
    "blocked", Blocked, blocked, || sv(&["새 스케줄 만들기", "E-Stop 상태에서는 일정을 저장할 수 없습니다."]), None;
    "long-text", LongText, long_text, || sv(&["새 스케줄 만들기", LONG_WORKFLOW_LABEL, LONG_ERR_MSG]), None;
);

fn typical(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state
            .reset_for_bot("bot-pm".into(), None, Vec::new(), HostMode::Normal, false);
        m.state
            .title_composer
            .replace_text_in_range(None, "아침 스탠드업 요약");
        m.state
            .prompt_composer
            .replace_text_in_range(None, "어제 완료된 PR과 오늘 우선순위를 정리해 주세요.");
    })
}

fn edit_weekly(fx: &mut FixtureCx) -> GalleryView {
    let existing = BotRoutineSummary {
        routine_id: "rt-weekly".into(),
        trigger_kind: "cron".into(),
        state: "active".into(),
        watch_disabled: false,
        paused: Some(false),
        last_tick_result: Some("ok".into()),
        title: Some("주간 배포 점검".into()),
        prompt_md: Some("릴리즈 체크리스트와 테스트 결과를 점검합니다.".into()),
        cron: Some("0 9 * * 1,3,5".into()),
        schedule_mode: Some("weekly".into()),
        time_of_day: Some("09:00".into()),
        days_of_week: Some(vec!["mon".into(), "wed".into(), "fri".into()]),
        day_of_month: None,
        interval_minutes: None,
        interval_hours: None,
        timezone: Some("Asia/Seoul".into()),
        timezone_rule: None,
        next_run_at_ms: None,
        missed_policy: Some("skip".into()),
        max_catch_up: None,
        overlap_policy: Some("skip".into()),
        quiet_hours: None,
        critical: Some(true),
        skill_ids: None,
        workflow_id: None,
        meta: None,
    };
    modal_view(fx, move |m| {
        m.state.reset_for_bot(
            "bot-pm".into(),
            Some(&existing),
            Vec::new(),
            HostMode::Normal,
            false,
        );
        m.state.mode = SchedulePresetMode::Weekly;
    })
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state
            .reset_for_bot("bot-pm".into(), None, Vec::new(), HostMode::BootHold, true);
        m.state.error_message = Some("E-Stop 상태에서는 일정을 저장할 수 없습니다.".into());
    })
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    let wf = WorkflowDefinitionRecord {
        workflow_id: "wf-long".into(),
        bot_id: "bot-pm".into(),
        version: 1,
        name: LONG_WORKFLOW_NAME.into(),
        enabled: true,
        definition: WorkflowDefinitionBody {
            workflow_id: "wf-long".into(),
            version: 1,
            bot_id: "bot-pm".into(),
            name: Some(LONG_WORKFLOW_NAME.into()),
            ..Default::default()
        },
        ..Default::default()
    };
    modal_view(fx, move |m| {
        m.state
            .reset_for_bot("bot-pm".into(), None, vec![wf], HostMode::Normal, false);
        m.state.selected_workflow_id = Some("wf-long".into());
        m.state.quiet_hours_enabled = true;
        m.state.error_message = Some(LONG_ERR_MSG.into());
    })
}

fn modal_view(
    fx: &mut FixtureCx,
    configure: impl FnOnce(&mut RoutineModal) + 'static,
) -> GalleryView {
    let theme = fx.theme;
    let modal = fx.app.new(|cx| {
        let mut modal = RoutineModal::new(cx, Arc::new(|_| {}), Arc::new(|| {}));
        modal.theme_mode = theme;
        configure(&mut modal);
        modal
    });
    Box::new(move || modal.clone().into_any_element())
}
