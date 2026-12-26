use gpui::{
    FontWeight, IntoElement, ParentElement, ScrollHandle, StatefulInteractiveElement, Styled, div,
    px, rgb,
};

use super::{card_panel, centered_scroll, gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{ThemePalette, nara_layout, space, type_scale};
use crate::ui_components::nara::{
    NaraCalItem, NaraDisplayLang, NaraFlowStep, NaraOutputTile, NaraStopControl, PartState,
    nara_action_button, nara_cal_with_slots, nara_dock_with_header, nara_flow, nara_out_with_slots,
    nara_stop_inline, nara_view_with_slots,
};

const TOOLS_SOURCES: &[&str] = &[
    "desk-ui-kit/src/nara/shell_parts.rs",
    "desk-ui-kit/src/nara/chat_parts.rs",
    "desk-ui-kit/src/nara/work_parts.rs",
    "diff_pane.rs",
    "workbench_git_pane.rs",
    "features/qa/browser_panel.rs",
    "automations_pane.rs",
    "schedule_pane.rs",
    "factory_incidents_pane.rs",
    "ui_components/factory_stop.rs",
];
const LONG_TITLE: &str =
    "긴도구제목-변경파일검토터미널출력브라우저실시간화면자동화예약실행점검항목입니다";

pub const TOOLS_ENTRIES: &[GalleryEntry] = gallery_entries!(NaraTools, TOOLS_SOURCES;
    "typical", Typical, tools_typical, || sv(&["작업 도구", "src/lib.rs", "정기 점검", "자동 실행 켜짐"]), None;
    "empty", Empty, tools_empty, || sv(&["작업 도구", "볼 것이 없어요."]), None;
    "dense", Dense, tools_dense, || sv(&["작업 도구", "deploy.sh", "스크립트 · 4 KB · 실행 주의", "빌드 점검", "야간 회귀"]), None;
    "long-text", LongText, tools_long_text, || sv(&[LONG_TITLE, "작업 도구"]), None;
    "blocked", Blocked, tools_blocked, || sv(&["전체 정지 상태", "전체 정지 해제"]), None;
    "busy", Busy, tools_busy, || sv(&["터미널 출력", "테스트 실행 중", "전체 정지 요청 중"]), None;
);

fn build_tools_view(
    fx: &mut FixtureCx,
    state: PartState,
    title: &'static str,
    dense: bool,
    focused: bool,
    stop_all: bool,
) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let theme = fx.theme;
    let scroll = ScrollHandle::new();
    Box::new(move || {
        let mut root = card_panel(palette, "작업 도구").gap(px(space::S3U));

        let stop_actions = nara_action_button(
            "gallery-tools-stop-btn",
            if stop_all {
                "전체 정지 해제"
            } else {
                "전체 정지"
            },
            stop_all,
            state == PartState::Offline,
            palette,
        )
        .cursor_pointer()
        .on_click(|_, window, _| {
            window.refresh();
        })
        .into_any_element();
        let stop_label = if stop_all {
            "전체 정지 상태"
        } else if state == PartState::Running {
            "전체 정지 요청 중"
        } else {
            "자동 실행 켜짐"
        };
        root = root.child(nara_stop_inline(
            NaraStopControl {
                scope_label: stop_label.into(),
                stop_all,
                outcome_summary: None,
                state,
                lang: NaraDisplayLang::Ko,
                actions_slot: Some(stop_actions),
            },
            focused,
            palette,
        ));

        let flow_steps = [
            NaraFlowStep {
                label: "비전".into(),
                owner: "3/3".into(),
                state: PartState::Done,
            },
            NaraFlowStep {
                label: "루프".into(),
                owner: if state == PartState::Running {
                    "테스트 실행 중".into()
                } else {
                    "대기".into()
                },
                state,
            },
            NaraFlowStep {
                label: "검증".into(),
                owner: "사람".into(),
                state: if state == PartState::Done {
                    PartState::Waiting
                } else {
                    PartState::Idle
                },
            },
        ];
        root = root.child(nara_flow(&flow_steps, palette));

        let view_title = if state == PartState::Running {
            "터미널 출력"
        } else {
            title
        };
        let viewer = nara_view_with_slots(
            view_title.into(),
            state,
            NaraDisplayLang::Ko,
            focused,
            Some(
                nara_action_button("gallery-tools-view-back", "← 목록", false, false, palette)
                    .cursor_pointer()
                    .on_click(|_, window, _| {
                        window.refresh();
                    })
                    .into_any_element(),
            ),
            div()
                .w_full()
                .p(px(space::S2_5U))
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .text_color(rgb(palette.fg2))
                .child(if state == PartState::Running {
                    "테스트 실행 중"
                } else {
                    "pub fn run() -> bool { true }"
                })
                .into_any_element(),
            palette,
        );

        let dock_header = div()
            .w_full()
            .h(px(nara_layout::HEADER_HEIGHT_PX))
            .flex_shrink_0()
            .px(px(space::S3U))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .truncate()
                    .text_size(px(type_scale::UI))
                    .line_height(px(type_scale::LH_UI))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child("변경 파일"),
            )
            .into_any_element();

        let dock_body = div()
            .w_full()
            .p(px(space::S2_5U))
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(nara_out_with_slots(
                NaraOutputTile {
                    name: "src/lib.rs".into(),
                    creator: "작업".into(),
                    size_label: "+12 -3".into(),
                    status_tag: Some("수정".into()),
                    state,
                },
                focused,
                None,
                palette,
            ));
        let mut dock_body = dock_body;
        if dense {
            dock_body = dock_body.child(nara_out_with_slots(
                NaraOutputTile {
                    name: "deploy.sh".into(),
                    creator: "스크립트".into(),
                    size_label: "4 KB".into(),
                    status_tag: Some("검토".into()),
                    state: PartState::Waiting,
                },
                false,
                None,
                palette,
            ));
        }

        let dock = nara_dock_with_header(
            dock_header,
            dock_body.into_any_element(),
            state,
            nara_layout::ZERO_PX,
            focused,
            palette,
        )
        .h_auto();

        root = root.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S3U))
                .child(viewer)
                .child(dock),
        );

        let mut cal_col =
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S2U))
                .child(nara_cal_with_slots(
                    NaraCalItem {
                        day_label: "27일".into(),
                        time_label: "09:00".into(),
                        summary: "정기 점검".into(),
                        state,
                    },
                    focused,
                    Some(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child("09:00")
                            .into_any_element(),
                    ),
                    palette,
                ));
        if dense {
            cal_col = cal_col
                .child(nara_cal_with_slots(
                    NaraCalItem {
                        day_label: "27일".into(),
                        time_label: "12:00".into(),
                        summary: "빌드 점검".into(),
                        state: PartState::Running,
                    },
                    false,
                    None,
                    palette,
                ))
                .child(nara_cal_with_slots(
                    NaraCalItem {
                        day_label: "28일".into(),
                        time_label: "02:00".into(),
                        summary: "야간 회귀".into(),
                        state: PartState::Waiting,
                    },
                    false,
                    None,
                    palette,
                ));
        }
        root = root.child(cal_col);

        centered_scroll("gallery-nara-tools", &scroll, theme, root)
    })
}

fn tools_typical(fx: &mut FixtureCx) -> GalleryView {
    build_tools_view(fx, PartState::Idle, "src/lib.rs", false, false, false)
}

fn tools_empty(fx: &mut FixtureCx) -> GalleryView {
    build_tools_view(fx, PartState::Empty, "빈 보기", false, false, false)
}

fn tools_dense(fx: &mut FixtureCx) -> GalleryView {
    build_tools_view(fx, PartState::Waiting, "변경 검토", true, true, false)
}

fn tools_long_text(fx: &mut FixtureCx) -> GalleryView {
    build_tools_view(fx, PartState::Idle, LONG_TITLE, false, true, false)
}

fn tools_blocked(fx: &mut FixtureCx) -> GalleryView {
    build_tools_view(fx, PartState::Failed, "실행 중지됨", false, false, true)
}

fn tools_busy(fx: &mut FixtureCx) -> GalleryView {
    build_tools_view(fx, PartState::Running, "터미널 출력", false, true, false)
}
