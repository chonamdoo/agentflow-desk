use std::sync::Arc;
use std::time::Instant;

use desk_protocol::{
    BotBrowserWallEvent, BotDirectWriteScope, BotEffectiveWriteScope, BotMessagePhase,
    BotWriteScopeReason, EffectiveWriteScopeView,
};
use gpui::{
    AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, Window, div, px, rgb,
};

use crate::backend::BrowserWallRefusal;
use crate::bots_pane::{
    BotChatMessageView, BotListItemView, BotMessagesPageUpdate, BotsPane, BotsPaneCallbacks,
    BrowserWallAnswer, WRITE_SCOPE_NOTICE_REPO_TREE, WRITE_SCOPE_NOTICE_UNAVAILABLE,
    WRITE_SCOPE_SESSION_NOTE, inspector_width_px,
};
use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};
use crate::model_picker::PickerProvider;
use crate::theme::{ThemeMode, ThemePalette, space};

const SOURCES: &[&str] = &[
    "bots_pane.rs",
    "room_execution_hold.rs",
    "bot_workflows_view.rs",
    "bot_genui_skills_view.rs",
    "dictation.rs",
];
const BOT_ID: &str = "bot-demo";
const CONVERSATION_ID: &str = "conv-demo";
const WALL_RUN_ID: &str = "run-demo";

fn expected_composer_actions() -> Vec<String> {
    let mut expected = super::sv(&[
        "svg-button:bots-attach-btn",
        "svg-button:bots-run-submit-btn",
    ]);
    if cfg!(target_os = "macos") {
        expected.push("svg-button:voice-start".into());
    }
    expected
}

pub const ENTRIES: &[GalleryEntry] = &[
    GalleryEntry {
        screen: ScreenId::BotsChat,
        state: "typical",
        class: StateClass::Typical,
        build: typical,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_composer_actions),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::BotsChat,
        state: "pages-enabled",
        class: StateClass::Typical,
        build: |fx| chat_with_pages(fx, Vec::new(), true),
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: &["bots_pane.rs", "bot_pages_view.rs"],
        expect: Some(|| super::sv(&["id:bot-pages", "자료"])),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::BotsChat,
        state: "empty",
        class: StateClass::Empty,
        build: empty,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(|| {
            let mut expected = expected_composer_actions();
            expected.push("!id:bot-pages".into());
            expected
        }),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::BotsChat,
        state: "browser-wall",
        class: StateClass::Blocked,
        build: |fx| browser_wall(fx, |_, _| {}),
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: &["bots_pane.rs"],
        expect: Some(|| {
            super::sv(&[
                "id:bots-browser-wall-card",
                "작업 끝내기",
                "나중에",
                "그만두기",
            ])
        }),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::BotsChat,
        state: "browser-wall-later",
        class: StateClass::Blocked,
        build: |fx| {
            browser_wall(fx, |pane, cx| {
                pane.set_browser_wall_collapsed(BOT_ID, true, cx);
            })
        },
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: &["bots_pane.rs"],
        expect: Some(|| {
            super::sv(&[
                "id:bots-browser-wall-collapsed",
                "확인 필요 · 로그인 확인 필요",
                "!id:bots-browser-wall-finish",
                "!id:bots-browser-wall-abort",
            ])
        }),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::BotsChat,
        state: "browser-wall-failed",
        class: StateClass::Blocked,
        build: |fx| {
            browser_wall(fx, |pane, cx| {
                pane.answer_browser_wall(BOT_ID, BrowserWallAnswer::Abort, cx);
                pane.settle_browser_wall(
                    BOT_ID,
                    Some(WALL_RUN_ID),
                    Err(BrowserWallRefusal::retryable(
                        "서버와 연결이 끊겼어요. 다시 연결한 뒤 눌러 주세요.",
                    )),
                    cx,
                );
            })
        },
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: &["bots_pane.rs"],
        expect: Some(|| {
            super::sv(&[
                "id:bots-browser-wall-error",
                "id:bots-browser-wall-finish",
                "id:bots-browser-wall-abort",
                "그만두지 못했어요. 서버와 연결이 끊겼어요. 다시 연결한 뒤 눌러 주세요.",
                "!id:bots-browser-wall-close",
            ])
        }),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::BotsChat,
        state: "browser-wall-over",
        class: StateClass::Blocked,
        build: |fx| {
            browser_wall(fx, |pane, cx| {
                pane.answer_browser_wall(BOT_ID, BrowserWallAnswer::Abort, cx);
                pane.settle_browser_wall(
                    BOT_ID,
                    Some(WALL_RUN_ID),
                    Err(BrowserWallRefusal::run_over(
                        "이미 끝났거나 취소한 일이에요.",
                    )),
                    cx,
                );
            })
        },
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: &["bots_pane.rs"],
        expect: Some(|| {
            super::sv(&[
                "id:bots-browser-wall-error",
                "id:bots-browser-wall-close",
                "닫기",
                "그만두지 못했어요. 이미 끝났거나 취소한 일이에요.",
                "!id:bots-browser-wall-finish",
                "!id:bots-browser-wall-later",
                "!id:bots-browser-wall-abort",
            ])
        }),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::BotsChat,
        state: "provider-not-seen-before",
        class: StateClass::Typical,
        build: provider_not_seen_before,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_composer_actions),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::BotsChat,
        state: "paused",
        class: StateClass::Blocked,
        build: paused,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(|| super::sv(&["!id:voice-start", "svg-button:bots-attach-btn"])),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::BotsChat,
        state: "dense",
        class: StateClass::Dense,
        build: dense,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_composer_actions),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::BotsChat,
        state: "long-text-ko",
        class: StateClass::LongText,
        build: long_text_ko,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_composer_actions),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::BotsChat,
        state: "write-scope-unavailable",
        class: StateClass::Blocked,
        build: write_scope_unavailable,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_unavailable),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::BotsChat,
        state: "write-scope-repo-tree",
        class: StateClass::Typical,
        build: write_scope_repo_tree,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_repo_tree),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::BotsChat,
        state: "write-scope-session-note",
        class: StateClass::Typical,
        build: write_scope_session_note,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_session_note),
        min_nodes: None,
    },
];

