use std::sync::Arc;
use std::time::Instant;

use desk_protocol::{
    BotApprovalCard, BotApprovalDescriptor, BotDirectWriteScope, BotEffectiveWriteScope,
    BotMessagePhase, BotWriteScopeReason, EffectiveWriteScopeView,
};
use gpui::{
    AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, Window, div, px, rgb,
};

use crate::bots_pane::{
    BotChatMessageView, BotListItemView, BotMessagesPageUpdate, BotsPane, BotsPaneCallbacks,
    WRITE_SCOPE_NOTICE_REPO_TREE, WRITE_SCOPE_NOTICE_UNAVAILABLE, WRITE_SCOPE_SESSION_NOTE,
    inspector_width_px,
};
use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};
use crate::room_name_edit::RoomNameEdit;
use crate::theme::{ThemeMode, ThemePalette, space};
use crate::ui_components::{stopped_run_cancel_label, stopped_run_notice};

const SOURCES: &[&str] = &[
    "bots_pane.rs",
    "room_execution_hold.rs",
    "bot_workflows_view.rs",
    "bot_genui_skills_view.rs",
    "dictation.rs",
];
const PROFILE_SOURCES: &[&str] = &["bots_pane.rs", "bot_profile.rs"];
const DECISION_SOURCES: &[&str] = &["ui_components/decision.rs", "bots_pane.rs", "main.rs"];
const ROOM_RENAME_SOURCES: &[&str] = &["bots_pane.rs", "room_name_edit.rs"];
const BOT_ID: &str = "bot-demo";
const CONVERSATION_ID: &str = "conv-demo";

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
    GalleryEntry {
        screen: ScreenId::BotsChat,
        state: "stopped-run",
        class: StateClass::Typical,
        build: stopped_run,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(|| {
            super::sv(&[
                stopped_run_notice(false),
                stopped_run_cancel_label(false),
                "!text:승인",
                "!text:거절",
            ])
        }),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::BotsChat,
        state: "profile-edit",
        class: StateClass::Typical,
        build: profile_edit,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: PROFILE_SOURCES,
        expect: Some(|| super::sv(&["id:decision-card", "봇 프로필 편집", "기본 아바타"])),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::BotsChat,
        state: "decision-confirm",
        class: StateClass::Blocked,
        build: decision_confirm,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: DECISION_SOURCES,
        expect: Some(|| {
            super::sv(&[
                "id:decision-card",
                "봇 일시 정지",
                "배포 도우미의 새 실행을 멈춥니다. 대기 요청은 거절되고, 대기 중이거나 승인된 항목은 무효가 되며 열린 문서 초안은 취소됩니다. 진행 중인 답변은 대화에서 답변 멈추기를 눌러 멈추세요. 다른 봇과 예약 설정은 유지됩니다.",
            ])
        }),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::BotsChat,
        state: "room-rename",
        class: StateClass::Typical,
        build: room_rename,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: ROOM_RENAME_SOURCES,
        expect: Some(|| super::sv(&["그룹 이름"])),
        min_nodes: Some(10),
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

struct BotProfilePreview {
    pane: Entity<BotsPane>,
    bot: BotListItemView,
    opened: bool,
}

impl Render for BotProfilePreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.opened {
            self.opened = true;
            let bot = self.bot.clone();
            self.pane.update(cx, |pane, cx| {
                pane.edit_profile(&bot, window, cx);
            });
        }
        div().size_full().child(self.pane.clone())
    }
}

fn profile_edit(fx: &mut FixtureCx) -> GalleryView {
    let theme = fx.theme;
    let bot = demo_bot();
    let bot_for_pane = bot.clone();
    let pane = fx.app.new(|cx| {
        let mut pane = BotsPane::new(cx, noop_callbacks());
        pane.set_theme(theme, cx);
        pane.set_bots(vec![bot_for_pane], Some(BOT_ID.to_string()), cx);
        pane.select_bot_external(BOT_ID.to_string(), cx);
        pane
    });
    let preview = fx.app.new(|_| BotProfilePreview {
        pane,
        bot,
        opened: false,
    });
    Box::new(move || preview.clone().into_any_element())
}

struct DecisionConfirmPreview {
    pane: Entity<BotsPane>,
    focus: crate::ui_components::decision::DecisionFocus,
    theme: ThemeMode,
}

impl DecisionConfirmPreview {
    fn finish(&mut self, _confirm: bool, _window: &mut Window, _cx: &mut Context<Self>) {}
}

impl Render for DecisionConfirmPreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme);
        div().relative().size_full().child(self.pane.clone()).child(
            crate::render_delete_confirm_modal(
                &crate::PendingDeleteConfirm::PauseBot {
                    bot_id: BOT_ID.to_string(),
                    bot_name: demo_bot().name,
                },
                &self.focus,
                palette,
                Self::finish,
                window,
                cx,
            ),
        )
    }
}

fn decision_confirm(fx: &mut FixtureCx) -> GalleryView {
    let theme = fx.theme;
    let bot = demo_bot();
    let pane = fx.app.new(|cx| {
        let mut pane = BotsPane::new(cx, noop_callbacks());
        pane.set_theme(theme, cx);
        pane.set_bots(vec![bot], Some(BOT_ID.to_string()), cx);
        pane.select_bot_external(BOT_ID.to_string(), cx);
        pane
    });
    let preview = fx.app.new(|cx| DecisionConfirmPreview {
        pane,
        focus: crate::ui_components::decision::DecisionFocus::new(cx, 0),
        theme,
    });
    Box::new(move || preview.clone().into_any_element())
}

