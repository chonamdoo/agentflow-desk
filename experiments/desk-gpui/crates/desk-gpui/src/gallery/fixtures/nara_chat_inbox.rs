use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{
    FontWeight, IntoElement, ParentElement, ScrollHandle, StatefulInteractiveElement, Styled, div,
    px, rgb, rgba,
};

use super::{card_panel, centered_scroll, gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{ThemePalette, border, nara_layout, radius, space, type_scale};
use crate::ui_components::nara::{
    NaraAskCard, NaraAutonomyLevel, NaraDisplayLang, NaraHead, NaraInputBar, NaraMessage, NaraNote,
    NaraRunLine, NaraSentItem, NaraSentRow, NaraSentStatus, NaraSiftCard, NaraStalledReason,
    PartState, humanize_stalled_reason, nara_action_button, nara_ask, nara_head, nara_input,
    nara_msg, nara_note_with_actions, nara_run, nara_sent_with_actions, nara_sift_with_actions,
};
use crate::working_card::{
    AUTH_REQUIRED_ERROR_CODE, WorkingCardCallbacks, WorkingCardData, WorkingDetails,
    WorkingHeaderKind, WorkingStage, WorkingStep, WorkingStepKind, WorkingVisualState,
    default_failed_note_with_code, default_stopped_note_with_reason, render_working_card,
};

const CHAT_SOURCES: &[&str] = &[
    "desk-ui-kit/src/nara/chat_parts.rs",
    "thread_pane.rs",
    "working_card.rs",
];
const INBOX_SOURCES: &[&str] = &["desk-ui-kit/src/nara/work_parts.rs", "inbox_pane.rs"];
const LONG_TITLE: &str =
    "긴대화제목-변경파일검토와권한안내및이전오류사유표시를확인하는테스트항목입니다";

pub const CHAT_ENTRIES: &[GalleryEntry] = gallery_entries!(NaraChat, CHAT_SOURCES;
    "typical", Typical, chat_typical, || sv(&["변경 내용을 정리했어요.", "1/3", "읽기 전용", "먼저 묻기", "자동", "전체 허용"]), None;
    "empty", Empty, chat_empty, || sv(&["새 대화", "테스트 결과를 요약해 줘"]), None;
    "dense", Dense, chat_dense, || sv(&["지금 보내기", "!text:끝난 뒤", "취소", "1/3", "영향 안내 · 되돌릴 수 있음 · 2건 충돌 없음"]), None;
    "long-text", LongText, chat_long_text, || sv(&[LONG_TITLE, "전체 허용"]), None;
    "blocked", Blocked, chat_blocked, || sv(&["프로바이더 로그인이 만료되었습니다.", "다시 로그인", "멈춘 이유: 진행이 없어서 멈췄어요. 다음에 할 일: 컴퓨터에서 작업을 확인한 뒤 다시 붙이기를 눌러 주세요.", "닫기"]), None;
    "busy", Busy, chat_busy, || sv(&["멈추기", "Nara · 테스트 실행 중"]), None;
);

pub const INBOX_ENTRIES: &[GalleryEntry] = gallery_entries!(NaraInbox, INBOX_SOURCES;
    "typical", Typical, inbox_typical, || sv(&["모아 정하기", "남은 3", "보낸 것", "거둬들이기"]), None;
    "empty", Empty, inbox_empty, || sv(&["정할 항목이 없어요.", "아직 보낸 것이 없어요."]), None;
    "dense", Dense, inbox_dense, || sv(&["추측 · 유사한 승인 요청 3건을 묶었습니다.", "먼저 확인", "다시 보내기", "기획 팀 · 14:00 · 거둬들임"]), None;
    "long-text", LongText, inbox_long_text, || sv(&[LONG_TITLE, "모아 정하기"]), None;
    "blocked", Blocked, inbox_blocked, || sv(&["추측 · 진행이 없어서 멈췄어요. 다음에 할 일: 컴퓨터에서 작업을 확인한 뒤 다시 붙이기를 눌러 주세요.", "전송 결과를 알 수 없어 다시 보내기를 숨겼습니다."]), None;
    "busy", Busy, inbox_busy, || sv(&["배포 채널 · 방금 · 보내는 중", "모아 정하기"]), None;
);

fn render_autonomy_strip(palette: &ThemePalette) -> gpui::Div {
    let mut row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S1_5U));
    for level in NaraAutonomyLevel::ALL {
        row = row.child(
            div()
                .px(px(space::S2U))
                .py(px(space::S1U))
                .rounded(px(radius::PILL))
                .bg(rgb(palette.s2))
                .border(px(border::HAIRLINE))
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg2))
                .child(level.label(NaraDisplayLang::Ko)),
        );
    }
    row
}

