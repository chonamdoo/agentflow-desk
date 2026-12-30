use std::sync::Arc;

use gpui::{IntoElement, ParentElement, ScrollHandle, Styled, div, px, rgb};

use super::{centered_scroll, gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{ThemePalette, space, type_scale};
use crate::ui_components::nara::{
    QuestionDockCallbacks, QuestionDockDraft, QuestionDockEditLock, QuestionDockKey,
    QuestionDockOption, QuestionDockPayload, QuestionDockPrompt, QuestionDockRenderProps,
    QuestionDockSource, render_question_closed_notice, render_question_dock,
};

const SOURCES: &[&str] = &["desk-ui-kit/src/nara/question_dock.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(QuestionDock, SOURCES;
    "typical", Typical, typical, || sv(&["어떤 방식으로 검증할까요?", "단위 시험만"]), None;
    "compact-scroll", Dense, compact_scroll, || sv(&["어떤 방식으로 검증할까요?", "선택지 6"]), None;
);

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let theme = fx.theme;
    let palette = ThemePalette::for_mode(theme);
    let scroll = ScrollHandle::new();
    let dock_scroll = ScrollHandle::new();
    Box::new(move || {
        let payload = QuestionDockPayload {
            key: QuestionDockKey::Respond {
                session_id: "sess-demo".to_string(),
                request_id: "req-demo".to_string(),
            },
            source: QuestionDockSource::Respond {
                inbox_id: "inbox-demo".to_string(),
                request_id: "req-demo".to_string(),
                item_id: "item-demo".to_string(),
            },
            title: Some("검증 방식 선택".to_string()),
            questions: vec![QuestionDockPrompt {
                id: "q1".to_string(),
                question: "어떤 방식으로 검증할까요?".to_string(),
                multi_select: false,
                allow_free_text: true,
                options: vec![
                    QuestionDockOption {
                        id: "opt-unit".to_string(),
                        label: "단위 시험만".to_string(),
                        description: Some("빠르게 기본 동작을 확인합니다.".to_string()),
                        recommended: true,
                    },
                    QuestionDockOption {
                        id: "opt-full".to_string(),
                        label: "전체 게이트".to_string(),
                        description: Some("정적 검사와 화면 게이트를 함께 실행합니다.".to_string()),
                        recommended: false,
                    },
                ],
            }],
            turn_active: true,
        };
        let draft = QuestionDockDraft::default();
        let composer_input = div()
            .w_full()
            .px(px(space::S3U))
            .py(px(space::S2U))
            .text_size(px(type_scale::UI))
            .text_color(rgb(palette.fg3))
            .child("직접 답변을 입력할 수 있습니다.")
            .into_any_element();
        let dock = render_question_dock(QuestionDockRenderProps {
            payload: &payload,
            draft: &draft,
            lock: QuestionDockEditLock::Open,
            is_submitting: false,
            window_height: 720.0,
            show_numeric_shortcuts: true,
            scroll_handle: &dock_scroll,
            card_focus_handle: None,
            input_focus_handle: None,
            composer_input_slot: composer_input,
            callbacks: QuestionDockCallbacks {
                on_toggle_option: Arc::new(|_| {}),
                on_step: Arc::new(|_| {}),
                on_toggle_collapse: Arc::new(|| {}),
                on_submit: Arc::new(|| {}),
                on_stop: None,
            },
            palette,
        });
        let content = div()
            .w_full()
            .max_w(px(640.0))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(dock)
            .child(render_question_closed_notice(palette));
        centered_scroll("gallery-question-dock-scroll", &scroll, theme, content)
    })
}

fn compact_scroll(fx: &mut FixtureCx) -> GalleryView {
    let theme = fx.theme;
    let palette = ThemePalette::for_mode(theme);
    let dock_scroll = ScrollHandle::new();
    Box::new(move || {
        let options = (1..=6)
            .map(|n| QuestionDockOption {
                id: format!("opt-{n}"),
                label: format!("선택지 {n}"),
                description: Some("긴 설명 문구를 포함한 선택지입니다.".to_string()),
                recommended: n == 1,
            })
            .collect();
        let payload = QuestionDockPayload {
            key: QuestionDockKey::Respond {
                session_id: "sess-compact".to_string(),
                request_id: "req-compact".to_string(),
            },
            source: QuestionDockSource::Respond {
                inbox_id: "inbox-compact".to_string(),
                request_id: "req-compact".to_string(),
                item_id: "item-compact".to_string(),
            },
            title: Some("작은 창 스크롤 검증".to_string()),
            questions: vec![QuestionDockPrompt {
                id: "q-compact".to_string(),
                question: "어떤 방식으로 검증할까요?".to_string(),
                multi_select: false,
                allow_free_text: true,
                options,
            }],
            turn_active: true,
        };
        let draft = QuestionDockDraft::default();
        let composer_input = div()
            .w_full()
            .text_size(px(type_scale::UI))
            .text_color(rgb(palette.fg3))
            .child("기타 답변")
            .into_any_element();
        let dock = render_question_dock(QuestionDockRenderProps {
            payload: &payload,
            draft: &draft,
            lock: QuestionDockEditLock::Open,
            is_submitting: false,
            window_height: 380.0,
            show_numeric_shortcuts: true,
            scroll_handle: &dock_scroll,
            card_focus_handle: None,
            input_focus_handle: None,
            composer_input_slot: composer_input,
            callbacks: QuestionDockCallbacks {
                on_toggle_option: Arc::new(|_| {}),
                on_step: Arc::new(|_| {}),
                on_toggle_collapse: Arc::new(|| {}),
                on_submit: Arc::new(|| {}),
                on_stop: None,
            },
            palette,
        });
        let composer = div()
            .w_full()
            .h(px(crate::theme::component_size::COMPOSER_MIN_HEIGHT))
            .flex_shrink_0()
            .rounded(px(crate::theme::radius::XL))
            .bg(rgb(palette.nara_lift()))
            .px(px(space::S4U))
            .py(px(space::S3U))
            .text_size(px(type_scale::UI))
            .text_color(rgb(palette.fg3))
            .child("메시지 입력");
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_end()
            .gap(px(space::S2U))
            .bg(rgb(palette.bg))
            .p(px(space::S2U))
            .child(dock)
            .child(composer)
            .into_any_element()
    })
}
