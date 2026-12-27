use std::sync::Arc;

use gpui::{IntoElement, ParentElement, ScrollHandle, Styled, div, px};

use super::{centered_scroll, gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::project_home_confirm::{
    PreSendBarCallbacks, PreSendReadiness, build_home_target_summary, render_pre_send_target_bar,
};
use crate::project_home_starters::{
    DraftProtectionCallbacks, DraftTargetKey, PendingStarterPrompt, ResumeSessionHint,
    StarterSpace, StarterSurfaceCallbacks, render_draft_protection_modal,
    render_home_starter_surface, render_project_starter_surface,
};
use crate::theme::{ThemePalette, space};

const SOURCES: &[&str] = &[
    "project_home_starters.rs",
    "project_home_confirm.rs",
    "previous_problem.rs",
];
const LONG_PROJECT: &str = "결제 서비스 정산 파이프라인 재구성 및 월말 마감 자동화 검증 프로젝트";
const LONG_DRAFT: &str = "지난주 배포 이후 월말 정산 배치가 두 번 연속 지연됐어요. 재시도 정책과 알림 기준을 함께 정리해서 이번 주 안에 PR로 올려 주세요.";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(ProjectHome, SOURCES;
    "typical", Typical, typical, || sv(&["글 다듬기", "할 일 정리하기", "프로젝트 이어가기"]), None;
    "dense", Dense, dense, || sv(&["결제 서비스", "이전 작업 문제 확인하기", "id:project-starter-problem-session-row"]), None;
    "blocked", Blocked, blocked, || sv(&["전체 정지 상태에서는 새 요청을 보낼 수 없어요. 초안은 그대로 유지돼요."]), None;
    "long-text", LongText, long_text, || sv(&[LONG_PROJECT, "이어서 하기", "id:home-starter-resume-row"]), None;
);

pub const MODAL_ENTRIES: &[GalleryEntry] = gallery_entries!(ProjectHomeDraftModal, SOURCES;
    "typical", Typical, modal_typical, || sv(&["현재 작성 중인 초안", "이어 붙이기", "덮어쓰기", "취소"]), None;
    "long-text", LongText, modal_long_text, || sv(&["현재 작성 중인 초안", LONG_DRAFT]), None;
);

fn callbacks() -> StarterSurfaceCallbacks {
    StarterSurfaceCallbacks {
        on_select_starter: Arc::new(|_, _, _| {}),
        on_resume_session: Some(Arc::new(|_, _, _| {})),
        on_hide_problem: Some(Arc::new(|_, _, _| {})),
        hide_problem_busy: false,
        on_undo_starter: None,
    }
}

fn bar_callbacks() -> PreSendBarCallbacks {
    PreSendBarCallbacks {
        on_change_target: Some(Arc::new(|_, _| {})),
        on_clear_target: None,
        on_toggle_evidence_panel: None,
        on_apply_suggestion: None,
        on_dismiss_suggestion: None,
    }
}

fn hint(title: &str) -> ResumeSessionHint {
    ResumeSessionHint {
        session_id: "sess-demo".to_string(),
        title: title.to_string(),
        subtitle: "어제 · 결제 서비스".to_string(),
    }
}

fn home_view(
    fx: &mut FixtureCx,
    readiness: PreSendReadiness,
    resume: Option<ResumeSessionHint>,
    width: f32,
) -> GalleryView {
    let (theme, palette, scroll) = (
        fx.theme,
        ThemePalette::for_mode(fx.theme),
        ScrollHandle::new(),
    );
    Box::new(move || {
        let summary = build_home_target_summary(None);
        let stack = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(render_home_starter_surface(
                StarterSpace {
                    width,
                    height: f32::from(scroll.bounds().size.height),
                    login_banner: false,
                },
                resume.as_ref(),
                None,
                &DraftTargetKey::Home,
                palette,
                callbacks(),
            ))
            .child(render_pre_send_target_bar(
                &summary,
                readiness,
                None,
                false,
                palette,
                bar_callbacks(),
            ));
        centered_scroll("gallery-project-home-scroll", &scroll, theme, stack)
    })
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    home_view(fx, PreSendReadiness::Ready, None, 900.0)
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    home_view(fx, PreSendReadiness::BlockedEstop, None, 640.0)
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    home_view(fx, PreSendReadiness::Ready, Some(hint(LONG_PROJECT)), 640.0)
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    let (theme, palette, scroll) = (
        fx.theme,
        ThemePalette::for_mode(fx.theme),
        ScrollHandle::new(),
    );
    Box::new(move || {
        let target = DraftTargetKey::Project("proj-pay".to_string());
        let resume = hint("환불 API 지연 원인 확인");
        let surface = render_project_starter_surface(
            &target,
            "결제 서비스",
            None,
            StarterSpace {
                width: 900.0,
                height: 0.0,
                login_banner: false,
            },
            (Some(&resume), None),
            palette,
            callbacks(),
        );
        centered_scroll("gallery-project-home-dense-scroll", &scroll, theme, surface)
    })
}

fn modal_view(fx: &mut FixtureCx, preview: &'static str) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let focus = fx.app.focus_handle();
    let actions = [
        fx.app.focus_handle(),
        fx.app.focus_handle(),
        fx.app.focus_handle(),
    ];
    Box::new(move || {
        let pending = PendingStarterPrompt {
            target: DraftTargetKey::Home,
            starter_title: "글 다듬기",
            prompt: "아래 글을 더 읽기 쉽게 다듬어 주세요.",
            existing_draft_preview: preview.to_string(),
            existing_text_empty: false,
            attachment_count: 1,
        };
        render_draft_protection_modal(
            &pending,
            &focus,
            &actions,
            palette,
            DraftProtectionCallbacks {
                on_append: Arc::new(|_, _| {}),
                on_overwrite: Arc::new(|_, _| {}),
                on_cancel: Arc::new(|_, _| {}),
            },
        )
        .into_any_element()
    })
}

fn modal_typical(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, "회의록 요약 초안")
}

fn modal_long_text(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, LONG_DRAFT)
}