fn sample_auth_expired_card() -> WorkingCardData {
    WorkingCardData {
        id: "gallery-auth-expired".to_string(),
        header: WorkingHeaderKind::Plain,
        stage: WorkingStage::Done,
        visual_state: WorkingVisualState::Failed,
        elapsed_ms: 8_200,
        phase_label: None,
        done_summary: None,
        steps: vec![WorkingStep::failed(
            WorkingStepKind::RunCommand,
            "인증 확인 실패",
            None,
        )],
        streaming_prose: None,
        note: Some(default_failed_note_with_code(
            Some(AUTH_REQUIRED_ERROR_CODE),
            Some("OAuth session expired"),
        )),
        details: WorkingDetails::default(),
        details_expanded: false,
        waiting_in_room: false,
        subtask_count: 0,
    }
}

fn sample_stopped_reason_card(reason: &str) -> WorkingCardData {
    WorkingCardData {
        id: "gallery-stopped-reason".to_string(),
        header: WorkingHeaderKind::Plain,
        stage: WorkingStage::Done,
        visual_state: WorkingVisualState::Stopped,
        elapsed_ms: 14_500,
        phase_label: None,
        done_summary: None,
        steps: vec![WorkingStep::skipped(
            WorkingStepKind::RunCommand,
            "실행 중단됨",
            None,
        )],
        streaming_prose: None,
        note: Some(default_stopped_note_with_reason(Some(reason))),
        details: WorkingDetails::default(),
        details_expanded: false,
        waiting_in_room: false,
        subtask_count: 0,
    }
}

