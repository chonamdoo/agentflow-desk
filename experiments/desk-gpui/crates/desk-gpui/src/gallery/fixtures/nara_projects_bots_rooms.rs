use gpui::{
    App, ClickEvent, FontWeight, InteractiveElement, ParentElement, ScrollHandle, Styled, Window,
    div, px, rgb,
};

use super::{card_panel, centered_scroll, gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::overview_rail::{branch_row, host_row};
use crate::project_header_bar::{
    ProjectHeaderBarActions, ProjectHeaderBarProps, ProjectHeaderClickHandler, ProjectHeaderTab,
    render_project_header_tab_bar,
};
use crate::remote_access::host_place_label;
use crate::theme::{ThemePalette, border, component_size, nara_layout, radius, space, type_scale};
use crate::ui_components::nara::{
    NARA_LIMIT_SWITCH_REASON, NaraBotFaceShape, NaraDisplayLang, NaraHead, NaraNote, NaraNumCard,
    NaraRow, PartState, RowState, nara_action_button, nara_bot_face_shaped,
    nara_bot_face_with_status, nara_group_faces_with_status, nara_head, nara_limit_switch_reason,
    nara_note, nara_num, nara_row,
};

const PROJECT_SOURCES: &[&str] = &[
    "project_header_bar.rs",
    "overview_rail.rs",
    "main.rs",
    "task_pane.rs",
];
const BOT_SOURCES: &[&str] = &[
    "desk-ui-kit/src/nara/bot_face.rs",
    "bots_pane.rs",
    "task_pane.rs",
];
const ROOM_SOURCES: &[&str] = &[
    "desk-ui-kit/src/nara/bot_face.rs",
    "bots_pane.rs",
    "task_pane.rs",
];

const LONG_TITLE: &str =
    "긴이름-프로젝트와봇그룹대화의줄바꿈및잘림상태를확인하기위한테스트항목입니다";

pub const PROJECTS_ENTRIES: &[GalleryEntry] = gallery_entries!(NaraProjects, PROJECT_SOURCES;
    "typical", Typical, projects_typical, || sv(&["Nara 코어", "새 작업", "진행"]), None;
    "empty", Empty, projects_empty, || sv(&["등록된 프로젝트가 없습니다."]), None;
    "dense", Dense, projects_dense, || sv(&["Nara 코어", "모바일 클라이언트", "문서 도구"]), None;
    "long-text", LongText, projects_long_text, || sv(&[LONG_TITLE, "새 작업"]), None;
    "blocked", Blocked, projects_blocked, || sv(&["오프라인 · 마지막으로 받은 정보입니다."]), None;
    "busy", Busy, projects_busy, || sv(&["Nara 코어", "병합 준비"]), None;
);

pub const BOTS_ENTRIES: &[GalleryEntry] = gallery_entries!(NaraBots, BOT_SOURCES;
    "typical", Typical, bots_typical, || sv(&["입금 봇", "새 봇 추가", "한도 자동 전환", NARA_LIMIT_SWITCH_REASON]), None;
    "empty", Empty, bots_empty, || sv(&["대화할 봇을 선택하세요", "새 봇 추가"]), None;
    "dense", Dense, bots_dense, || sv(&["원형", "물방울", "삼각", "구름"]), None;
    "long-text", LongText, bots_long_text, || sv(&[LONG_TITLE, "새 봇 추가"]), None;
    "blocked", Blocked, bots_blocked, || sv(&["한도 자동 전환", NARA_LIMIT_SWITCH_REASON]), None;
    "busy", Busy, bots_busy, || sv(&["입금 봇", "응답 중"]), None;
);

pub const ROOMS_ENTRIES: &[GalleryEntry] = gallery_entries!(NaraRooms, ROOM_SOURCES;
    "typical", Typical, rooms_typical, || sv(&["릴리스 회의", "다음 턴 진행", "멤버 (3)"]), None;
    "empty", Empty, rooms_empty, || sv(&["그룹 대화가 없습니다."]), None;
    "dense", Dense, rooms_dense, || sv(&["릴리스 회의", "요약 후 새 체인", "보관"]), None;
    "long-text", LongText, rooms_long_text, || sv(&[LONG_TITLE, "멤버 (3)"]), None;
    "blocked", Blocked, rooms_blocked, || sv(&["반복 중단됨"]), None;
    "busy", Busy, rooms_busy, || sv(&["릴리스 회의", "응답 중"]), None;
);

fn noop() -> ProjectHeaderClickHandler {
    Box::new(|_: &ClickEvent, _: &mut Window, _: &mut App| {})
}

fn build_projects_view(
    fx: &mut FixtureCx,
    state: PartState,
    title: &'static str,
    branch: Option<&'static str>,
    dense: bool,
    offline: bool,
) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let theme = fx.theme;
    let scroll = ScrollHandle::new();
    Box::new(move || {
        let mut root = card_panel(palette, "프로젝트").gap(px(space::S3U));
        let header_bar = render_project_header_tab_bar(
            ProjectHeaderBarProps {
                palette,
                lang: NaraDisplayLang::Ko,
                active_tab: ProjectHeaderTab::Chat,
                task_count: if state == PartState::Empty { 0 } else { 4 },
                branch,
                custom_workflow_count: if dense { 2 } else { 0 },
                has_project: state != PartState::Empty,
                can_start_work: !offline && state != PartState::Empty,
                is_general_project: false,
            },
            ProjectHeaderBarActions {
                on_chat: noop(),
                on_tasks_pr: noop(),
                on_qa: noop(),
                on_factory: noop(),
                on_workflows: Some(noop()),
                on_new_task: noop(),
                on_delete_project: Some(noop()),
            },
            None,
        );
        root = root.child(header_bar);

        if state == PartState::Empty {
            root = root.child(
                div()
                    .w_full()
                    .p(px(space::S4U))
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .text_size(px(type_scale::BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("등록된 프로젝트가 없습니다."),
                    )
                    .child(nara_action_button(
                        "gallery-nara-proj-empty-add",
                        "프로젝트 추가",
                        true,
                        false,
                        palette,
                    )),
            );
            return centered_scroll("gallery-nara-projects", &scroll, theme, root);
        }

        root = root
            .child(host_row(
                false,
                dense,
                host_place_label(false, None),
                palette,
            ))
            .children(branch.map(|name| branch_row(name.to_string(), NaraDisplayLang::Ko, palette)))
            .child(nara_head(
                NaraHead {
                    title: title.into(),
                    actions: Vec::new(),
                    has_more: false,
                    state,
                    show_brand: false,
                    left_inset_px: nara_layout::ZERO_PX,
                },
                palette,
            ))
            .child(
                div().flex().items_center().child(
                    div()
                        .flex_shrink_0()
                        .px(px(space::S2U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::PILL))
                        .bg(rgb(palette.s2))
                        .text_size(px(type_scale::XS3))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg3))
                        .whitespace_nowrap()
                        .child("개요"),
                ),
            );

        if offline {
            root = root.child(nara_note(
                NaraNote {
                    title: "연결 끊김".into(),
                    reason: "오프라인 · 마지막으로 받은 정보입니다.".into(),
                    action_label: String::new(),
                    state: PartState::Offline,
                },
                palette,
            ));
        }

        root = root.child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap(px(space::S2U))
                .child(div().flex_1().min_w(px(space::S9U)).child(nara_num(
                    NaraNumCard {
                        label: "진행".into(),
                        value: Some("2".into()),
                        unit: "개".into(),
                        comparison: "현재 작업".into(),
                        measured_at: None,
                        state: if state == PartState::Running {
                            PartState::Running
                        } else {
                            PartState::Idle
                        },
                        limit_ratio: None,
                        lang: NaraDisplayLang::Ko,
                    },
                    palette,
                )))
                .child(div().flex_1().min_w(px(space::S9U)).child(nara_num(
                    NaraNumCard {
                        label: "병합 준비".into(),
                        value: Some("1".into()),
                        unit: "개".into(),
                        comparison: "확인 대기 PR".into(),
                        measured_at: None,
                        state: PartState::Waiting,
                        limit_ratio: None,
                        lang: NaraDisplayLang::Ko,
                    },
                    palette,
                ))),
        );

        let mut list = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .child(nara_row(
                NaraRow {
                    title: title.into(),
                    subtitle: "main · 작업 2개 진행 중".into(),
                    trailing: "1".into(),
                    state: RowState::Focused,
                    waiting: true,
                    part_state: state,
                    trailing_slot: None,
                },
                palette,
            ));
        if dense {
            list = list
                .child(nara_row(
                    NaraRow {
                        title: "모바일 클라이언트".into(),
                        subtitle: "release · 대기 없음".into(),
                        trailing: "완료".into(),
                        state: RowState::Selected,
                        waiting: false,
                        part_state: PartState::Done,
                        trailing_slot: None,
                    },
                    palette,
                ))
                .child(nara_row(
                    NaraRow {
                        title: "문서 도구".into(),
                        subtitle: "main · 검토 대기".into(),
                        trailing: "열기".into(),
                        state: RowState::Normal,
                        waiting: false,
                        part_state: PartState::Idle,
                        trailing_slot: None,
                    },
                    palette,
                ));
        }
        root = root.child(list);

        centered_scroll("gallery-nara-projects", &scroll, theme, root)
    })
}