fn typical(fx: &mut FixtureCx) -> GalleryView {
    chat(
        fx,
        vec![
            message(1, "user", "오늘 배포 전에 확인할 항목을 정리해 주세요."),
            message(
                2,
                "assistant",
                "확인할 항목은 세 가지입니다. 변경 파일 목록, 실패한 시험, 그리고 열린 리뷰 의견입니다.",
            ),
            message(3, "user", "실패한 시험부터 보여 주세요."),
        ],
    )
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    chat(fx, Vec::new())
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    let messages = (1..=30)
        .map(|seq| {
            let role = if seq % 2 == 0 { "assistant" } else { "user" };
            message(seq, role, &format!("대화 {seq}번째 메시지입니다."))
        })
        .collect();
    chat(fx, messages)
}

fn long_text_ko(fx: &mut FixtureCx) -> GalleryView {
    let paragraph = "변경 사항을 검토한 결과 레이아웃 계산이 창 너비에 따라 달라지는 부분이 있어 좁은 화면에서 줄바꿈이 여러 번 일어나는지 확인해야 합니다. ".repeat(4);
    let unbroken = format!(
        "경로: /Users/demo/project/{}",
        "very-long-unbroken-segment-".repeat(8)
    );
    chat(
        fx,
        vec![
            message(1, "user", &paragraph),
            message(2, "assistant", &unbroken),
            message(3, "assistant", &paragraph),
        ],
    )
}

fn message(seq: u64, role: &str, content: &str) -> BotChatMessageView {
    BotChatMessageView {
        message_id: format!("bm-{seq}"),
        conversation_id: Some(CONVERSATION_ID.to_string()),
        role: role.to_string(),
        content: content.to_string(),
        page_seq: Some(seq.to_string()),
        content_revision: Some(1),
        phase: BotMessagePhase::Done,
        is_final: Some(true),
        ..Default::default()
    }
}

fn expected_unavailable() -> Vec<String> {
    vec![WRITE_SCOPE_NOTICE_UNAVAILABLE.to_string()]
}

fn expected_repo_tree() -> Vec<String> {
    vec![WRITE_SCOPE_NOTICE_REPO_TREE.to_string()]
}

fn expected_session_note() -> Vec<String> {
    vec![WRITE_SCOPE_SESSION_NOTE.to_string()]
}

fn write_scope_session_note(fx: &mut FixtureCx) -> GalleryView {
    let bot = BotListItemView {
        slug: "deep-drill".to_string(),
        write_mode: Some("workspace_write".to_string()),
        effective_write_scope: Some(EffectiveWriteScopeView::Known(BotEffectiveWriteScope {
            direct: BotDirectWriteScope::WorkspaceWrite,
        })),
        ..demo_bot()
    };
    permissions_tab_with(fx, bot, true)
}

fn write_scope_unavailable(fx: &mut FixtureCx) -> GalleryView {
    let bot = BotListItemView {
        write_mode: Some("read_only".to_string()),
        effective_write_scope: Some(EffectiveWriteScopeView::Known(BotEffectiveWriteScope {
            direct: BotDirectWriteScope::Unavailable {
                reason: BotWriteScopeReason::AsConfigured,
                blocked_by: "providers.agy_read_only".to_string(),
            },
        })),
        ..demo_bot()
    };
    permissions_tab(fx, bot)
}