fn build_chat_view(
    fx: &mut FixtureCx,
    state: PartState,
    title: &'static str,
    queued: bool,
    show_ask: bool,
    show_recovery_cards: bool,
) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let theme = fx.theme;
    let scroll = ScrollHandle::new();
    let relogin_hit = Arc::new(AtomicBool::new(false));
    let dismiss_hit = Arc::new(AtomicBool::new(false));
    let send_now_hit = Arc::new(AtomicBool::new(false));
    let ask_hit = Arc::new(AtomicBool::new(false));
    Box::new(move || {
        let mut root = card_panel(palette, "대화").gap(px(space::S3U));
        root = root
            .child(nara_head(
                NaraHead {
                    title: title.into(),
                    actions: vec!["Diff".into(), "옆 칸".into()],
                    has_more: false,
                    state,
                    show_brand: false,
                    left_inset_px: nara_layout::ZERO_PX,
                },
                palette,
            ))
            .child(render_autonomy_strip(palette));

        if state == PartState::Empty {
            root = root.child(
                div()
                    .w_full()
                    .p(px(space::S4U))
                    .text_size(px(type_scale::UI))
                    .line_height(px(type_scale::LH_UI))
                    .text_color(rgb(palette.fg3))
                    .child("첫 일을 맡겨 보세요."),
            );
        } else {
            root = root
                .child(nara_msg(
                    NaraMessage {
                        author: "Nara".into(),
                        body: if show_recovery_cards {
                            humanize_stalled_reason("attach_stalled", NaraDisplayLang::Ko)
                        } else {
                            "변경 내용을 정리했어요.".into()
                        },
                        is_user: false,
                        is_queued: false,
                        is_running: state == PartState::Running,
                        verification: Some("확인함".into()),
                        state,
                        lang: NaraDisplayLang::Ko,
                        queued_actions_slot: None,
                    },
                    palette,
                ))
                .child(nara_run(
                    NaraRunLine {
                        actor: "Nara".into(),
                        summary: if state == PartState::Running {
                            "테스트 실행 중".into()
                        } else if state == PartState::Failed {
                            NaraStalledReason::Stalled
                                .reason(NaraDisplayLang::Ko)
                                .into()
                        } else {
                            "완료 · 도구 3회".into()
                        },
                        timestamp: "방금".into(),
                        state,
                    },
                    palette,
                ));

            if queued {
                let flag = Arc::clone(&send_now_hit);
                let mut queued_actions_row =
                    div().flex().items_center().gap(px(space::S1_5U)).child(
                        nara_action_button(
                            "gallery-q-send-now",
                            "지금 보내기",
                            false,
                            false,
                            palette,
                        )
                        .cursor_pointer()
                        .on_click(move |_, window, _| {
                            flag.store(true, Ordering::Relaxed);
                            window.refresh();
                        }),
                    );
                if crate::ui_components::nara::should_show_queued_after_turn(
                    state == PartState::Running,
                ) {
                    queued_actions_row = queued_actions_row.child(
                        nara_action_button("gallery-q-after", "끝난 뒤", false, false, palette)
                            .cursor_pointer()
                            .on_click(|_, window, _| {
                                window.refresh();
                            }),
                    );
                }
                let queued_actions = queued_actions_row
                    .child(
                        nara_action_button("gallery-q-cancel", "취소", false, false, palette)
                            .cursor_pointer()
                            .on_click(|_, window, _| {
                                window.refresh();
                            }),
                    )
                    .into_any_element();
                root = root.child(nara_msg(
                    NaraMessage {
                        author: "나".into(),
                        body: "린트 결과도 같이 확인해 줘".into(),
                        is_user: true,
                        is_queued: true,
                        is_running: state == PartState::Running,
                        verification: None,
                        state: PartState::Waiting,
                        lang: NaraDisplayLang::Ko,
                        queued_actions_slot: Some(queued_actions),
                    },
                    palette,
                ));
            }
        }

        if show_recovery_cards {
            let relogin_flag = Arc::clone(&relogin_hit);
            let dismiss_flag = Arc::clone(&dismiss_hit);
            let auth_callbacks = WorkingCardCallbacks {
                on_relogin: Some(Arc::new(move |_| {
                    relogin_flag.store(true, Ordering::Relaxed);
                })),
                on_dismiss: Some(Arc::new(move |_| {
                    dismiss_flag.store(true, Ordering::Relaxed);
                })),
                ..WorkingCardCallbacks::default()
            };
            root = root
                .child(render_working_card(
                    &sample_auth_expired_card(),
                    &auth_callbacks,
                    palette,
                    true,
                ))
                .child(render_working_card(
                    &sample_stopped_reason_card("attach_stalled"),
                    &WorkingCardCallbacks {
                        on_dismiss: Some(Arc::new(|_| {})),
                        ..WorkingCardCallbacks::default()
                    },
                    palette,
                    true,
                ))
                .child(nara_note_with_actions(
                    NaraNote {
                        title: NaraStalledReason::NeedsPerson
                            .label(NaraDisplayLang::Ko)
                            .into(),
                        reason: humanize_stalled_reason("needs_person", NaraDisplayLang::Ko),
                        action_label: String::new(),
                        state: PartState::Waiting,
                    },
                    None,
                    palette,
                ));
        }

        if show_ask {
            let ask_flag = Arc::clone(&ask_hit);
            let ask_actions = div()
                .flex()
                .items_center()
                .gap(px(space::S2U))
                .child(
                    nara_action_button("gallery-ask-skip", "건너뛰기", false, false, palette)
                        .cursor_pointer()
                        .on_click(|_, window, _| {
                            window.refresh();
                        }),
                )
                .child(
                    nara_action_button("gallery-ask-approve", "승인", true, false, palette)
                        .cursor_pointer()
                        .on_click(move |_, window, _| {
                            ask_flag.store(true, Ordering::Relaxed);
                            window.refresh();
                        }),
                )
                .into_any_element();
            let ask_body = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(
                    div()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .text_color(rgb(palette.fg2))
                        .child("변경 파일 4개를 반영할까요?"),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg3))
                        .child("영향 안내 · 되돌릴 수 있음 · 2건 충돌 없음"),
                )
                .into_any_element();
            root = root.child(nara_ask(
                NaraAskCard {
                    question: "이 변경을 적용할까요?".into(),
                    body: String::new(),
                    progress: Some("1/3".into()),
                    primary_label: String::new(),
                    secondary_label: String::new(),
                    state: PartState::Waiting,
                    summary_when_done: Some("승인함".into()),
                    body_slot: Some(ask_body),
                    actions_slot: Some(ask_actions),
                },
                palette,
            ));
        }

        let input_actions = nara_action_button(
            "gallery-chat-send",
            if state == PartState::Running {
                "멈추기"
            } else {
                "보내기"
            },
            true,
            state == PartState::Offline,
            palette,
        )
        .cursor_pointer()
        .on_click(|_, window, _| {
            window.refresh();
        })
        .into_any_element();
        root = root.child(nara_input(
            NaraInputBar {
                placeholder: "무엇을 도울까요?".into(),
                value: String::new(),
                recipient: "Nara".into(),
                model: "기본 모델".into(),
                suggestion: Some("테스트 결과를 요약해 줘".into()),
                state,
                lang: NaraDisplayLang::Ko,
                editor_slot: None,
                actions_slot: Some(input_actions),
            },
            palette,
        ));

        centered_scroll("gallery-nara-chat", &scroll, theme, root)
    })
}