fn projects_typical(fx: &mut FixtureCx) -> GalleryView {
    build_projects_view(fx, PartState::Idle, "Nara 코어", Some("main"), false, false)
}

fn projects_empty(fx: &mut FixtureCx) -> GalleryView {
    build_projects_view(fx, PartState::Empty, "프로젝트", None, false, false)
}

fn projects_dense(fx: &mut FixtureCx) -> GalleryView {
    build_projects_view(fx, PartState::Idle, "Nara 코어", Some("main"), true, false)
}

fn projects_long_text(fx: &mut FixtureCx) -> GalleryView {
    build_projects_view(
        fx,
        PartState::Idle,
        LONG_TITLE,
        Some("feature/nara-projects-long-branch-name-check"),
        false,
        false,
    )
}

fn projects_blocked(fx: &mut FixtureCx) -> GalleryView {
    build_projects_view(
        fx,
        PartState::Offline,
        "Nara 코어",
        Some("main"),
        false,
        true,
    )
}

fn projects_busy(fx: &mut FixtureCx) -> GalleryView {
    build_projects_view(
        fx,
        PartState::Running,
        "Nara 코어",
        Some("main"),
        true,
        false,
    )
}

fn build_bots_view(
    fx: &mut FixtureCx,
    state: PartState,
    title: &'static str,
    show_shapes: bool,
    limit_switch_disabled: bool,
) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let theme = fx.theme;
    let scroll = ScrollHandle::new();
    Box::new(move || {
        let mut root = card_panel(palette, "봇").gap(px(space::S3U));
        if state == PartState::Empty {
            root = root.child(
                div()
                    .w_full()
                    .p(px(space::S4U))
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .text_size(px(type_scale::BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child("대화할 봇을 선택하세요"),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child("한 목록에서 봇을 고르면 바로 대화가 열립니다."),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(space::S2U))
                            .child(nara_action_button(
                                "gallery-nara-bots-add",
                                "새 봇 추가",
                                true,
                                false,
                                palette,
                            ))
                            .child(nara_action_button(
                                "gallery-nara-bots-refresh",
                                "새로고침",
                                false,
                                false,
                                palette,
                            )),
                    ),
            );
            return centered_scroll("gallery-nara-bots", &scroll, theme, root);
        }

        let header = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S2_5U))
                    .min_w(px(nara_layout::ZERO_PX))
                    .flex_1()
                    .child(nara_bot_face_with_status(
                        "finance-recon",
                        component_size::CONTROL_MD,
                        Some(if state == PartState::Running {
                            palette.running
                        } else if state == PartState::Failed {
                            palette.failed
                        } else {
                            palette.done
                        }),
                        palette.s1,
                        palette,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w(px(nara_layout::ZERO_PX))
                            .flex_1()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(type_scale::TITLE))
                                    .line_height(px(type_scale::LH_TITLE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(title),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child(if state == PartState::Running {
                                        "재무 보조 · 응답 중"
                                    } else {
                                        "재무 보조 · 대기"
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(nara_action_button(
                        "gallery-nara-bots-hero-add",
                        "새 봇 추가",
                        true,
                        false,
                        palette,
                    ))
                    .child(nara_action_button(
                        "gallery-nara-bots-settings",
                        "설정",
                        false,
                        false,
                        palette,
                    )),
            );
        root = root.child(header);

        if show_shapes {
            let mut shapes_row = div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S3U));
            for (idx, shape) in NaraBotFaceShape::ALL.into_iter().enumerate() {
                shapes_row = shapes_row.child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .px(px(space::S2_5U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s2))
                        .child(nara_bot_face_shaped(
                            shape,
                            idx,
                            component_size::AVATAR_SM,
                            palette,
                        ))
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg2))
                                .whitespace_nowrap()
                                .child(shape.label(NaraDisplayLang::Ko)),
                        ),
                );
            }
            root = root.child(shapes_row);
        }

        let single_list = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .child(nara_row(
                NaraRow {
                    title: title.into(),
                    subtitle: "물방울 · 재무 확인".into(),
                    trailing: if state == PartState::Running {
                        "응답 중".into()
                    } else {
                        "대기".into()
                    },
                    state: RowState::Focused,
                    waiting: state == PartState::Waiting,
                    part_state: state,
                    trailing_slot: None,
                },
                palette,
            ))
            .child(nara_row(
                NaraRow {
                    title: "코드 봇".into(),
                    subtitle: "원형 · PR 검토".into(),
                    trailing: "완료".into(),
                    state: RowState::Selected,
                    waiting: false,
                    part_state: PartState::Done,
                    trailing_slot: None,
                },
                palette,
            ))
            .child(nara_row(
                NaraRow {
                    title: "리서치 봇".into(),
                    subtitle: "구름 · 문서 정리".into(),
                    trailing: "대기".into(),
                    state: RowState::Normal,
                    waiting: false,
                    part_state: PartState::Idle,
                    trailing_slot: None,
                },
                palette,
            ));
        root = root.child(single_list);

        let mut limit_card = div()
            .w_full()
            .p(px(space::S3U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.s2))
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .id("gallery-nara-bots-failover-toggle")
                            .tab_index(0)
                            .px(px(space::S2U))
                            .py(px(space::S1U))
                            .rounded(px(radius::SM))
                            .border(px(border::FOCUS))
                            .border_color(if limit_switch_disabled {
                                crate::theme::transparent()
                            } else {
                                rgb(palette.ring)
                            })
                            .text_size(px(type_scale::XS2))
                            .text_color(if limit_switch_disabled {
                                rgb(palette.fg3)
                            } else {
                                rgb(palette.fg)
                            })
                            .whitespace_nowrap()
                            .child(if limit_switch_disabled {
                                "한도 자동 전환"
                            } else {
                                "✓ 한도 자동 전환"
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg3))
                            .whitespace_nowrap()
                            .child("서브 에이전트 · 동시 2"),
                    ),
            );
        if limit_switch_disabled {
            limit_card = limit_card.child(nara_limit_switch_reason(palette));
        }
        root = root.child(limit_card);

        centered_scroll("gallery-nara-bots", &scroll, theme, root)
    })
}

