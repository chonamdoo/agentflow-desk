use std::rc::Rc;

use desk_protocol::{
    SelfImprovementLesson, SelfImprovementProjectState, SelfImprovementProposal,
    SelfImprovementSettings,
};
use gpui::{ParentElement, ScrollHandle, Styled, div, px};

use super::{centered_scroll, gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{ThemePalette, space};
use crate::ui_components::self_improvement::{
    SELF_IMPROVEMENT_CAPTURE_TITLE, SELF_IMPROVEMENT_CARD_TITLE, SelfImprovementLessonAddView,
    SelfImprovementSectionActions, lesson_add_block_reason,
    render_self_improvement_project_section, render_self_improvement_settings_card,
};

const SOURCES: &[&str] = &["ui_components/self_improvement.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(SelfImprovement, SOURCES;
    "typical", Typical, typical, || sv(&[SELF_IMPROVEMENT_CARD_TITLE, SELF_IMPROVEMENT_CAPTURE_TITLE, "설정 켜짐", "자기 개선 초안 및 교훈", "기록된 교훈"]), None;
    "empty", Empty, empty, || sv(&[SELF_IMPROVEMENT_CARD_TITLE, "설정 미확인", "아직 정리된 개선 초안이 없습니다.", "저장된 리뷰 교훈이 없습니다."]), None;
    "dense", Dense, dense, || sv(&["기반 설계 확인", "검증 기준 참고", "경험 초안", "스킬 정리 제안"]), None;
    "blocked", Blocked, blocked, || sv(&[SELF_IMPROVEMENT_CARD_TITLE, "판정 보류", "설정 저장에 실패했습니다: 서버 연결이 끊어졌습니다."]), None;
    "long-text", LongText, long_text, || sv(&[SELF_IMPROVEMENT_CARD_TITLE, "자기 개선 초안 및 교훈"]), None;
);

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let props = [
        (
            "defect_or_design_change",
            "상태 변경 전 계약 검증을 먼저 실행합니다.",
            true,
        ),
        (
            "gate_first_note",
            "린트와 단위 테스트를 커밋 직전에 함께 확인합니다.",
            true,
        ),
    ];
    view(
        fx,
        Some((true, false, None)),
        &props,
        &["변경 후 gallery-gate와 clippy를 함께 통과시킵니다."],
    )
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    view(fx, None, &[], &[])
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    let props = [
        (
            "defect_or_design_change",
            "프로토콜 필드 추가 시 스키마 재생성을 함께 실행합니다.",
            true,
        ),
        (
            "gate_first_note",
            "유닛 테스트 먼저 작성 후 구현을 진행합니다.",
            true,
        ),
        (
            "lx_experience_draft",
            "스크롤 뷰포트 내부에 최대 폭 컬럼을 배치합니다.",
            true,
        ),
        (
            "subtract_lx_skill",
            "중복되는 보조 규칙 문서를 정리 대상으로 표시합니다.",
            true,
        ),
    ];
    let lessons = [
        "변경한 파일만 rustfmt 검사를 통과시킵니다.",
        "테마 토큰이 있는 자리에는 raw px 값을 쓰지 않습니다.",
        "리뷰 라운드는 최대 3회 안에서 수렴시킵니다.",
    ];
    view(fx, Some((true, false, None)), &props, &lessons)
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    let props = [(
        "lx_experience_draft",
        "관측 모델 정보가 비어 있어 확인 대기로 표시된 초안입니다.",
        false,
    )];
    view(
        fx,
        Some((
            false,
            true,
            Some("설정 저장에 실패했습니다: 서버 연결이 끊어졌습니다."),
        )),
        &props,
        &[],
    )
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    let props = [(
        "defect_or_design_change",
        "좁은 창과 넓은 창 모두에서 긴 한국어 문장과 경로 문자열 /Users/demo/workspace/agentflow-desk/experiments/desk-gpui 가 넘치지 않고 줄바꿈되는지 확인합니다.",
        true,
    )];
    let lessons = [
        "긴 교훈 문장이 있을 때도 잊기 버튼과 한 줄에 겹치지 않고 안전하게 줄바꿈되는지 확인합니다.",
    ];
    view(fx, Some((true, false, None)), &props, &lessons)
}

fn view(
    fx: &mut FixtureCx,
    cfg: Option<(bool, bool, Option<&'static str>)>,
    props: &[(&str, &str, bool)],
    lessons: &[&str],
) -> GalleryView {
    let (capture, busy, error) = cfg.unwrap_or((false, false, None));
    let settings = cfg.map(|_| SelfImprovementSettings {
        enabled: true,
        capture_review_lessons: capture,
        proposal_mode: "draft_only".into(),
    });
    let state = SelfImprovementProjectState {
        project_id: "proj-demo".into(),
        settings: settings.clone().unwrap_or_default(),
        proposals: props
            .iter()
            .enumerate()
            .map(|(i, (kind, text, ok))| SelfImprovementProposal {
                id: format!("p-{i}"),
                project_id: "proj-demo".into(),
                kind: (*kind).into(),
                status: "proposed".into(),
                lesson: (*text).into(),
                remove_when: "5회 연속 통과".into(),
                model_observed: ok.then(|| "claude".into()),
                review_status: if *ok { "confirmed" } else { "inconclusive" }.into(),
                ..Default::default()
            })
            .collect(),
        lessons: lessons
            .iter()
            .enumerate()
            .map(|(i, text)| SelfImprovementLesson {
                id: format!("l-{i}"),
                project_id: "proj-demo".into(),
                key: format!("l-{i}"),
                text: (*text).into(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let (theme, palette, scroll) = (
        fx.theme,
        ThemePalette::for_mode(fx.theme),
        ScrollHandle::new(),
    );
    let actions = SelfImprovementSectionActions {
        on_refresh: Rc::new(|_, _| {}),
        on_dismiss_proposal: Rc::new(|_, _, _| {}),
        on_copy_draft: Rc::new(|_, _, _| {}),
        on_forget_lesson: Rc::new(|_, _, _| {}),
        on_toggle_lesson_add: Rc::new(|_, _| {}),
        on_submit_lesson_add: Rc::new(|_, _| {}),
        on_cancel_lesson_add: Rc::new(|_, _| {}),
    };
    let lesson_block = lesson_add_block_reason(settings.as_ref(), error.is_some(), false, false);
    Box::new(move || {
        let stack = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S4U))
            .child(render_self_improvement_settings_card(
                settings.as_ref(),
                busy,
                error,
                palette,
                |_, _, _| {},
                |_, _, _| {},
            ))
            .child(render_self_improvement_project_section(
                &state,
                SelfImprovementLessonAddView {
                    open: false,
                    busy: false,
                    can_submit: false,
                    char_count: 0,
                    block_reason: lesson_block,
                    error: None,
                    notice: None,
                    input: None,
                    draft_preview: None,
                },
                palette,
                &actions,
            ));
        centered_scroll("gallery-self-improvement-scroll", &scroll, theme, stack)
    })
}