fn write_scope_repo_tree(fx: &mut FixtureCx) -> GalleryView {
    let bot = BotListItemView {
        write_mode: Some("workspace_write".to_string()),
        effective_write_scope: Some(EffectiveWriteScopeView::Known(BotEffectiveWriteScope {
            direct: BotDirectWriteScope::ReadOnly {
                reason: BotWriteScopeReason::RepoTree,
            },
        })),
        ..demo_bot()
    };
    permissions_tab(fx, bot)
}

struct WriteScopeCardPreview {
    pane: Entity<BotsPane>,
    bot: BotListItemView,
    theme: ThemeMode,
}

impl Render for WriteScopeCardPreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme);
        let viewport_width = f32::from(window.viewport_size().width);
        let card_width = inspector_width_px(viewport_width) - 1.0 - 2.0 * space::S3_5U;
        div()
            .size_full()
            .overflow_hidden()
            .bg(rgb(palette.s1))
            .p(px(space::S3U))
            .child(
                div().w(px(card_width)).max_w_full().child(
                    self.pane
                        .read(cx)
                        .render_write_mode_card(&self.bot, palette),
                ),
            )
    }
}

fn permissions_tab(fx: &mut FixtureCx, bot: BotListItemView) -> GalleryView {
    permissions_tab_with(fx, bot, false)
}

fn permissions_tab_with(
    fx: &mut FixtureCx,
    bot: BotListItemView,
    toggle_deep_drill: bool,
) -> GalleryView {
    let theme = fx.theme;
    let pane = fx.app.new(|cx| {
        let mut pane = BotsPane::new(cx, noop_callbacks());
        if toggle_deep_drill {
            pane.toggle_bot_deep_drill(&bot, cx);
        }
        pane
    });
    let preview = fx.app.new(|_| WriteScopeCardPreview { pane, bot, theme });
    Box::new(move || preview.clone().into_any_element())
}

fn chat(fx: &mut FixtureCx, messages: Vec<BotChatMessageView>) -> GalleryView {
    chat_with_pages(fx, messages, false)
}

fn chat_with_pages(
    fx: &mut FixtureCx,
    messages: Vec<BotChatMessageView>,
    pages_enabled: bool,
) -> GalleryView {
    chat_with(fx, messages, demo_bot(), |pane, _| {
        if pages_enabled {
            pane.on_pages = Some(Arc::new(|_, _, _| {}));
        }
    })
}

fn paused(fx: &mut FixtureCx) -> GalleryView {
    let bot = BotListItemView {
        state: "paused".to_string(),
        ..demo_bot()
    };
    chat_with(fx, Vec::new(), bot, |_, _| {})
}

fn provider_not_seen_before(fx: &mut FixtureCx) -> GalleryView {
    chat_with(fx, Vec::new(), demo_bot(), |pane, cx| {
        let provider = PickerProvider {
            id: "provider-not-seen-before".to_string(),
            display_name: "처음 보는 프로바이더".to_string(),
            supports_effort: false,
            discovery_status: None,
            discovery_error: None,
            models: Vec::new(),
        };
        pane.set_picker_providers(vec![provider], cx);
    })
}

fn browser_wall(
    fx: &mut FixtureCx,
    prepare: fn(&mut BotsPane, &mut Context<BotsPane>),
) -> GalleryView {
    let messages = vec![message(1, "user", "책방 계정의 새 댓글을 정리해 주세요.")];
    let pane = chat_pane(fx, messages, demo_bot(), |_, _| {});
    pane.update(fx.app, |pane, cx| {
        pane.apply_browser_wall(
            BotBrowserWallEvent {
                bot_id: BOT_ID.to_string(),
                run_id: Some(WALL_RUN_ID.to_string()),
                wall_kind: "sign_in".to_string(),
                site_etld1: "example.com".to_string(),
                ..Default::default()
            },
            cx,
        );
        prepare(pane, cx);
    });
    Box::new(move || pane.clone().into_any_element())
}

fn chat_with(
    fx: &mut FixtureCx,
    messages: Vec<BotChatMessageView>,
    bot: BotListItemView,
    prepare: impl FnOnce(&mut BotsPane, &mut Context<BotsPane>),
) -> GalleryView {
    let pane = chat_pane(fx, messages, bot, prepare);
    Box::new(move || pane.clone().into_any_element())
}