fn bots_typical(fx: &mut FixtureCx) -> GalleryView {
    build_bots_view(fx, PartState::Idle, "입금 봇", false, true)
}

fn bots_empty(fx: &mut FixtureCx) -> GalleryView {
    build_bots_view(fx, PartState::Empty, "봇", false, true)
}

fn bots_dense(fx: &mut FixtureCx) -> GalleryView {
    build_bots_view(fx, PartState::Done, "입금 봇", true, false)
}

fn bots_long_text(fx: &mut FixtureCx) -> GalleryView {
    build_bots_view(fx, PartState::Idle, LONG_TITLE, false, true)
}

fn bots_blocked(fx: &mut FixtureCx) -> GalleryView {
    build_bots_view(fx, PartState::Failed, "입금 봇", false, true)
}

fn bots_busy(fx: &mut FixtureCx) -> GalleryView {
    build_bots_view(fx, PartState::Running, "입금 봇", true, false)
}

fn build_rooms_view(
    fx: &mut FixtureCx,
    state: PartState,
    title: &'static str,
    status_label: &'static str,
) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let theme = fx.theme;
    let scroll = ScrollHandle::new();
    Box::new(move || {
        let mut root = card_panel(palette, "그룹 대화").gap(px(space::S3U));
        if state == PartState::Empty {
            root = root.child(
                div()
                    .w_full()
                    .p(px(space::S4U))
                    .text_size(px(type_scale::BODY))
                    .text_color(rgb(palette.fg3))
                    .child("그룹 대화가 없습니다."),
            );
            return centered_scroll("gallery-nara-rooms", &scroll, theme, root);
        }

        let member_seeds = ["chief-bot", "finance-recon", "research-watch"];
        let header = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .min_w(px(nara_layout::ZERO_PX))
                    .flex_1()
                    .child(nara_group_faces_with_status(
                        &member_seeds,
                        component_size::AVATAR_SM,
                        Some(if state == PartState::Running {
                            palette.running
                        } else if state == PartState::Failed {
                            palette.failed
                        } else {
                            palette.done
                        }),
                        palette.s1,
                        palette,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w(px(nara_layout::ZERO_PX))
                            .flex_1()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(type_scale::TITLE))
                                    .line_height(px(type_scale::LH_TITLE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(title),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(if state == PartState::Failed {
                                        rgb(palette.failed)
                                    } else {
                                        rgb(palette.fg3)
                                    })
                                    .child(format!("차례로 · {status_label}")),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(nara_action_button(
                        "gallery-nara-room-advance",
                        "다음 턴 진행",
                        true,
                        state == PartState::Running || state == PartState::Failed,
                        palette,
                    ))
                    .child(nara_action_button(
                        "gallery-nara-room-summarize",
                        "요약 후 새 체인",
                        false,
                        false,
                        palette,
                    ))
                    .child(nara_action_button(
                        "gallery-nara-room-members",
                        "멤버 (3)",
                        false,
                        false,
                        palette,
                    ))
                    .child(nara_action_button(
                        "gallery-nara-room-archive",
                        "보관",
                        false,
                        false,
                        palette,
                    )),
            );
        root = root.child(header);

        let mut member_row = div().w_full().flex().flex_wrap().gap(px(space::S1_5U));
        for (idx, (seed, name)) in [
            ("chief-bot", "1. 진행 봇"),
            ("finance-recon", "2. 입금 봇"),
            ("research-watch", "3. 리서치 봇"),
        ]
        .into_iter()
        .enumerate()
        {
            let active = idx == 0;
            member_row = member_row.child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::PILL))
                    .bg(if active {
                        rgb(palette.s2)
                    } else {
                        rgb(palette.s1)
                    })
                    .border(px(border::FOCUS))
                    .border_color(if active {
                        rgb(palette.ring)
                    } else {
                        crate::theme::transparent()
                    })
                    .child(nara_bot_face_with_status(
                        seed,
                        component_size::ICON_MD,
                        Some(if state == PartState::Running && active {
                            palette.running
                        } else if state == PartState::Failed && active {
                            palette.failed
                        } else {
                            palette.done
                        }),
                        palette.s1,
                        palette,
                    ))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if active {
                                rgb(palette.fg)
                            } else {
                                rgb(palette.fg2)
                            })
                            .whitespace_nowrap()
                            .child(name),
                    ),
            );
        }
        root = root.child(member_row);

        root = root.child(nara_row(
            NaraRow {
                title: title.into(),
                subtitle: "봇 3명 · 차례로".into(),
                trailing: status_label.into(),
                state: RowState::Focused,
                waiting: state == PartState::Waiting,
                part_state: state,
                trailing_slot: None,
            },
            palette,
        ));

        centered_scroll("gallery-nara-rooms", &scroll, theme, root)
    })
}

fn rooms_typical(fx: &mut FixtureCx) -> GalleryView {
    build_rooms_view(fx, PartState::Idle, "릴리스 회의", "대기 중")
}

fn rooms_empty(fx: &mut FixtureCx) -> GalleryView {
    build_rooms_view(fx, PartState::Empty, "그룹 대화", "없음")
}

fn rooms_dense(fx: &mut FixtureCx) -> GalleryView {
    build_rooms_view(fx, PartState::Done, "릴리스 회의", "완료")
}

fn rooms_long_text(fx: &mut FixtureCx) -> GalleryView {
    build_rooms_view(fx, PartState::Idle, LONG_TITLE, "대기 중")
}

fn rooms_blocked(fx: &mut FixtureCx) -> GalleryView {
    build_rooms_view(fx, PartState::Failed, "릴리스 회의", "반복 중단됨")
}

fn rooms_busy(fx: &mut FixtureCx) -> GalleryView {
    build_rooms_view(fx, PartState::Running, "릴리스 회의", "응답 중")
}