fn chat_typical(fx: &mut FixtureCx) -> GalleryView {
    build_chat_view(fx, PartState::Idle, "대화 정리", false, true, false)
}

fn chat_empty(fx: &mut FixtureCx) -> GalleryView {
    build_chat_view(fx, PartState::Empty, "새 대화", false, false, false)
}

fn chat_dense(fx: &mut FixtureCx) -> GalleryView {
    build_chat_view(fx, PartState::Waiting, "복잡한 승인", true, true, false)
}

fn chat_long_text(fx: &mut FixtureCx) -> GalleryView {
    build_chat_view(fx, PartState::Idle, LONG_TITLE, false, true, false)
}

fn chat_blocked(fx: &mut FixtureCx) -> GalleryView {
    build_chat_view(fx, PartState::Offline, "로그인 만료", false, false, true)
}

fn chat_busy(fx: &mut FixtureCx) -> GalleryView {
    build_chat_view(fx, PartState::Running, "실행 중", false, false, false)
}

fn sample_sent_items() -> Vec<NaraSentItem> {
    vec![
        NaraSentItem {
            id: "sent-1".into(),
            recipient: "운영 채널".into(),
            summary: "배포 전 점검 요약 전달".into(),
            sent_at: "14:10".into(),
            status: NaraSentStatus::Sent,
            blocked_reason: None,
        },
        NaraSentItem {
            id: "sent-2".into(),
            recipient: "리뷰 팀".into(),
            summary: "수정 내역 확인 요청".into(),
            sent_at: "14:12".into(),
            status: NaraSentStatus::Failed,
            blocked_reason: None,
        },
        NaraSentItem {
            id: "sent-3".into(),
            recipient: "알림 채널".into(),
            summary: "상태 보고서 전송".into(),
            sent_at: "14:14".into(),
            status: NaraSentStatus::Unknown,
            blocked_reason: Some("전송 결과를 알 수 없어 다시 보내기를 숨겼습니다.".into()),
        },
        NaraSentItem {
            id: "sent-4".into(),
            recipient: "기획 팀".into(),
            summary: "초안 링크 공유".into(),
            sent_at: "14:00".into(),
            status: NaraSentStatus::Recalled,
            blocked_reason: Some("이미 거둬들인 항목입니다.".into()),
        },
    ]
}