fn chat_pane(
    fx: &mut FixtureCx,
    messages: Vec<BotChatMessageView>,
    bot: BotListItemView,
    prepare: impl FnOnce(&mut BotsPane, &mut Context<BotsPane>),
) -> Entity<BotsPane> {
    let theme = fx.theme;
    fx.app.new(|cx| {
        let mut pane = BotsPane::new(cx, noop_callbacks());
        prepare(&mut pane, cx);
        pane.set_theme(theme, cx);
        pane.set_bots(vec![bot], Some(BOT_ID.to_string()), cx);
        pane.select_bot_external(BOT_ID.to_string(), cx);
        pane.on_load_bot_messages_page = Some(Arc::new(|_| {}));
        pane.on_load_room_messages_page = Some(Arc::new(|_, _, _| {}));
        let generation = pane.current_request_generation(BOT_ID);
        pane.apply_bot_messages_page(
            BOT_ID,
            BotMessagesPageUpdate {
                requested_at: Instant::now(),
                request_generation: Some(generation),
                requested_conversation_id: Some(CONVERSATION_ID.to_string()),
                response_conversation_id: Some(CONVERSATION_ID.to_string()),
                before_seq: None,
                messages,
                has_more: false,
                next_before_seq: None,
            },
            cx,
        );
        pane
    })
}

fn demo_bot() -> BotListItemView {
    BotListItemView {
        bot_id: BOT_ID.to_string(),
        slug: "release-helper".to_string(),
        execution_mode: None,
        name: "배포 도우미".to_string(),
        role: "개발".to_string(),
        origin_template_id: None,
        conversation_id: Some(CONVERSATION_ID.to_string()),
        avatar_seed: None,
        exec_host_id: None,
        state: "idle".to_string(),
        autonomy_level: 1,
        approval_mode: None,
        write_mode: None,
        effective_write_scope: None,
        exec_tier: 1,
        policy_epoch: 1,
        soul_sha256: None,
        instructions_md: None,
        is_primary: true,
    }
}

fn noop_callbacks() -> BotsPaneCallbacks {
    BotsPaneCallbacks {
        on_run_prompt: Arc::new(|_, _| {}),
        on_toggle_state: Arc::new(|_, _| {}),
        on_set_approval_mode: Arc::new(|_, _, _| {}),
        on_toggle_estop: Arc::new(|_| {}),
        on_refresh: Arc::new(|| {}),
        on_resync_bot: Arc::new(|_| {}),
        on_open_web_bots: Arc::new(|| {}),
        on_open_confirm: Arc::new(|| {}),
        on_open_new_session: Arc::new(|| {}),
        on_submit_genui: Arc::new(|_, _, _| {}),
        on_set_browser_capabilities: Arc::new(|_, _, _| {}),
        on_resolve_browser_wall: Arc::new(|_, _, _| {}),
        on_open_mcp_settings: Arc::new(|| {}),
        on_open_routine_modal: Arc::new(|_, _| {}),
        on_toggle_routine_paused: Arc::new(|_, _, _| {}),
        on_delete_routine: Arc::new(|_, _| {}),
        on_dry_run_routine: Arc::new(|_, _| {}),
        on_open_workflow_modal: Arc::new(|_, _| {}),
        on_dry_run_workflow: Arc::new(|_, _| {}),
        on_run_workflow: Arc::new(|_, _| {}),
        on_delete_workflow: Arc::new(|_, _| {}),
        on_inspect_workflow_run: Arc::new(|_| {}),
        on_cancel_workflow_run: Arc::new(|_, _| {}),
        on_complete_workflow_handoff: Arc::new(|_, _, _, _| {}),
        on_upsert_binding: Arc::new(|_, _, _, _| {}),
        on_delete_binding: Arc::new(|_, _| {}),
        on_approve_send_preview: Arc::new(|_| {}),
        on_decide_bot_approval: Arc::new(|_, _| {}),
        on_deny_bot_approval: Arc::new(|_| {}),
        on_update_execution_mode: Arc::new(|_, _| {}),
        on_edit_bot_instructions: Arc::new(|_, _| {}),
        on_update_bot_avatar: Arc::new(|_, _| {}),
        on_update_bot_model: Arc::new(|_, _, _| {}),
        on_delete_bot: Arc::new(|_| {}),
        on_open_connections: Arc::new(|| {}),
        on_approve_qa_request: Arc::new(|_, _| {}),
        on_discard_qa_request: Arc::new(|_| {}),
        on_rerun_qa_job: Arc::new(|_, _| {}),
        on_open_task_qa: Arc::new(|_| {}),
        on_send_room_message: Arc::new(|_, _, _| {}),
        on_advance_room: Arc::new(|_, _| {}),
        on_halt_room: Arc::new(|_| {}),
        on_update_room: Arc::new(|_, _| {}),
        on_archive_room: Arc::new(|_| {}),
        on_open_image_preview: Arc::new(|_, _| {}),
        on_open_loopback_url: Arc::new(|_| {}),
    }
}
