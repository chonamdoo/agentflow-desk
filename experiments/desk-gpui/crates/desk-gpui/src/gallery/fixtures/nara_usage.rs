use gpui::{IntoElement, ParentElement, ScrollHandle, StatefulInteractiveElement, Styled, div, px};

use super::{card_panel, centered_scroll, gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{ThemePalette, nara_layout, space};
use crate::ui_components::nara::{
    NaraDisplayLang, NaraHistRow, NaraNumCard, PartState, nara_action_button,
    nara_hist_with_actions, nara_num_with_body,
};

const USAGE_SOURCES: &[&str] = &["desk-ui-kit/src/nara/work_parts.rs", "reports_pane.rs"];
const LONG_TITLE: &str =
    "긴도구제목-변경파일검토터미널출력브라우저실시간화면자동화예약실행점검항목입니다";

pub const USAGE_ENTRIES: &[GalleryEntry] = gallery_entries!(NaraUsage, USAGE_SOURCES;
    "typical", Typical, usage_typical, || sv(&["사용량 · 이력", "총 토큰", "감시 기록"]), None;
    "empty", Empty, usage_empty, || sv(&["사용량 · 이력", "값 없음"]), None;
    "dense", Dense, usage_dense, || sv(&["사용량 · 이력", "주간 한도", "감시 기록", "되돌리기"]), None;
    "long-text", LongText, usage_long_text, || sv(&[LONG_TITLE, "사용량 · 이력"]), None;
    "blocked", Blocked, usage_blocked, || sv(&["사용량 · 이력", "불러오지 못함"]), None;
    "busy", Busy, usage_busy, || sv(&["사용량 · 이력", "집계 갱신 중"]), None;
);

fn build_usage_view(
    fx: &mut FixtureCx,
    state: PartState,
    title: &'static str,
    dense: bool,
    focused: bool,
) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let theme = fx.theme;
    let scroll = ScrollHandle::new();
    Box::new(move || {
        let mut root = card_panel(palette, "사용량 · 이력").gap(px(space::S3U));
        let token_value = match state {
            PartState::Empty | PartState::Failed => None,
            _ => Some("120K".to_string()),
        };
        let metrics = div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap(px(space::S2_5U))
            .child(
                nara_num_with_body(
                    NaraNumCard {
                        label: "총 토큰".into(),
                        value: token_value,
                        unit: String::new(),
                        comparison: match state {
                            PartState::Empty => String::new(),
                            PartState::Running => "집계 갱신 중".into(),
                            PartState::Failed => "응답 오류".into(),
                            _ => "어제보다 4% 증가".into(),
                        },
                        limit_ratio: (!matches!(state, PartState::Empty | PartState::Failed))
                            .then_some(0.64),
                        measured_at: (!matches!(state, PartState::Empty | PartState::Failed))
                            .then(|| "14:00 측정".into()),
                        state,
                        lang: NaraDisplayLang::Ko,
                    },
                    focused,
                    None,
                    palette,
                )
                .flex_1()
                .min_w(px(nara_layout::HOST_ALERT_WIDTH_PX)),
            )
            .child(
                nara_num_with_body(
                    NaraNumCard {
                        label: "주간 한도".into(),
                        value: (!matches!(state, PartState::Empty | PartState::Failed))
                            .then(|| "64".to_string()),
                        unit: "%".into(),
                        comparison: match state {
                            PartState::Empty => String::new(),
                            PartState::Failed => "응답 오류".into(),
                            PartState::Running => "한도 조회 중".into(),
                            _ => "사용 중".into(),
                        },
                        limit_ratio: (!matches!(state, PartState::Empty | PartState::Failed))
                            .then_some(0.64),
                        measured_at: (!matches!(state, PartState::Empty | PartState::Failed))
                            .then(|| "14:00 측정".into()),
                        state,
                        lang: NaraDisplayLang::Ko,
                    },
                    false,
                    None,
                    palette,
                )
                .flex_1()
                .min_w(px(nara_layout::HOST_ALERT_WIDTH_PX)),
            );
        root = root.child(metrics);

        let mut hist_col =
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S2U))
                .child(nara_hist_with_actions(
                    NaraHistRow {
                        timestamp: if state == PartState::Empty {
                            String::new()
                        } else {
                            "14:00".into()
                        },
                        summary: title.into(),
                        actor: if state == PartState::Empty {
                            String::new()
                        } else {
                            "14턴".into()
                        },
                        revertable: false,
                        non_revert_reason: Some(if state == PartState::Empty {
                            "기록 없음".into()
                        } else {
                            "감시 기록".into()
                        }),
                        state,
                        lang: NaraDisplayLang::Ko,
                    },
                    focused,
                    None,
                    palette,
                ));

        if dense {
            hist_col = hist_col.child(nara_hist_with_actions(
                NaraHistRow {
                    timestamp: "13:20".into(),
                    summary: "예산 경고 임계값 변경".into(),
                    actor: "나".into(),
                    revertable: true,
                    non_revert_reason: None,
                    state: PartState::Idle,
                    lang: NaraDisplayLang::Ko,
                },
                false,
                Some(
                    nara_action_button("gallery-usage-undo", "되돌리기", false, false, palette)
                        .cursor_pointer()
                        .on_click(|_, window, _| {
                            window.refresh();
                        })
                        .into_any_element(),
                ),
                palette,
            ));
        }

        root = root.child(hist_col);
        centered_scroll("gallery-nara-usage", &scroll, theme, root)
    })
}

fn usage_typical(fx: &mut FixtureCx) -> GalleryView {
    build_usage_view(fx, PartState::Idle, "run-auth-check", false, false)
}

fn usage_empty(fx: &mut FixtureCx) -> GalleryView {
    build_usage_view(fx, PartState::Empty, "기록 없음", false, false)
}

fn usage_dense(fx: &mut FixtureCx) -> GalleryView {
    build_usage_view(fx, PartState::Done, "run-release-gate", true, true)
}

fn usage_long_text(fx: &mut FixtureCx) -> GalleryView {
    build_usage_view(fx, PartState::Idle, LONG_TITLE, false, true)
}

fn usage_blocked(fx: &mut FixtureCx) -> GalleryView {
    build_usage_view(fx, PartState::Failed, "집계 조회 실패", false, false)
}

fn usage_busy(fx: &mut FixtureCx) -> GalleryView {
    build_usage_view(fx, PartState::Running, "집계 갱신 중", false, false)
}