fn build_inbox_view(
    fx: &mut FixtureCx,
    state: PartState,
    title: &'static str,
    dense: bool,
    blocked: bool,
) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let theme = fx.theme;
    let scroll = ScrollHandle::new();
    Box::new(move || {
        let mut root = card_panel(palette, "확인함").gap(px(space::S3U));
        root = root.child(nara_head(
            NaraHead {
                title: "모아 정하기".into(),
                actions: vec!["보낸 것".into()],
                has_more: false,
                state,
                show_brand: false,
                left_inset_px: nara_layout::ZERO_PX,
            },
            palette,
        ));

        if state == PartState::Empty {
            root = root
                .child(
                    div()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .text_color(rgb(palette.fg3))
                        .child("정할 항목이 없어요."),
                )
                .child(
                    div()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .text_color(rgb(palette.fg3))
                        .child("아직 보낸 것이 없어요."),
                );
            return centered_scroll("gallery-nara-inbox", &scroll, theme, root);
        }

        let sift_reason = if blocked {
            humanize_stalled_reason("attach_stalled", NaraDisplayLang::Ko)
        } else {
            "유사한 승인 요청 3건을 묶었습니다.".to_string()
        };
        let sift_actions = (!blocked).then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(space::S2U))
                .child(
                    nara_action_button("gallery-sift-confirm", "승인", true, false, palette)
                        .cursor_pointer()
                        .on_click(|_, window, _| {
                            window.refresh();
                        }),
                )
                .child(
                    nara_action_button("gallery-sift-hold", "보류", false, false, palette)
                        .cursor_pointer()
                        .on_click(|_, window, _| {
                            window.refresh();
                        }),
                )
                .into_any_element()
        });
        root = root.child(nara_sift_with_actions(
            NaraSiftCard {
                title: title.into(),
                reason: sift_reason,
                remaining: 3,
                ai_guess: dense,
                state,
                lang: NaraDisplayLang::Ko,
            },
            false,
            sift_actions,
            palette,
        ));

        let sent_section = div().w_full().flex().flex_col().gap(px(space::S2U)).child(
            div()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg2))
                .child("보낸 것"),
        );

        let mut sent_col = sent_section;
        let items: Vec<NaraSentItem> = if state == PartState::Running {
            vec![NaraSentItem {
                id: "sent-busy".into(),
                recipient: "배포 채널".into(),
                summary: "변경 내역 전송 중".into(),
                sent_at: "방금".into(),
                status: NaraSentStatus::Sending,
                blocked_reason: None,
            }]
        } else if dense || blocked {
            sample_sent_items()
        } else {
            sample_sent_items().into_iter().take(1).collect()
        };

        for (ix, item) in items.into_iter().enumerate() {
            let action = item.status.action_label(NaraDisplayLang::Ko).map(|label| {
                nara_action_button(("gallery-sent-act", ix), label, false, false, palette)
                    .cursor_pointer()
                    .on_click(|_, window, _| {
                        window.refresh();
                    })
                    .into_any_element()
            });
            sent_col = sent_col.child(nara_sent_with_actions(
                NaraSentRow {
                    recipient: format!("{} · {}", item.recipient, item.sent_at),
                    summary: item.summary,
                    delivery_status: item.status.label(NaraDisplayLang::Ko).into(),
                    action_label: String::new(),
                    state,
                },
                item.blocked_reason,
                false,
                action,
                palette,
            ));
        }

        root = root.child(sent_col);
        centered_scroll("gallery-nara-inbox", &scroll, theme, root)
    })
}

fn inbox_typical(fx: &mut FixtureCx) -> GalleryView {
    build_inbox_view(fx, PartState::Waiting, "변경 사항 승인", false, false)
}

fn inbox_empty(fx: &mut FixtureCx) -> GalleryView {
    build_inbox_view(fx, PartState::Empty, "비어 있음", false, false)
}

fn inbox_dense(fx: &mut FixtureCx) -> GalleryView {
    build_inbox_view(fx, PartState::Waiting, "일괄 검토", true, false)
}

fn inbox_long_text(fx: &mut FixtureCx) -> GalleryView {
    build_inbox_view(fx, PartState::Waiting, LONG_TITLE, false, false)
}

fn inbox_blocked(fx: &mut FixtureCx) -> GalleryView {
    build_inbox_view(fx, PartState::Offline, "연결 멈춤", true, true)
}

fn inbox_busy(fx: &mut FixtureCx) -> GalleryView {
    build_inbox_view(fx, PartState::Running, "전송 확인 중", false, false)
}