struct RoomNameEditPreview {
    pane: Entity<BotsPane>,
    edit: Option<RoomNameEdit>,
    theme: ThemeMode,
}

impl Render for RoomNameEditPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme);
        let theme = self.theme;
        let row = self.pane.update(cx, |_, cx| {
            let edit = self.edit.get_or_insert_with(|| {
                let room: desk_protocol::RoomSummary = serde_json::from_value(serde_json::json!({
                    "roomId": "room-demo",
                    "name": "릴리즈 점검 방",
                    "mode": "pipeline",
                    "state": "idle",
                    "coordinatorBotId": BOT_ID,
                    "turnOwner": null,
                    "turnSeq": 1,
                    "hopCount": 0,
                    "maxHops": 4,
                    "standupNextIndex": 0,
                    "policyEpoch": 1,
                    "taint": 0,
                    "starterPrompt": null,
                    "members": [{ "botId": BOT_ID, "role": "coordinator" }],
                    "messages": [],
                    "createdAt": "2026-12-01T00:00:00Z",
                    "updatedAt": "2026-12-01T00:00:00Z"
                }))
                .expect("gallery room summary");
                RoomNameEdit::open(&room, theme, cx)
            });
            edit.row(palette, cx)
        });
        div()
            .size_full()
            .bg(rgb(palette.s1))
            .p(px(space::S4U))
            .child(div().w_full().max_w(px(560.0)).child(row))
    }
}

fn room_rename(fx: &mut FixtureCx) -> GalleryView {
    let theme = fx.theme;
    let pane = fx.app.new(|cx| {
        let mut pane = BotsPane::new(cx, noop_callbacks());
        pane.set_theme(theme, cx);
        pane
    });
    let preview = fx.app.new(|_| RoomNameEditPreview {
        pane,
        edit: None,
        theme,
    });
    Box::new(move || preview.clone().into_any_element())
}

fn chat(fx: &mut FixtureCx, messages: Vec<BotChatMessageView>) -> GalleryView {
    chat_with_pages(fx, messages, false)
}

fn stopped_run(fx: &mut FixtureCx) -> GalleryView {
    let card = BotApprovalCard {
        card_id: "needs_you:run-1".to_string(),
        approval_id: "needs_you:run-1".to_string(),
        kind: "question".to_string(),
        bot_id: BOT_ID.to_string(),
        run_id: "run-1".to_string(),
        source: "needs_you_run".to_string(),
        descriptor: BotApprovalDescriptor {
            action_class: "resume_run".to_string(),
            ..Default::default()
        },
        ..Default::default()
    };
    let messages = vec![message(1, "user", "아침 뉴스를 정리해 주세요.")];
    chat_with_cards(fx, messages, demo_bot(), vec![card], |_, _| {})
}

fn chat_with_pages(
    fx: &mut FixtureCx,
    messages: Vec<BotChatMessageView>,
    pages_enabled: bool,
) -> GalleryView {
    chat_with(fx, messages, demo_bot(), |pane, _| {
        if pages_enabled {
            pane.on_pages = Some(Arc::new(|_, _, _| {}));
            pane.open_bot_header_menu_at(gpui::point(px(0.0), px(0.0)));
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

fn chat_with(
    fx: &mut FixtureCx,
    messages: Vec<BotChatMessageView>,
    bot: BotListItemView,
    prepare: impl FnOnce(&mut BotsPane, &mut Context<BotsPane>),
) -> GalleryView {
    chat_with_cards(fx, messages, bot, Vec::new(), prepare)
}

fn chat_with_cards(
    fx: &mut FixtureCx,
    messages: Vec<BotChatMessageView>,
    bot: BotListItemView,
    cards: Vec<BotApprovalCard>,
    prepare: impl FnOnce(&mut BotsPane, &mut Context<BotsPane>),
) -> GalleryView {
    let theme = fx.theme;
    let pane = fx.app.new(|cx| {
        let mut pane = BotsPane::new(cx, noop_callbacks());
        pane.set_theme(theme, cx);
        pane.set_bots(vec![bot], Some(BOT_ID.to_string()), cx);
        pane.select_bot_external(BOT_ID.to_string(), cx);
        pane.set_bot_approval_cards(cards, cx);
        prepare(&mut pane, cx);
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
    });
    Box::new(move || pane.clone().into_any_element())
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
        project_id: None,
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
        on_open_routine_modal: Arc::new(|_, _| {}),
        on_delete_routine: Arc::new(|_, _| {}),
        on_dry_run_routine: Arc::new(|_, _| {}),
        on_open_workflow_modal: Arc::new(|_, _| {}),
        on_dry_run_workflow: Arc::new(|_, _| {}),
        on_run_workflow: Arc::new(|_, _| {}),
        on_delete_workflow: Arc::new(|_, _| {}),
        on_inspect_workflow_run: Arc::new(|_| {}),
        on_cancel_workflow_run: Arc::new(|_, _| {}),
        on_complete_workflow_handoff: Arc::new(|_, _, _, _| {}),
        on_load_workflow_trial_tools: Arc::new(|_| {}),
        on_create_workflow_trial: Arc::new(|_, _, _| {}),
        on_confirm_workflow_trial: Arc::new(|_, _, _, _| {}),
        on_cancel_workflow_trial: Arc::new(|_, _, _| {}),
        on_adopt_workflow_trial: Arc::new(|_, _, _, _| {}),
        on_delete_workflow_trial: Arc::new(|_, _, _| {}),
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
        on_update_room: Arc::new(|_, _, _| {}),
        on_archive_room: Arc::new(|_| {}),
        on_open_image_preview: Arc::new(|_, _| {}),
        on_open_loopback_url: Arc::new(|_| {}),
    }
}
