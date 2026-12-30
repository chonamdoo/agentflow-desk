use std::cell::RefCell;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use desk_protocol::{
    AccountAuthState, AccountQuotaSnapshot, BotApprovalCard, HostCompatibility, HostDeploymentKind,
    NetworkAddress, NetworkAddressKind, NetworkListeningMode, NetworkStatus, ProfileIsolation,
    ProviderAccount, ProviderAccountAuthMode, ProviderAccountStatus, ProviderAccountWithStatus,
    RemoteDevice,
};
use gpui::{
    AnyElement, App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement,
    ParentElement, Pixels, Render, SharedString, Styled, TextRun, Window, WindowBounds,
    WindowOptions, canvas, div, point, px, rgb, rgba, size,
};

use crate::bots_pane::{BotListItemView, BotsPane, BotsPaneCallbacks};
use crate::inbox_pane::{InboxItemView, InboxPane};
use crate::mobile_pairing_view::{
    MobilePairingCallbacks, MobilePairingMeasuredBounds, MobilePairingView,
};
use crate::provider_accounts_view::{
    ProviderAccountsViewState, render_provider_accounts_settings_observed,
};
use crate::selectable_text::{ChatTextSelection, SelectableText, SharedChatTextSelection};
use crate::settings_pane::{SettingsPane, SettingsPaneCallbacks};
use crate::theme::{MONO_FONT_FAMILY, ThemeMode, ThemePalette, radius};
use crate::thread_pane::{
    MessageBlock, ThreadPane, parse_streaming_message_blocks, render_inline_markdown,
};
use crate::ui_components::factory_stop::FactoryStopControl;
use crate::ui_components::{
    explain_bot_approval_reason_ko, explain_inbox_approval_reason_ko,
    render_approval_reason_callout, render_modal_scrim,
};

const EPS: f32 = 1.5;

fn px_f(v: Pixels) -> f32 {
    f32::from(v)
}

fn prepaint_sized(element: AnyElement, width: f32, height: f32, window: &mut Window, cx: &mut App) {
    let mut root = div()
        .w(px(width))
        .h(px(height))
        .child(element)
        .into_any_element();
    root.prepaint_as_root(
        point(px(0.0), px(0.0)),
        size(
            AvailableSpace::Definite(px(width)),
            AvailableSpace::Definite(px(height)),
        ),
        window,
        cx,
    );
}

fn check_vertical_crush(label: &str, b: Bounds<Pixels>, failures: &mut Vec<String>) {
    let w = px_f(b.size.width);
    let h = px_f(b.size.height);
    if w < 28.0 && h > 44.0 {
        failures.push(format!(
            "{label}: vertical crush detected w={w:.1} (<28.0) h={h:.1} (>44.0)"
        ));
    }
}

fn check_symmetric_padding(
    label: &str,
    outer: Bounds<Pixels>,
    children: &[Bounds<Pixels>],
    failures: &mut Vec<String>,
) -> (f32, f32, f32) {
    if children.is_empty() {
        failures.push(format!("{label}: missing children for padding check"));
        return (0.0, 0.0, 0.0);
    }
    let min_top = children
        .iter()
        .map(|c| px_f(c.top()))
        .fold(f32::INFINITY, f32::min);
    let max_bottom = children
        .iter()
        .map(|c| px_f(c.bottom()))
        .fold(f32::NEG_INFINITY, f32::max);
    let top_pad = min_top - px_f(outer.top());
    let bottom_pad = px_f(outer.bottom()) - max_bottom;
    let delta = (top_pad - bottom_pad).abs();
    if top_pad < -0.5 || bottom_pad < -0.5 {
        failures.push(format!(
            "{label}: negative padding top={top_pad:.2} bottom={bottom_pad:.2}"
        ));
    }
    if delta > EPS {
        failures.push(format!(
            "{label}: asymmetric padding |top - bottom|={delta:.2} (> {EPS:.1}) top={top_pad:.2} bottom={bottom_pad:.2}"
        ));
    }
    (top_pad, bottom_pad, delta)
}

fn prepaint_measured(
    el: AnyElement,
    outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>>,
    width: f32,
    height: f32,
    window: &mut Window,
    cx: &mut App,
) -> Bounds<Pixels> {
    let outer_cap = Rc::clone(&outer_slot);
    let mut root = div()
        .w(px(width))
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *outer_cap.borrow_mut() = Some(first);
            }
        })
        .child(el)
        .into_any_element();
    root.prepaint_as_root(
        point(px(0.0), px(0.0)),
        size(
            AvailableSpace::Definite(px(width)),
            AvailableSpace::Definite(px(height)),
        ),
        window,
        cx,
    );
    outer_slot.borrow().unwrap_or_default()
}

fn sample_devices(count: usize) -> Vec<RemoteDevice> {
    let templates = [
        (
            "Mozilla/5.0 (iPhone; CPU iPhone OS 19_1 like Mac OS X) AppleWebKit/605.1.15 Safari/605.1.15",
            Some("mobile:standard"),
            true,
            true,
        ),
        (
            "Mozilla/5.0 (Linux; Android 15; Pixel 9 Mobile) Chrome/131.0.0.0",
            Some("mobile:readonly"),
            false,
            false,
        ),
        (
            "내 안드로이드 태블릿 — 한국어 기기 이름이 길어져도 줄바꿈 시 찌그러지지 않아야 함",
            Some("qa:node"),
            false,
            true,
        ),
        (
            "맥북 프로 원격 터미널",
            Some("desktop:attach"),
            false,
            false,
        ),
    ];
    (0..count)
        .map(|ix| {
            let (label, scope, current, bio) = templates[ix % templates.len()];
            RemoteDevice {
                id: format!("dev-{ix}"),
                label: if ix >= templates.len() {
                    format!("{label} #{ix}")
                } else {
                    label.to_string()
                },
                platform: Some("mobile".to_string()),
                scope: scope.map(ToString::to_string),
                bound_host: Some("100.64.0.12:4317".to_string()),
                address: Some(format!("192.168.1.{}", 20 + ix)),
                created_at: "2026-12-01T00:00:00Z".to_string(),
                last_seen_at: "2026-12-01T00:05:00Z".to_string(),
                expires_at: "2026-12-28T10:00:00.000Z".to_string(),
                biometric_key_registered: bio,
                current,
            }
        })
        .collect()
}

fn measure_connected_devices(window: &mut Window, cx: &mut App, failures: &mut Vec<String>) {
    let factory_stop = cx.new(|_| FactoryStopControl::new(|_| false));
    let pane = cx.new(|cx| SettingsPane::new(cx, factory_stop, SettingsPaneCallbacks::default()));

    for count in [0usize, 2, 10] {
        pane.update(cx, |p, cx| {
            p.connected_devices = sample_devices(count);
            cx.notify();
        });
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            for width in [380.0_f32, 760.0] {
                let outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
                let children_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> =
                    Rc::new(RefCell::new(Vec::new()));
                let children_cap = Rc::clone(&children_slot);
                let card = pane
                    .update(cx, |p, cx| p.render_connected_devices_card(palette, cx))
                    .on_children_prepainted(move |kids, _, _| {
                        *children_cap.borrow_mut() = kids;
                    })
                    .into_any_element();
                let outer = prepaint_measured(card, outer_slot, width, 1200.0, window, cx);
                let children = children_slot.borrow().clone();
                let tag = format!("connected_devices({count})/{mode:?}@{width:.0}");
                let (top_p, bot_p, delta) =
                    check_symmetric_padding(&tag, outer, &children, failures);
                let mut min_w = f32::MAX;
                let mut max_h = 0.0_f32;
                for (ix, child) in children.iter().enumerate() {
                    check_vertical_crush(&format!("{tag}#child{ix}"), *child, failures);
                    min_w = min_w.min(px_f(child.size.width));
                    max_h = max_h.max(px_f(child.size.height));
                    if px_f(child.right()) > px_f(outer.right()) + EPS {
                        failures.push(format!("{tag}: child#{ix} overflow right"));
                    }
                }
                println!(
                    "MEASURED|connected_devices|n={count}|{mode:?}|{width:.0}|{:.1}x{:.1}|{top_p:.2}|{bot_p:.2}|{delta:.2}|{min_w:.1}|{max_h:.1}",
                    px_f(outer.size.width),
                    px_f(outer.size.height)
                );
            }
        }
    }
}

fn measure_approval_reason_callouts(window: &mut Window, cx: &mut App, failures: &mut Vec<String>) {
    let inbox_reason = explain_inbox_approval_reason_ko(
        "approval",
        "외부 저장소 수정 및 셸 명령 실행 승인",
        "Supervised mode: every edit and command needs approval\n$ cargo test --workspace",
    );
    let bot_card: BotApprovalCard = serde_json::from_value(serde_json::json!({
        "cardId": "needs_you:run_layout",
        "approvalId": "needs_you:run_layout",
        "kind": "approval",
        "botId": "bot-1",
        "botName": "코딩 봇",
        "runId": "run_layout",
        "descriptor": {
            "tool": "send_slack_message",
            "actionClass": "external_send",
            "target": "#ops-alerts"
        },
        "payloadSha256": "a".repeat(64),
        "policyEpoch": 1,
        "source": "needs_you_run"
    }))
    .expect("bot card");
    let bot_reason = explain_bot_approval_reason_ko(&bot_card);

    for (kind, reason) in [
        ("inbox_reason", inbox_reason.as_str()),
        ("bot_reason", bot_reason.as_str()),
    ] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            for width in [340.0_f32, 760.0] {
                let outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
                let children_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> =
                    Rc::new(RefCell::new(Vec::new()));
                let children_cap = Rc::clone(&children_slot);
                let el = render_approval_reason_callout(palette, reason)
                    .on_children_prepainted(move |kids, _, _| {
                        *children_cap.borrow_mut() = kids;
                    })
                    .into_any_element();
                let outer = prepaint_measured(el, outer_slot, width, 400.0, window, cx);
                let children = children_slot.borrow().clone();
                let tag = format!("{kind}/{mode:?}@{width:.0}");
                let (top_p, bot_p, delta) =
                    check_symmetric_padding(&tag, outer, &children, failures);
                let mut min_w = f32::MAX;
                let mut max_h = 0.0_f32;
                for (ix, child) in children.iter().enumerate() {
                    check_vertical_crush(&format!("{tag}#child{ix}"), *child, failures);
                    min_w = min_w.min(px_f(child.size.width));
                    max_h = max_h.max(px_f(child.size.height));
                    if px_f(child.right()) > px_f(outer.right()) + EPS {
                        failures.push(format!("{tag}: child#{ix} overflow right"));
                    }
                }
                if let Some(pill) = children.first()
                    && (px_f(pill.size.width) < 28.0 || px_f(pill.size.height) > 44.0)
                {
                    failures.push(format!("{tag}: pill wrapped unexpectedly {pill:?}"));
                }
                println!(
                    "MEASURED|approval_callout|{kind}|{mode:?}|{width:.0}|{:.1}x{:.1}|{top_p:.2}|{bot_p:.2}|{delta:.2}|{min_w:.1}|{max_h:.1}",
                    px_f(outer.size.width),
                    px_f(outer.size.height)
                );
            }
        }
    }

    let inbox_probe = Arc::new(Mutex::new(BTreeMap::new()));
    let inbox_pane = cx.new(|cx| {
        let mut p = InboxPane::new(
            cx,
            Arc::new(|_, _| {}),
            Arc::new(|_| {}),
            Arc::new(|_| {}),
            Arc::new(|_, _| {}),
        );
        p.layout_probe = Some(Arc::clone(&inbox_probe));
        p.set_items(vec![InboxItemView {
            id: "apr-1".to_string(),
            kind: "approval".to_string(),
            status: "open".to_string(),
            priority: "high".to_string(),
            title: "파일 수정 및 테스트 실행 승인 요청".to_string(),
            body: "Supervised mode: every edit and command needs approval".to_string(),
            project_id: Some("p-1".to_string()),
            session_id: Some("s-1".to_string()),
            request_id: Some("req-1".to_string()),
            is_factory_paused: false,
        }]);
        p.set_bot_approvals(vec![bot_card.clone()]);
        p.selected_item_id = Some("apr-1".to_string());
        p
    });
    let thread_pane = cx.new(|cx| {
        let mut p = ThreadPane::new(cx, Arc::new(|_| {}), Arc::new(|| {}), Arc::new(|| {}));
        p.pending_approvals = vec![InboxItemView {
            id: "apr-thread-1".to_string(),
            kind: "approval".to_string(),
            status: "open".to_string(),
            priority: "high".to_string(),
            title: "외부 파일 수정 확인".to_string(),
            body: "Writing files outside the workspace requires approval".to_string(),
            project_id: Some("p-1".to_string()),
            session_id: Some("s-1".to_string()),
            request_id: Some("req-t1".to_string()),
            is_factory_paused: false,
        }];
        p
    });
    let bots_pane = cx.new(|cx| {
        let mut p = BotsPane::new(
            cx,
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
            },
        );
        let bot = BotListItemView {
            bot_id: "bot-1".to_string(),
            slug: "coding".to_string(),
            execution_mode: None,
            name: "코딩".to_string(),
            role: "코딩".to_string(),
            avatar_seed: None,
            exec_host_id: None,
            origin_template_id: None,
            conversation_id: Some("conv-bot-1".to_string()),
            project_id: None,
            state: "waiting".to_string(),
            autonomy_level: 0,
            approval_mode: Some("ask_every_time".to_string()),
            write_mode: None,
            effective_write_scope: None,
            exec_tier: 1,
            policy_epoch: 1,
            soul_sha256: None,
            instructions_md: None,
            is_primary: true,
        };
        p.set_bots(vec![bot], None, cx);
        p.set_bot_approval_cards(vec![bot_card], cx);
        p
    });
    for (name, view) in [
        ("inbox_pane", inbox_pane.into_any_element()),
        ("thread_pane", thread_pane.into_any_element()),
        ("bots_pane", bots_pane.into_any_element()),
    ] {
        prepaint_sized(view, 900.0, 720.0, window, cx);
        let map = inbox_probe.lock().expect("probe");
        for (k, b) in map.iter() {
            check_vertical_crush(&format!("{name}:{k}"), *b, failures);
        }
    }
}

fn render_streaming_markdown_preview(
    markdown: &str,
    palette: &'static ThemePalette,
    selection: SharedChatTextSelection,
    focus_handle: gpui::FocusHandle,
) -> gpui::Div {
    let blocks = parse_streaming_message_blocks(markdown);
    let mut content = div()
        .w_full()
        .min_w_0()
        .max_w_full()
        .flex()
        .flex_col()
        .gap(px(10.0));
    let md_style = crate::thread_pane::MarkdownBlockStyle {
        palette,
        base_color: rgb(palette.fg),
        code_bg: palette.inline_code_bg(),
        text_size_px: 14.0,
        line_height_px: 24.0,
    };
    let md_ctx = crate::thread_pane::MarkdownBlockTextCtx {
        card_ix: 0,
        section: 1,
        next_block_seq: crate::thread_pane::MarkdownBlockTextCtx::new_counter(),
        selection: Rc::clone(&selection),
        focus_handle: focus_handle.clone(),
        on_click_link: None,
    };
    for (b_ix, block) in blocks.into_iter().enumerate() {
        match block {
            MessageBlock::Prose(prose) | MessageBlock::A2UiSentinel { raw: prose, .. } => {
                content = content.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(px(14.0))
                        .line_height(px(24.0))
                        .text_color(rgb(palette.fg))
                        .child(SelectableText::new(
                            md_ctx.next_block_id(),
                            render_inline_markdown(
                                &prose,
                                palette,
                                rgb(palette.fg),
                                md_style.code_bg,
                            ),
                            Rc::clone(&selection),
                            focus_handle.clone(),
                            palette.mode,
                        )),
                );
            }
            MessageBlock::Heading { level, text } => {
                content = content.child(crate::thread_pane::render_markdown_heading_block(
                    level,
                    &text,
                    md_style,
                    Some(&md_ctx),
                ));
            }
            MessageBlock::BulletList { ordered, items } => {
                content = content.child(crate::thread_pane::render_markdown_list_block(
                    ordered,
                    &items,
                    md_style,
                    Some(&md_ctx),
                ));
            }
            MessageBlock::Blockquote(quote) => {
                content = content.child(crate::thread_pane::render_markdown_blockquote_block(
                    &quote,
                    md_style,
                    Some(&md_ctx),
                ));
            }
            MessageBlock::Table { headers, rows } => {
                content = content.child(crate::thread_pane::render_markdown_table_block(
                    ("ux-md-table", b_ix),
                    &headers,
                    &rows,
                    md_style,
                    Some(&md_ctx),
                ));
            }
            MessageBlock::Code {
                lang,
                content: code,
                closed: _,
            } => {
                let mut code_box = div()
                    .w_full()
                    .min_w_0()
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .overflow_hidden();
                if let Some(language) = lang {
                    code_box = code_box.child(
                        div()
                            .px(px(12.0))
                            .py(px(6.0))
                            .bg(rgb(palette.s1))
                            .border_b_1()
                            .border_color(rgba(palette.line))
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(11.0))
                            .text_color(rgb(palette.fg4))
                            .child(language),
                    );
                }
                let display_code = if code.is_empty() {
                    " ".to_string()
                } else {
                    code
                };
                code_box = code_box.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .px(px(12.0))
                        .py(px(12.0))
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(12.0))
                        .line_height(px(19.5))
                        .text_color(rgb(palette.fg2))
                        .child(SelectableText::new(
                            md_ctx.next_block_id(),
                            gpui::StyledText::new(display_code),
                            Rc::clone(&selection),
                            focus_handle.clone(),
                            palette.mode,
                        )),
                );
                content = content.child(code_box);
            }
        }
    }
    content
}

fn measure_streaming_markdown(window: &mut Window, cx: &mut App, failures: &mut Vec<String>) {
    let selection = ChatTextSelection::shared();
    let focus_handle = cx.focus_handle();
    let step_a = "완료된 한국어 설명 문단입니다. 스트리밍 중에도 앞선 블록 높이가 흔들리지 않아야 합니다.\n\n```rust\nfn stable_head() -> usize {\n    42\n}\n```\n진행 중인 **굵은 텍스트 `인라인코드";
    let step_b = "완료된 한국어 설명 문단입니다. 스트리밍 중에도 앞선 블록 높이가 흔들리지 않아야 합니다.\n\n```rust\nfn stable_head() -> usize {\n    42\n}\n```\n진행 중인 **굵은 텍스트 `인라인코드` 마무리**\n\n```ts\nconst streaming = true;";

    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let palette = ThemePalette::for_mode(mode);
        for width in [340.0_f32, 780.0] {
            let outer_a_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
            let kids_a_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
            let kids_a_cap = Rc::clone(&kids_a_slot);
            let el_a = div()
                .w_full()
                .py(px(12.0))
                .child(
                    render_streaming_markdown_preview(
                        step_a,
                        palette,
                        Rc::clone(&selection),
                        focus_handle.clone(),
                    )
                    .on_children_prepainted(move |kids, _, _| {
                        *kids_a_cap.borrow_mut() = kids;
                    }),
                )
                .into_any_element();
            let _outer_a = prepaint_measured(el_a, outer_a_slot, width, 900.0, window, cx);
            let kids_a = kids_a_slot.borrow().clone();

            let outer_b_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
            let kids_b_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
            let kids_b_cap = Rc::clone(&kids_b_slot);
            let el_b = div()
                .w_full()
                .py(px(12.0))
                .child(
                    render_streaming_markdown_preview(
                        step_b,
                        palette,
                        Rc::clone(&selection),
                        focus_handle.clone(),
                    )
                    .on_children_prepainted(move |kids, _, _| {
                        *kids_b_cap.borrow_mut() = kids;
                    }),
                )
                .into_any_element();
            let outer_b = prepaint_measured(el_b, outer_b_slot, width, 900.0, window, cx);
            let kids_b = kids_b_slot.borrow().clone();

            let tag = format!("streaming_md/{mode:?}@{width:.0}");
            let (top_p, bot_p, delta) = check_symmetric_padding(&tag, outer_b, &kids_b, failures);
            if kids_a.len() >= 2 && kids_b.len() >= 2 {
                let head_h_diff = (px_f(kids_a[0].size.height) - px_f(kids_b[0].size.height)).abs()
                    + (px_f(kids_a[1].size.height) - px_f(kids_b[1].size.height)).abs();
                if head_h_diff > EPS {
                    failures.push(format!(
                        "{tag}: head block height jumped by {head_h_diff:.2}px"
                    ));
                }
            }
            let mut min_w = f32::MAX;
            let mut max_h = 0.0_f32;
            for (ix, child) in kids_b.iter().enumerate() {
                check_vertical_crush(&format!("{tag}#block{ix}"), *child, failures);
                min_w = min_w.min(px_f(child.size.width));
                max_h = max_h.max(px_f(child.size.height));
                if px_f(child.right()) > px_f(outer_b.right()) + EPS {
                    failures.push(format!("{tag}: block#{ix} overflow right"));
                }
            }
            println!(
                "MEASURED|streaming_md|multi_block|{mode:?}|{width:.0}|{:.1}x{:.1}|{top_p:.2}|{bot_p:.2}|{delta:.2}|{min_w:.1}|{max_h:.1}",
                px_f(outer_b.size.width),
                px_f(outer_b.size.height)
            );
        }
    }
}

fn coretext_single_line_width(text: &str, font_size: f32, window: &mut Window) -> f32 {
    let display: SharedString = text.to_string().into();
    let runs = [TextRun {
        len: display.len(),
        font: window.text_style().font(),
        color: rgb(0xffffff).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }];
    let shaped = window
        .text_system()
        .shape_line(display, px(font_size), &runs, None);
    px_f(shaped.width)
}

fn measure_mobile_pairing_modal_and_devices(
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let callbacks = MobilePairingCallbacks {
        on_refresh: Arc::new(|| {}),
        on_issue_mobile_pair: Arc::new(|_| {}),
        on_toggle_tailscale: Arc::new(|_| {}),
        on_issue_tailscale_pair: Arc::new(|_| {}),
        on_revoke_device: Arc::new(|_| {}),
        on_revoke_all_devices: Arc::new(|| {}),
        on_close: Arc::new(|| {}),
    };

    for count in [0usize, 2, 10] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            for (vp_w, vp_h) in [
                (420.0_f32, 640.0),
                (560.0, 640.0),
                (900.0, 640.0),
                (1280.0, 800.0),
            ] {
                let measured_slot: Rc<RefCell<Option<MobilePairingMeasuredBounds>>> =
                    Rc::new(RefCell::new(None));
                let cap = Rc::clone(&measured_slot);
                let devices: Vec<RemoteDevice> = sample_devices(count)
                    .into_iter()
                    .enumerate()
                    .map(|(ix, mut d)| {
                        if ix == 0 {
                            d.address = None;
                            d.bound_host = None;
                        } else if ix == 1 {
                            d.address = None;
                            d.bound_host = Some("macbookpro-office.tail64535c.ts.net".to_string());
                            d.last_seen_at = "2026-11-30T23:43:20.000Z".to_string();
                            d.created_at = "2026-11-25T23:58:20.000Z".to_string();
                        }
                        d
                    })
                    .collect();

                let view = cx.new(|cx| {
                    let mut v = MobilePairingView::new(cx, callbacks.clone());
                    v.theme_mode = mode;
                    v.now_override_secs = Some(1_796_083_100);
                    v.network = NetworkStatus {
                        enabled: true,
                        password_set: true,
                        password_set_at: Some("2026-11-29T00:00:00.000Z".to_string()),
                        remote: false,
                        listening: NetworkListeningMode::Loopback,
                        port: 4317,
                        addresses: vec![NetworkAddress {
                            label: "이 컴퓨터".to_string(),
                            interface_name: None,
                            host: "127.0.0.1".to_string(),
                            url: "http://127.0.0.1:4317".to_string(),
                            kind: NetworkAddressKind::Local,
                        }],
                        candidates: Vec::new(),
                        devices,
                    };
                    v.layout_observer = Some(Rc::new(move |snap| {
                        *cap.borrow_mut() = Some(snap);
                    }));
                    v
                });

                let scrim = render_modal_scrim(palette, view.clone()).into_any_element();
                prepaint_sized(scrim, vp_w, vp_h, window, cx);

                let snap = measured_slot.borrow().clone().unwrap_or_default();
                let tag = format!("mobile_pairing_modal(n={count})/{mode:?}@{vp_w:.0}x{vp_h:.0}");
                for (dev_ix, meta_b) in snap.device_meta_bounds.iter().take(2).enumerate() {
                    let meta_text = snap
                        .device_meta_texts
                        .get(dev_ix)
                        .map(String::as_str)
                        .unwrap_or("");
                    let shaped_w = coretext_single_line_width(meta_text, 11.0, window);
                    let rendered_w = px_f(meta_b.size.width);
                    let rendered_h = px_f(meta_b.size.height);
                    check_vertical_crush(&format!("{tag}:meta{dev_ix}"), *meta_b, failures);
                    if rendered_w < 160.0 {
                        failures.push(format!(
                            "{tag}: meta{dev_ix} collapsed rendered_w={rendered_w:.1} (<160.0) h={rendered_h:.1}"
                        ));
                    }
                    if rendered_w + 1.0 < shaped_w && rendered_h < 28.0 {
                        failures.push(format!(
                            "{tag}: meta{dev_ix} truncated instead of wrapping rendered={rendered_w:.1}x{rendered_h:.1} coretext_w={shaped_w:.1} text={meta_text:?}"
                        ));
                    }
                    if vp_w >= 900.0 && rendered_w + 1.0 < shaped_w {
                        failures.push(format!(
                            "{tag}: meta{dev_ix} unexpectedly clipped at wide viewport rendered_w={rendered_w:.1} < coretext_w={shaped_w:.1}"
                        ));
                    }
                    if let Some(row_kids) = snap.device_row_children.get(dev_ix) {
                        for (k_ix, kid) in row_kids.iter().enumerate() {
                            check_vertical_crush(
                                &format!("{tag}:row{dev_ix}#kid{k_ix}"),
                                *kid,
                                failures,
                            );
                        }
                    }
                    println!(
                        "MEASURED|mobile_device_meta|n={count}|dev={dev_ix}|{mode:?}|{vp_w:.0}x{vp_h:.0}|{rendered_w:.1}x{rendered_h:.1}|coretext={shaped_w:.1}"
                    );
                }

                if count == 10 && vp_h <= 640.0 {
                    let (max_off, bounds) =
                        view.read_with(cx, |v, _| (v.scroll.max_offset(), v.scroll.bounds()));
                    if px_f(max_off.height) <= 1.0 {
                        failures.push(format!(
                            "{tag}: expected overflow scroll max_offset.height > 1.0, got {:.1}",
                            px_f(max_off.height)
                        ));
                    } else {
                        view.update(cx, |v, _| {
                            v.scroll.set_offset(point(px(0.0), -max_off.height));
                        });
                        let scrim_bottom =
                            render_modal_scrim(palette, view.clone()).into_any_element();
                        prepaint_sized(scrim_bottom, vp_w, vp_h, window, cx);
                        let snap_bottom = measured_slot.borrow().clone().unwrap_or_default();
                        let last_sec_bottom = snap_bottom
                            .body_sections
                            .last()
                            .map(|b| px_f(b.bottom()))
                            .unwrap_or(f32::MAX);
                        let vp_bottom = px_f(bounds.bottom());
                        if last_sec_bottom > vp_bottom + 24.0 {
                            failures.push(format!(
                                "{tag}: bottom device section unreachable after max scroll last_bottom={last_sec_bottom:.1} > vp_bottom={vp_bottom:.1}"
                            ));
                        }
                        println!(
                            "MEASURED|scroll_reachability|mobile_pairing_modal|n={count}|{mode:?}|{vp_w:.0}x{vp_h:.0}|vp_h={:.1}|max_scroll_y={:.1}|last_bottom={last_sec_bottom:.1}|vp_bottom={vp_bottom:.1}",
                            px_f(bounds.size.height),
                            px_f(max_off.height),
                        );
                    }
                }
            }
        }
    }
}

fn measure_fixed_height_scroll_containers(
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let make_approval = |ix: usize| {
        InboxItemView {
        id: format!("apr-thread-{ix}"),
        kind: "approval".to_string(),
        status: "open".to_string(),
        priority: "high".to_string(),
        title: format!("외부 파일 수정 및 명령 실행 승인 #{ix}"),
        body: "Supervised mode: every edit and command needs approval before writing outside the workspace".to_string(),
        project_id: Some("p-1".to_string()),
        session_id: Some("s-1".to_string()),
        request_id: Some(format!("req-t{ix}")),
        is_factory_paused: false,
    }
    };

    for (pane_w, pane_h, label) in [
        (760.0_f32, 640.0_f32, "760x640-full"),
        (760.0_f32, 586.0_f32, "760x640-pane586"),
        (400.0_f32, 326.0_f32, "400x380-pane326"),
    ] {
        let expected_cap =
            pane_h * desk_ui_kit::theme::spacing::THREAD_ACTIONS_FRACTION;
        for count in [1usize, 4] {
            let thread_pane = cx.new(|cx| {
                let mut p = ThreadPane::new(cx, Arc::new(|_| {}), Arc::new(|| {}), Arc::new(|| {}));
                p.pending_approvals = (0..count).map(make_approval).collect();
                p
            });
            prepaint_sized(
                thread_pane.clone().into_any_element(),
                pane_w,
                pane_h,
                window,
                cx,
            );
            let (max_off, bounds) = thread_pane.read_with(cx, |p, _| {
                (
                    p.approvals_scroll_handle.max_offset(),
                    p.approvals_scroll_handle.bounds(),
                )
            });
            if px_f(bounds.size.height) > expected_cap + 1.0 {
                failures.push(format!(
                    "thread_pending_approvals({label}, n={count}): viewport height {:.1} exceeded pane*0.45 cap {expected_cap:.1}",
                    px_f(bounds.size.height)
                ));
            }
            if count == 1 && pane_h >= 586.0 && px_f(max_off.height) > 1.0 {
                failures.push(format!(
                    "thread_pending_approvals({label}, n=1): expected content height without overflow, got max_offset.height={:.1}",
                    px_f(max_off.height)
                ));
            }
            if count == 4 && px_f(max_off.height) <= 1.0 {
                failures.push(format!(
                    "thread_pending_approvals({label}, n=4): expected scrollable overflow max_offset.height > 1.0, got {:.1}",
                    px_f(max_off.height)
                ));
            }
            if count == 4 {
                thread_pane.update(cx, |p, _| {
                    p.approvals_scroll_handle
                        .set_offset(point(px(0.0), -max_off.height));
                });
                prepaint_sized(
                    thread_pane.clone().into_any_element(),
                    pane_w,
                    pane_h,
                    window,
                    cx,
                );
                let scrolled_off =
                    thread_pane.read_with(cx, |p, _| p.approvals_scroll_handle.offset());
                if px_f(scrolled_off.y).abs() + 1.0 < px_f(max_off.height) {
                    failures.push(format!(
                        "thread_pending_approvals({label}, n=4): scroll offset clamped unexpectedly y={:.1} vs max={:.1}",
                        px_f(scrolled_off.y),
                        px_f(max_off.height)
                    ));
                }
            }
            println!(
                "MEASURED|scroll_reachability|thread_pending_approvals|{label}|n={count}|Dark|{pane_w:.0}x{pane_h:.0}|cap={expected_cap:.1}|vp_h={:.1}|max_scroll_y={:.1}",
                px_f(bounds.size.height),
                px_f(max_off.height),
            );
        }
    }

    let long_body = (0..18)
        .map(|i| format!("단계 #{i}: 원격 작업 디렉터리 외부 경로 접근과 테스트 실행에 대한 상세 사유 설명입니다."))
        .collect::<Vec<_>>()
        .join("\n");
    let inbox_pane = cx.new(|cx| {
        let mut p = InboxPane::new(
            cx,
            Arc::new(|_, _| {}),
            Arc::new(|_| {}),
            Arc::new(|_| {}),
            Arc::new(|_, _| {}),
        );
        p.set_items(vec![InboxItemView {
            id: "apr-long-detail".to_string(),
            kind: "approval".to_string(),
            status: "open".to_string(),
            priority: "high".to_string(),
            title: "긴 상세 사유가 포함된 승인 요청".to_string(),
            body: long_body,
            project_id: Some("p-1".to_string()),
            session_id: Some("s-1".to_string()),
            request_id: Some("req-long".to_string()),
            is_factory_paused: false,
        }]);
        p.selected_item_id = Some("apr-long-detail".to_string());
        p
    });
    prepaint_sized(
        inbox_pane.clone().into_any_element(),
        900.0,
        420.0,
        window,
        cx,
    );
    let (inbox_max_off, inbox_vp_bounds) = inbox_pane.read_with(cx, |p, _| {
        (
            p.detail_scroll_handle.max_offset(),
            p.detail_scroll_handle.bounds(),
        )
    });
    if px_f(inbox_max_off.height) <= 1.0 {
        failures.push(format!(
            "inbox_detail_scroll(420h): expected overflow scroll max_offset.height > 1.0, got {:.1}",
            px_f(inbox_max_off.height)
        ));
    }
    println!(
        "MEASURED|scroll_reachability|inbox_detail_scroll|long|Dark|900x420|vp_h={:.1}|max_scroll_y={:.1}",
        px_f(inbox_vp_bounds.size.height),
        px_f(inbox_max_off.height),
    );
}

fn bounds_contains(container: Bounds<Pixels>, inner: Bounds<Pixels>) -> bool {
    px_f(inner.left()) >= px_f(container.left()) - EPS
        && px_f(inner.right()) <= px_f(container.right()) + EPS
        && px_f(inner.top()) >= px_f(container.top()) - EPS
        && px_f(inner.bottom()) <= px_f(container.bottom()) + EPS
}

fn check_provider_accounts_sections(
    label: &str,
    children: &[Bounds<Pixels>],
    collapsed: bool,
    failures: &mut Vec<String>,
) {
    let expected_tabs = 1usize;
    let expected_cards = if collapsed { 1usize } else { 2usize };
    let expected_total = expected_tabs + expected_cards;
    if children.len() != expected_total {
        failures.push(format!(
            "{label}: expected {expected_total} sections ({expected_tabs} tab bar + {expected_cards} cards), measured {}",
            children.len()
        ));
    }
    for (ix, pair) in children.windows(2).enumerate() {
        if px_f(pair[1].top()) < px_f(pair[0].bottom()) - EPS {
            failures.push(format!(
                "{label}: stacked sections #{ix} and #{} overlap bottom={:.1} > next_top={:.1}",
                ix + 1,
                px_f(pair[0].bottom()),
                px_f(pair[1].top())
            ));
        }
    }
}

fn check_accounts_card(
    label: &str,
    cards: &[Bounds<Pixels>],
    map: &BTreeMap<&'static str, Bounds<Pixels>>,
    failures: &mut Vec<String>,
) {
    let (Some(first), Some(last)) = (
        map.get("accounts-card-first").copied(),
        map.get("accounts-card-last").copied(),
    ) else {
        failures.push(format!("{label}: missing accounts card or its content"));
        return;
    };
    if px_f(last.top()) < px_f(first.bottom()) - EPS {
        failures.push(format!(
            "{label}: accounts card children overlap first_bottom={:.1} > last_top={:.1}",
            px_f(first.bottom()),
            px_f(last.top())
        ));
    }
    let matching: Vec<(usize, Bounds<Pixels>)> = cards
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, container)| {
            bounds_contains(*container, first) && bounds_contains(*container, last)
        })
        .collect();
    let &[(card_ix, card)] = matching.as_slice() else {
        failures.push(format!(
            "{label}: expected unique accounts card container for probes, matched {}",
            matching.len()
        ));
        return;
    };
    if card_ix == 0 {
        failures.push(format!(
            "{label}: accounts card resolved to tab bar at index 0"
        ));
    } else if let Some(tab_bar) = cards.first()
        && px_f(card.top()) < px_f(tab_bar.bottom()) - EPS
    {
        failures.push(format!(
            "{label}: accounts card top {:.1} overlaps tab bar bottom {:.1}",
            px_f(card.top()),
            px_f(tab_bar.bottom())
        ));
    }
    if card_ix + 1 >= cards.len() {
        failures.push(format!(
            "{label}: expected providers card after accounts card at index {card_ix} (total {})",
            cards.len()
        ));
    } else if px_f(cards[card_ix + 1].top()) < px_f(card.bottom()) - EPS {
        failures.push(format!(
            "{label}: providers card top {:.1} overlaps accounts card bottom {:.1}",
            px_f(cards[card_ix + 1].top()),
            px_f(card.bottom())
        ));
    }
    let (top, bottom, delta) = check_symmetric_padding(
        &format!("{label}:accounts_card"),
        card,
        &[first, last],
        failures,
    );
    println!(
        "MEASURED|accounts_card_inner|{label}|{:.1}x{:.1}|{top:.2}|{bottom:.2}|{delta:.2}",
        px_f(card.size.width),
        px_f(card.size.height)
    );
}

fn measure_manual_refresh_account_card(
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let state = ProviderAccountsViewState {
        accounts: vec![
            ProviderAccountWithStatus {
                account: ProviderAccount {
                    id: "default:agy".to_string(),
                    provider_kind: "agy".to_string(),
                    label: "Antigravity (기본) 수동 새로고침 테스트".to_string(),
                    default_display_number: None,
                    display_alias: None,
                    auth_generation: None,
                    auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                    profile_isolation: ProfileIsolation::HostDefault,
                    profile_dir: None,
                    vault_secret_ref: None,
                    endpoint_url: None,
                    enabled: true,
                    priority: 0,
                    default_model: None,
                    default_effort: None,
                    created_at: String::new(),
                    updated_at: String::new(),
                    archived_at: None,
                },
                status: ProviderAccountStatus {
                    account_id: "default:agy".to_string(),
                    auth_state: AccountAuthState::Ready,
                    verification_state: None,
                    isolation_status: None,
                    identity_source: None,
                    identity_subject: None,
                    identity_org: None,
                    auth_generation: None,
                    failure_class: None,
                    usage: None,
                    account_email: Some("desk-user@example.com".to_string()),
                    login_expires_at: None,
                    quota_snapshot: AccountQuotaSnapshot::default(),
                    cooldown_until: None,
                    last_checked_at: None,
                    host_compatibility: HostCompatibility::LocalOnly,
                    error_message: None,
                },
            },
            ProviderAccountWithStatus {
                account: ProviderAccount {
                    id: "default:codex".to_string(),
                    provider_kind: "codex".to_string(),
                    label: "Codex (기본)".to_string(),
                    default_display_number: None,
                    display_alias: None,
                    auth_generation: None,
                    auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                    profile_isolation: ProfileIsolation::HostDefault,
                    profile_dir: None,
                    vault_secret_ref: None,
                    endpoint_url: None,
                    enabled: true,
                    priority: 1,
                    default_model: None,
                    default_effort: None,
                    created_at: String::new(),
                    updated_at: String::new(),
                    archived_at: None,
                },
                status: ProviderAccountStatus {
                    account_id: "default:codex".to_string(),
                    auth_state: AccountAuthState::Ready,
                    verification_state: None,
                    isolation_status: None,
                    identity_source: None,
                    identity_subject: None,
                    identity_org: None,
                    auth_generation: None,
                    failure_class: None,
                    usage: None,
                    account_email: None,
                    login_expires_at: None,
                    quota_snapshot: AccountQuotaSnapshot::default(),
                    cooldown_until: None,
                    last_checked_at: None,
                    host_compatibility: HostCompatibility::LocalAndCloud,
                    error_message: None,
                },
            },
        ],
        host_kind: HostDeploymentKind::LocalMac,
        is_b_off: false,
        windows: Vec::new(),
        busy: false,
        error_message: None,
        probing_account_id: None,
        login_command: None,
        ..Default::default()
    };

    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let palette = ThemePalette::for_mode(mode);
        for width in [380.0_f32, 760.0] {
            let probe = Arc::new(Mutex::new(BTreeMap::new()));
            let outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
            let children_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
            let children_cap = Rc::clone(&children_slot);
            let el = render_provider_accounts_settings_observed(
                &state,
                palette,
                |_| {},
                Some(Arc::clone(&probe)),
            )
            .on_children_prepainted(move |kids, _, _| {
                *children_cap.borrow_mut() = kids;
            })
            .into_any_element();
            let outer = prepaint_measured(el, outer_slot, width, 1200.0, window, cx);
            let children = children_slot.borrow().clone();
            let tag = format!("manual_refresh_acct/{mode:?}@{width:.0}");
            let map = probe.lock().expect("probe").clone();
            let info = map.get("acct-row-0-info").copied().unwrap_or_default();
            let acts = map.get("acct-row-0-actions").copied().unwrap_or_default();
            check_provider_accounts_sections(&tag, &children, false, failures);
            check_accounts_card(&tag, &children, &map, failures);
            let agy_label_w =
                coretext_single_line_width("Antigravity (기본) 수동 새로고침 테스트", 12.5, window);
            if width >= 760.0 && px_f(info.size.width) + 1.0 < agy_label_w {
                failures.push(format!(
                    "{tag}: agy account info width {:.1} < label CoreText width {:.1}",
                    px_f(info.size.width),
                    agy_label_w
                ));
            }
            check_vertical_crush(&format!("{tag}:info"), info, failures);
            check_vertical_crush(&format!("{tag}:actions"), acts, failures);
            if px_f(acts.right()) > px_f(outer.right()) + EPS {
                failures.push(format!(
                    "{tag}: actions right {:.1} > outer right {:.1}",
                    px_f(acts.right()),
                    px_f(outer.right())
                ));
            }
            if px_f(info.size.width) < 160.0 {
                failures.push(format!(
                    "{tag}: info column too narrow {:.1}px",
                    px_f(info.size.width)
                ));
            }
            let (top_p, bot_p, delta) = check_symmetric_padding(&tag, outer, &children, failures);
            let min_w = px_f(info.size.width).min(px_f(acts.size.width));
            let max_h = px_f(info.size.height).max(px_f(acts.size.height));
            println!(
                "MEASURED|manual_refresh_acct|agy_card|{mode:?}|{width:.0}|{:.1}x{:.1}|{top_p:.2}|{bot_p:.2}|{delta:.2}|{min_w:.1}|{max_h:.1}",
                px_f(outer.size.width),
                px_f(outer.size.height)
            );
        }
    }
}

fn audit_provider_accounts_registry(count: usize) -> desk_protocol::ProviderRegistry {
    let make = |id: &str, name: &str, manual: bool| desk_protocol::ProviderDescriptorDto {
        id: id.to_string(),
        display_name: name.to_string(),
        aliases: Vec::new(),
        enabled: true,
        setup_label: name.to_string(),
        setup_subtitle: String::new(),
        login_command: Some(format!("{id} login")),
        login_deferred_to_session: manual,
        manual_refresh_only: manual,
        model_refresh: if manual {
            desk_protocol::ModelRefreshDto::Manual
        } else {
            desk_protocol::ModelRefreshDto::Background
        },
        capabilities: desk_protocol::ProviderCapabilitiesDto::default(),
        cli_sync_supported: false,
        cli_sync_path: None,
        config_root: None,
        ..Default::default()
    };
    let mut items = Vec::new();
    if count >= 3 {
        items.push(make("claude", "Claude", false));
        items.push(make("codex", "Codex", false));
        items.push(make("agy", "Antigravity", true));
    }
    if count >= 4 {
        items.push(make("acme", "Acme CLI", false));
    }
    desk_protocol::ProviderRegistry::new(items)
}

fn measure_provider_accounts_registry_variants(
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let mk_acct = |id: &str, kind: &str, label: &str, priority: u32| ProviderAccountWithStatus {
        account: ProviderAccount {
            id: id.to_string(),
            provider_kind: kind.to_string(),
            label: label.to_string(),
            default_display_number: None,
            display_alias: None,
            auth_generation: None,
            auth_mode: ProviderAccountAuthMode::SubscriptionCli,
            profile_isolation: ProfileIsolation::HostDefault,
            profile_dir: None,
            vault_secret_ref: None,
            endpoint_url: None,
            enabled: true,
            priority,
            default_model: None,
            default_effort: None,
            created_at: String::new(),
            updated_at: String::new(),
            archived_at: None,
        },
        status: ProviderAccountStatus {
            account_id: id.to_string(),
            auth_state: AccountAuthState::Ready,
            verification_state: None,
            isolation_status: None,
            identity_source: None,
            identity_subject: None,
            identity_org: None,
            auth_generation: None,
            failure_class: None,
            usage: None,
            account_email: Some(format!("{kind}@example.com")),
            login_expires_at: None,
            quota_snapshot: AccountQuotaSnapshot::default(),
            cooldown_until: None,
            last_checked_at: None,
            host_compatibility: HostCompatibility::LocalOnly,
            error_message: None,
        },
    };
    for (reg_tag, count, collapsed) in [
        ("0p", 0usize, false),
        ("3p", 3, false),
        ("4p", 4, false),
        ("3p-closed", 3, true),
    ] {
        let registry = audit_provider_accounts_registry(count);
        let accounts = if count == 0 {
            Vec::new()
        } else {
            registry
                .descriptors()
                .iter()
                .enumerate()
                .map(|(ix, d)| {
                    mk_acct(
                        &format!("default:{}", d.id),
                        &d.id,
                        &format!("{} (기본)", d.display_name),
                        ix as u32,
                    )
                })
                .collect()
        };
        let state = ProviderAccountsViewState {
            registry,
            accounts,
            accounts_collapsed: collapsed,
            host_kind: HostDeploymentKind::LocalMac,
            ..Default::default()
        };
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            for width in [380.0_f32, 760.0] {
                let probe = Arc::new(Mutex::new(BTreeMap::new()));
                let outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
                let children_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> =
                    Rc::new(RefCell::new(Vec::new()));
                let children_cap = Rc::clone(&children_slot);
                let el = render_provider_accounts_settings_observed(
                    &state,
                    palette,
                    |_| {},
                    Some(Arc::clone(&probe)),
                )
                .on_children_prepainted(move |kids, _, _| {
                    *children_cap.borrow_mut() = kids;
                })
                .into_any_element();
                let outer = prepaint_measured(el, outer_slot, width, 1200.0, window, cx);
                let children = children_slot.borrow().clone();
                let tag = format!("accounts_reg[{reg_tag}]/{mode:?}@{width:.0}");
                let (top_p, bot_p, delta) =
                    check_symmetric_padding(&tag, outer, &children, failures);
                let map = probe.lock().expect("probe").clone();
                check_provider_accounts_sections(&tag, &children, collapsed, failures);
                if collapsed {
                    if map.contains_key("accounts-card-first")
                        || map.contains_key("accounts-card-last")
                    {
                        failures.push(format!("{tag}: collapsed account details are visible"));
                    }
                } else {
                    check_accounts_card(&tag, &children, &map, failures);
                }
                if count > 0 && !collapsed {
                    let info = map.get("acct-row-0-info").copied().unwrap_or_default();
                    let acts = map.get("acct-row-0-actions").copied().unwrap_or_default();
                    check_vertical_crush(&format!("{tag}:info"), info, failures);
                    check_vertical_crush(&format!("{tag}:actions"), acts, failures);
                    if px_f(acts.right()) > px_f(outer.right()) + EPS {
                        failures.push(format!(
                            "{tag}: actions right {:.1} > outer right {:.1}",
                            px_f(acts.right()),
                            px_f(outer.right())
                        ));
                    }
                }
                println!(
                    "MEASURED|accounts_reg|{reg_tag}|{mode:?}|{width:.0}|{:.1}x{:.1}|{top_p:.2}|{bot_p:.2}|{delta:.2}",
                    px_f(outer.size.width),
                    px_f(outer.size.height)
                );
            }
        }
    }
}

fn measure_group_room_markdown_and_proposal_cards(
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let md_fixture = "\
## 그룹 룸 검토 요약

> 핵심 근거를 [명세 문서](/workspace/docs/spec.md:54)에서 확인했습니다.

- 첫 번째 항목: `render_markdown_table_block` 가로 스크롤 점검
- 두 번째 항목: 링크 클릭 및 선택 영역 유지 확인

| 항목 | 상태 | 근거 | 비고 |
| --- | :---: | --- | --- |
| GFM 표 | 통과 | [rooms.rs](/workspace/rooms.rs:12) | 4열 가로 스크롤 |
| 제안 카드 | 통과 | `genui_view.rs` | 버튼 폭 유지 |
";
    let pending_proposal = desk_protocol::RoomOwnerCard {
        card_id: "card-proposal-layout".to_string(),
        kind: "action_proposal".to_string(),
        room_id: "room-layout".to_string(),
        chain_id: "chain-layout".to_string(),
        reason: "next_step".to_string(),
        bot_id: Some("bot-planner".to_string()),
        prompt: Some("시장 조사를 마쳤습니다. 아래 다음 단계를 선택해 주세요.".to_string()),
        status: Some("pending".to_string()),
        options_json: Some(serde_json::json!([
            {
                "optionId": "opt-doc",
                "actionKind": "save_research_artifact",
                "label": "시장조사 문서 저장",
                "description": "요약 결과를 문서로 저장합니다."
            },
            {
                "optionId": "opt-wire",
                "actionKind": "generate_wireframe_preview",
                "label": "와이어프레임 프리뷰 생성",
                "description": "화면 시안을 생성합니다."
            },
            {
                "optionId": "opt-branch",
                "actionKind": "start_coding_new_branch",
                "label": "기존 프로젝트 새 브랜치로 코딩 시작"
            },
            {
                "optionId": "opt-proj",
                "actionKind": "create_new_project",
                "label": "새 프로젝트 만들기"
            },
            {
                "optionId": "opt-bot",
                "actionKind": "continue_with_bot",
                "label": "담당 봇 1:1로 이어가기"
            }
        ])),
        seq_order: 1,
        ..Default::default()
    };

    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let palette = ThemePalette::for_mode(mode);
        for width in [380.0_f32, 680.0_f32] {
            let selection = ChatTextSelection::shared();
            let focus_handle = cx.focus_handle();
            let id_probe_ctx = crate::thread_pane::MarkdownBlockTextCtx {
                card_ix: 3,
                section: 2,
                next_block_seq: crate::thread_pane::MarkdownBlockTextCtx::new_counter(),
                selection: Rc::clone(&selection),
                focus_handle: focus_handle.clone(),
                on_click_link: None,
            };
            let mut allocated_ids = std::collections::HashSet::new();
            for seq in 0..32usize {
                let id = id_probe_ctx.next_block_id();
                if !allocated_ids.insert(id) {
                    failures.push(format!(
                        "duplicate MarkdownBlockTextCtx::next_block_id at {seq}"
                    ));
                }
            }
            let outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
            let block_kids_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> =
                Rc::new(RefCell::new(Vec::new()));
            let block_kids_cap = Rc::clone(&block_kids_slot);
            let md_el = render_streaming_markdown_preview(
                md_fixture,
                palette,
                Rc::clone(&selection),
                focus_handle.clone(),
            )
            .on_children_prepainted(move |kids, _, _| {
                *block_kids_cap.borrow_mut() = kids;
            })
            .into_any_element();
            let md_outer = prepaint_measured(md_el, outer_slot, width, 1200.0, window, cx);
            let block_kids = block_kids_slot.borrow().clone();
            let md_tag = format!("room_md_table/{mode:?}@{width:.0}");
            if block_kids.len() < 4 {
                failures.push(format!(
                    "{md_tag}: expected >= 4 blocks, got {}",
                    block_kids.len()
                ));
            }
            for (ix, child) in block_kids.iter().enumerate() {
                check_vertical_crush(&format!("{md_tag}:block-{ix}"), *child, failures);
                if px_f(child.right()) > px_f(md_outer.right()) + EPS {
                    failures.push(format!(
                        "{md_tag}: block-{ix} right {:.1} > outer right {:.1}",
                        px_f(child.right()),
                        px_f(md_outer.right())
                    ));
                }
            }

            let tbl_headers = vec![
                "항목".to_string(),
                "상태".to_string(),
                "근거".to_string(),
                "비고".to_string(),
            ];
            let tbl_rows = vec![vec![
                "GFM 표".to_string(),
                "통과".to_string(),
                "[rooms.rs](/workspace/rooms.rs:12)".to_string(),
                "4열 가로 스크롤".to_string(),
            ]];
            let tbl_outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
            let tbl_row_kids_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> =
                Rc::new(RefCell::new(Vec::new()));
            let tbl_row_kids_cap = Rc::clone(&tbl_row_kids_slot);
            let md_style = crate::thread_pane::MarkdownBlockStyle {
                palette,
                base_color: rgb(palette.fg),
                code_bg: palette.inline_code_bg(),
                text_size_px: 13.0,
                line_height_px: 20.0,
            };
            let tbl_el = gpui::StatefulInteractiveElement::overflow_x_scroll(
                gpui::InteractiveElement::id(div(), "ux-room-gfm-table-check").w_full(),
            )
            .child(
                crate::thread_pane::render_markdown_table_inner(
                    &tbl_headers,
                    &tbl_rows,
                    md_style,
                    None,
                )
                .on_children_prepainted(move |kids, _, _| {
                    *tbl_row_kids_cap.borrow_mut() = kids;
                }),
            )
            .into_any_element();
            let tbl_outer = prepaint_measured(tbl_el, tbl_outer_slot, width, 400.0, window, cx);
            let tbl_row_kids = tbl_row_kids_slot.borrow().clone();
            let tbl_box = tbl_row_kids.first().copied().unwrap_or_default();
            if tbl_row_kids.len() < 2 {
                failures.push(format!(
                    "{md_tag}: expected >= 2 GFM table rows, got {}",
                    tbl_row_kids.len()
                ));
            }
            for (r_ix, row_b) in tbl_row_kids.iter().enumerate() {
                check_vertical_crush(&format!("{md_tag}:tbl-row-{r_ix}"), *row_b, failures);
                if px_f(row_b.size.width) < 430.0 {
                    failures.push(format!(
                        "{md_tag}: GFM 4-col table row-{r_ix} crushed to width {:.1} (< 430px min)",
                        px_f(row_b.size.width)
                    ));
                }
            }
            if px_f(tbl_outer.size.width) > width + EPS {
                failures.push(format!(
                    "{md_tag}: GFM scroll wrapper {:.1} > viewport {:.1}",
                    px_f(tbl_outer.size.width),
                    width
                ));
            }

            let prop_outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
            let prop_frame_kids_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> =
                Rc::new(RefCell::new(Vec::new()));
            let prop_frame_kids_cap = Rc::clone(&prop_frame_kids_slot);
            let prop_opt_rows_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> =
                Rc::new(RefCell::new(Vec::new()));
            let prop_ctx = crate::genui_view::RoomActionProposalRenderCtx {
                card_ix: 0,
                bot_name: "기획 봇",
                now_ms: 1_700_000_000_000,
                in_flight: false,
                enabled: true,
                palette,
                on_select: None,
            };
            let prop_el = crate::genui_view::render_room_action_proposal_card_observed(
                &pending_proposal,
                &prop_ctx,
                Some(Rc::clone(&prop_opt_rows_slot)),
            )
            .on_children_prepainted(move |kids, _, _| {
                *prop_frame_kids_cap.borrow_mut() = kids;
            })
            .into_any_element();
            let prop_outer = prepaint_measured(prop_el, prop_outer_slot, width, 1200.0, window, cx);
            let prop_frame_kids = prop_frame_kids_slot.borrow().clone();
            let prop_opt_rows = prop_opt_rows_slot.borrow().clone();
            let prop_tag = format!("room_action_proposal/{mode:?}@{width:.0}");
            if prop_frame_kids.len() != 2 {
                failures.push(format!(
                    "{prop_tag}: expected 2 GenUiFrame children (rail + content), got {}",
                    prop_frame_kids.len()
                ));
            } else {
                let content_col = prop_frame_kids[1];
                check_vertical_crush(&format!("{prop_tag}:content"), content_col, failures);
                if px_f(content_col.size.width) < width - 16.0 {
                    failures.push(format!(
                        "{prop_tag}: content width {:.1} < {:.1}",
                        px_f(content_col.size.width),
                        width - 16.0
                    ));
                }
            }
            if prop_opt_rows.len() != 6 {
                failures.push(format!(
                    "{prop_tag}: expected 6 option rows (5 actions + dismiss), got {}",
                    prop_opt_rows.len()
                ));
            }
            for (ix, row_b) in prop_opt_rows.iter().enumerate() {
                check_vertical_crush(&format!("{prop_tag}:opt-{ix}"), *row_b, failures);
                if px_f(row_b.size.width) < 240.0 {
                    failures.push(format!(
                        "{prop_tag}: opt-{ix} width {:.1} < 240px",
                        px_f(row_b.size.width)
                    ));
                }
                if px_f(row_b.right()) > px_f(prop_outer.right()) + EPS {
                    failures.push(format!(
                        "{prop_tag}: opt-{ix} right {:.1} > card right {:.1}",
                        px_f(row_b.right()),
                        px_f(prop_outer.right())
                    ));
                }
            }

            let pill_outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
            let pill_kids_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> =
                Rc::new(RefCell::new(Vec::new()));
            let pill_kids_cap = Rc::clone(&pill_kids_slot);
            let handoff_label = crate::bots_pane::format_room_handoff_chip_label(
                "기획 봇",
                "코딩 봇",
                Some("표와 링크 렌더링 점검 요청"),
                Some(2),
                6,
            );
            let (budget_label, budget_tone) =
                crate::bots_pane::format_room_token_budget_pill(Some(34_000), Some(40_000))
                    .expect("budget pill");
            let pills_el = div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .on_children_prepainted(move |kids, _, _| {
                    *pill_kids_cap.borrow_mut() = kids;
                })
                .child(crate::theme::status_pill(
                    palette,
                    "⇄",
                    handoff_label,
                    crate::theme::StatusTone::Running,
                ))
                .child(crate::theme::status_pill(
                    palette,
                    "◈",
                    budget_label,
                    budget_tone,
                ))
                .into_any_element();
            let pills_outer =
                prepaint_measured(pills_el, pill_outer_slot, width, 240.0, window, cx);
            let pill_kids = pill_kids_slot.borrow().clone();
            let pill_tag = format!("room_pills/{mode:?}@{width:.0}");
            assert_eq!(pill_kids.len(), 2, "{pill_tag}: expected 2 pills");
            for (name, b) in [
                ("handoff-chip", pill_kids[0]),
                ("token-budget-pill", pill_kids[1]),
            ] {
                check_vertical_crush(&format!("{pill_tag}:{name}"), b, failures);
                if px_f(b.size.width) < 40.0 {
                    failures.push(format!(
                        "{pill_tag}:{name} width {:.1} < 40px",
                        px_f(b.size.width)
                    ));
                }
                if px_f(b.size.height) > 44.0 {
                    failures.push(format!(
                        "{pill_tag}:{name} wrapped too tall {:.1}px",
                        px_f(b.size.height)
                    ));
                }
                if px_f(b.right()) > px_f(pills_outer.right()) + EPS {
                    failures.push(format!(
                        "{pill_tag}:{name} right {:.1} > row right {:.1}",
                        px_f(b.right()),
                        px_f(pills_outer.right())
                    ));
                }
            }
            println!(
                "MEASURED|room_ux|{mode:?}|{width:.0}|md={:.1}x{:.1}|tbl_box={:.1}x{:.1}|proposal={:.1}x{:.1}|handoff={:.1}x{:.1}|budget={:.1}x{:.1}",
                px_f(md_outer.size.width),
                px_f(md_outer.size.height),
                px_f(tbl_box.size.width),
                px_f(tbl_box.size.height),
                px_f(prop_outer.size.width),
                px_f(prop_outer.size.height),
                px_f(pill_kids[0].size.width),
                px_f(pill_kids[0].size.height),
                px_f(pill_kids[1].size.width),
                px_f(pill_kids[1].size.height),
            );
        }
    }
}

fn measure_wave2_virtualized_transcript_prepend_anchor_and_compact_card(
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let palette = ThemePalette::for_mode(mode);
        for width in [380.0_f32, 680.0_f32] {
            let load_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
            let load_el = crate::bots_pane::render_load_older_messages_row(
                SharedString::from(format!("w2-load-older-{mode:?}-{width:.0}")),
                false,
                palette,
                |_| {},
            )
            .into_any_element();
            let load_b = prepaint_measured(load_el, load_slot, width, 120.0, window, cx);
            let tag = format!("wave2_cards/{mode:?}@{width:.0}");
            check_vertical_crush(&format!("{tag}:load_older"), load_b, failures);
            if px_f(load_b.size.height) < 20.0 || px_f(load_b.size.height) > 64.0 {
                failures.push(format!(
                    "{tag}: load_older height {:.1} out of [20, 64]",
                    px_f(load_b.size.height)
                ));
            }

            let blob_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
            let long_preview = "도구 실행 로그 줄 출력 예시입니다.\n".repeat(30);
            let blob_el = crate::bots_pane::render_tool_output_blob_card(
                SharedString::from(format!("w2-tool-blob-{mode:?}-{width:.0}")),
                &long_preview,
                None,
                palette,
                |_| {},
            )
            .into_any_element();
            let blob_b = prepaint_measured(blob_el, blob_slot, width, 360.0, window, cx);
            check_vertical_crush(&format!("{tag}:tool_blob"), blob_b, failures);
            if px_f(blob_b.size.width) > width + EPS {
                failures.push(format!(
                    "{tag}: tool_blob width {:.1} > {width:.1}",
                    px_f(blob_b.size.width)
                ));
            }

            let compact_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
            let compact_kids_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> =
                Rc::new(RefCell::new(Vec::new()));
            let compact_kids_cap = Rc::clone(&compact_kids_slot);
            let compact_el = crate::thread_pane::render_idle_compact_suggestion_card(
                185_000,
                *palette,
                |_, _, _| {},
                |_, _, _| {},
            )
            .on_children_prepainted(move |kids, _, _| {
                *compact_kids_cap.borrow_mut() = kids;
            })
            .into_any_element();
            let compact_b = prepaint_measured(compact_el, compact_slot, width, 240.0, window, cx);
            check_vertical_crush(&format!("{tag}:compact_card"), compact_b, failures);
            let compact_kids = compact_kids_slot.borrow().clone();
            for (ix, child_b) in compact_kids.iter().enumerate() {
                check_vertical_crush(&format!("{tag}:compact_child_{ix}"), *child_b, failures);
                if px_f(child_b.right()) > px_f(compact_b.right()) + EPS {
                    failures.push(format!(
                        "{tag}: compact_child_{ix} right {:.1} > card right {:.1}",
                        px_f(child_b.right()),
                        px_f(compact_b.right())
                    ));
                }
            }
            println!(
                "MEASURED|wave2_cards|{mode:?}|{width:.0}|load_older={:.1}x{:.1}|tool_blob={:.1}x{:.1}|compact={:.1}x{:.1}",
                px_f(load_b.size.width),
                px_f(load_b.size.height),
                px_f(blob_b.size.width),
                px_f(blob_b.size.height),
                px_f(compact_b.size.width),
                px_f(compact_b.size.height),
            );
        }
    }

    let bots_pane = cx.new(|cx| {
        let mut p = BotsPane::new(
            cx,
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
            },
        );
        let bot = BotListItemView {
            bot_id: "bot-10k".to_string(),
            slug: "coding".to_string(),
            execution_mode: None,
            name: "대용량 코딩 봇".to_string(),
            role: "개발".to_string(),
            origin_template_id: None,
            conversation_id: Some("conv-bot-10k".to_string()),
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
        };
        p.set_bots(vec![bot], Some("bot-10k".to_string()), cx);
        p.select_bot_external("bot-10k".to_string(), cx);
        let current_gen = p.current_request_generation("bot-10k");
        assert!(current_gen >= 1);
        p.on_load_bot_messages_page = Some(Arc::new(|_| {}));
        p.on_load_room_messages_page = Some(Arc::new(|_, _, _| {}));
        let bot_messages: Vec<crate::bots_pane::BotChatMessageView> = (41..=10_040)
            .map(|i| crate::bots_pane::BotChatMessageView {
                message_id: format!("bm-{i}"),
                conversation_id: Some("conv-bot-10k".to_string()),
                role: if i % 2 == 0 { "assistant" } else { "user" }.to_string(),
                content: format!("대용량 가상화 1:1 메시지 #{i} 검증 본문"),
                page_seq: Some(i.to_string()),
                content_revision: Some(1),
                phase: desk_protocol::BotMessagePhase::Done,
                is_final: Some(true),
                ..Default::default()
            })
            .collect();
        p.apply_bot_messages_page(
            "bot-10k",
            crate::bots_pane::BotMessagesPageUpdate {
                requested_at: std::time::Instant::now(),
                request_generation: Some(current_gen),
                requested_conversation_id: Some("conv-bot-10k".to_string()),
                response_conversation_id: Some("conv-bot-10k".to_string()),
                before_seq: None,
                messages: bot_messages,
                has_more: true,
                next_before_seq: Some("41".to_string()),
            },
            cx,
        );
        p
    });

    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        bots_pane.update(cx, |p, cx| {
            p.set_theme(mode, cx);
        });
        for width in [380.0_f32, 680.0_f32] {
            let slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
            let b = prepaint_measured(
                div()
                    .w(px(width))
                    .h(px(640.0))
                    .child(bots_pane.clone())
                    .into_any_element(),
                slot,
                width,
                640.0,
                window,
                cx,
            );
            check_vertical_crush(&format!("wave2_10k_bot/{mode:?}@{width:.0}"), b, failures);
        }
    }
    let bot_item_count = bots_pane.read(cx).bot_list_state.item_count();
    if bot_item_count < 10_000 {
        failures.push(format!(
            "wave2_10k_bot: expected >= 10000 virtualized rows, got {bot_item_count}"
        ));
    }

    let bot_mid_target = gpui::ListOffset {
        item_ix: 10,
        offset_in_item: px(11.0),
    };
    bots_pane.read(cx).bot_list_state.scroll_to(bot_mid_target);
    let _ = prepaint_measured(
        div()
            .w(px(680.0))
            .h(px(640.0))
            .child(bots_pane.clone())
            .into_any_element(),
        Rc::new(RefCell::new(None)),
        680.0,
        640.0,
        window,
        cx,
    );
    let bot_vp_top_before = bots_pane.read(cx).bot_list_state.viewport_bounds().origin.y;
    let bot_row_y_before = bots_pane
        .read(cx)
        .bot_list_state
        .bounds_for_item(10)
        .map(|b| f32::from(b.origin.y - bot_vp_top_before));

    let bot_older_40: Vec<crate::bots_pane::BotChatMessageView> = (1..=40)
        .map(|i| crate::bots_pane::BotChatMessageView {
            message_id: format!("bm-{i}"),
            conversation_id: Some("conv-bot-10k".to_string()),
            role: if i % 2 == 0 { "assistant" } else { "user" }.to_string(),
            content: format!("이전 페이지 1:1 메시지 #{i} 검증 본문"),
            page_seq: Some(i.to_string()),
            content_revision: Some(1),
            phase: desk_protocol::BotMessagePhase::Done,
            is_final: Some(true),
            ..Default::default()
        })
        .collect();
    bots_pane.update(cx, |p, cx| {
        let current_gen = p.current_request_generation("bot-10k");
        p.request_load_older_bot_messages("bot-10k", cx);
        p.apply_bot_messages_page(
            "bot-10k",
            crate::bots_pane::BotMessagesPageUpdate {
                requested_at: std::time::Instant::now(),
                request_generation: Some(current_gen),
                requested_conversation_id: Some("conv-bot-10k".to_string()),
                response_conversation_id: Some("conv-bot-10k".to_string()),
                before_seq: Some("41".to_string()),
                messages: bot_older_40,
                has_more: false,
                next_before_seq: Some("1".to_string()),
            },
            cx,
        );
    });
    let _ = prepaint_measured(
        div()
            .w(px(680.0))
            .h(px(640.0))
            .child(bots_pane.clone())
            .into_any_element(),
        Rc::new(RefCell::new(None)),
        680.0,
        640.0,
        window,
        cx,
    );
    let bot_vp_top_after = bots_pane.read(cx).bot_list_state.viewport_bounds().origin.y;
    let bot_row_y_after = bots_pane
        .read(cx)
        .bot_list_state
        .bounds_for_item(49)
        .map(|b| f32::from(b.origin.y - bot_vp_top_after));
    let bot_has_more_delta_px = match (bot_row_y_before, bot_row_y_after) {
        (Some(before_y), Some(after_y)) => (after_y - before_y).abs(),
        other => {
            failures.push(format!(
                "wave2_bot_has_more_flip: missing measured row bounds {other:?}"
            ));
            999.0
        }
    };
    if bot_has_more_delta_px > 1.5 {
        failures.push(format!(
            "wave2_bot_has_more_flip: measured |delta| = {bot_has_more_delta_px:.2}px > 1.5px"
        ));
    }

    bots_pane.update(cx, |p, cx| {
        let current_gen = p.current_request_generation("bot-10k");
        for step in 1..=10u64 {
            p.apply_chat_delta(
                "bot-10k",
                Some("conv-bot-10k"),
                "m-live-stream",
                step,
                &format!("조각{step} "),
                cx,
            );
        }
        p.apply_bot_messages_page(
            "bot-10k",
            crate::bots_pane::BotMessagesPageUpdate {
                requested_at: std::time::Instant::now(),
                request_generation: Some(current_gen),
                requested_conversation_id: Some("conv-bot-10k".to_string()),
                response_conversation_id: Some("conv-bot-10k".to_string()),
                before_seq: None,
                messages: vec![crate::bots_pane::BotChatMessageView {
                    message_id: "m-live-stream".to_string(),
                    conversation_id: Some("conv-bot-10k".to_string()),
                    role: "assistant".to_string(),
                    content: "서버 확정 응답 본문".to_string(),
                    page_seq: Some("10041".to_string()),
                    content_revision: Some(1),
                    phase: desk_protocol::BotMessagePhase::Done,
                    is_final: Some(true),
                    tool_output_blob_id: Some("blob-live-1".to_string()),
                    truncated: true,
                    ..Default::default()
                }],
                has_more: true,
                next_before_seq: Some("10001".to_string()),
            },
            cx,
        );
    });
    let preserved_bot_paging = bots_pane
        .read(cx)
        .bot_paging_by_bot
        .get("bot-10k")
        .cloned()
        .unwrap_or_default();
    if preserved_bot_paging.next_before_seq.as_deref() != Some("1") || preserved_bot_paging.has_more
    {
        failures.push(format!(
            "wave2_m1_refresh_preserve: expected next_before_seq=Some(\"1\") & has_more=false, got {preserved_bot_paging:?}"
        ));
    }

    bots_pane.update(cx, |p, cx| {
        let gen_before_reset = p.current_request_generation("bot-10k");
        p.reset_chat_streams();
        let gen_after_reset = p.current_request_generation("bot-10k");
        if gen_after_reset <= gen_before_reset {
            failures.push(format!(
                "pr_a3_reset_gen: expected request generation to bump after reset_chat_streams, before={gen_before_reset}, after={gen_after_reset}"
            ));
        }
        p.apply_bot_messages_page(
            "bot-10k",
            crate::bots_pane::BotMessagesPageUpdate {
                requested_at: std::time::Instant::now(),
                request_generation: Some(gen_before_reset),
                requested_conversation_id: Some("conv-bot-10k".to_string()),
                response_conversation_id: Some("conv-bot-10k".to_string()),
                before_seq: None,
                messages: vec![crate::bots_pane::BotChatMessageView {
                    message_id: "m-stale-after-reset".to_string(),
                    conversation_id: Some("conv-bot-10k".to_string()),
                    role: "assistant".to_string(),
                    content: "리셋 전 오래된 응답".to_string(),
                    page_seq: Some("10099".to_string()),
                    content_revision: Some(9),
                    phase: desk_protocol::BotMessagePhase::Done,
                    is_final: Some(true),
                    ..Default::default()
                }],
                has_more: true,
                next_before_seq: Some("10099".to_string()),
            },
            cx,
        );
        let paging_after_stale = p
            .bot_paging_by_bot
            .get("bot-10k")
            .cloned()
            .unwrap_or_default();
        if paging_after_stale.next_before_seq.as_deref() != Some("1")
            || p.messages_by_bot
                .get("bot-10k")
                .is_some_and(|msgs| msgs.iter().any(|m| m.message_id == "m-stale-after-reset"))
        {
            failures.push(format!(
                "pr_a3_stale_gen_rejected: stale pre-reset response leaked into messages or paging state: {paging_after_stale:?}"
            ));
        }
        p.apply_bot_messages_page(
            "bot-10k",
            crate::bots_pane::BotMessagesPageUpdate {
                requested_at: std::time::Instant::now(),
                request_generation: Some(gen_after_reset),
                requested_conversation_id: Some("conv-bot-10k".to_string()),
                response_conversation_id: Some("conv-bot-10k".to_string()),
                before_seq: None,
                messages: vec![crate::bots_pane::BotChatMessageView {
                    message_id: "m-fresh-after-reset".to_string(),
                    conversation_id: Some("conv-bot-10k".to_string()),
                    role: "assistant".to_string(),
                    content: "리셋 후 최신 응답".to_string(),
                    page_seq: Some("10100".to_string()),
                    content_revision: Some(1),
                    phase: desk_protocol::BotMessagePhase::Done,
                    is_final: Some(true),
                    ..Default::default()
                }],
                has_more: true,
                next_before_seq: Some("10100".to_string()),
            },
            cx,
        );
        if !p
            .messages_by_bot
            .get("bot-10k")
            .is_some_and(|msgs| msgs.iter().any(|m| m.message_id == "m-fresh-after-reset"))
        {
            failures.push(
                "pr_a3_fresh_gen_accepted: current-generation post-reset response was not applied"
                    .to_string(),
            );
        }

        let switched_bot = BotListItemView {
            bot_id: "bot-10k".to_string(),
            slug: "coding".to_string(),
            execution_mode: None,
            name: "대용량 코딩 봇".to_string(),
            role: "개발".to_string(),
            origin_template_id: None,
            conversation_id: Some("conv-bot-10k-v2".to_string()),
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
        };
        p.set_bots(vec![switched_bot], Some("bot-10k".to_string()), cx);
        let gen_after_conv_switch = p.current_request_generation("bot-10k");
        if gen_after_conv_switch <= gen_after_reset {
            failures.push(format!(
                "pr_a3_conv_switch_gen: expected request generation to bump on conversation switch, before={gen_after_reset}, after={gen_after_conv_switch}"
            ));
        }
        if p.active_conversation_id("bot-10k") != Some("conv-bot-10k-v2") {
            failures.push(format!(
                "pr_a3_conv_switch_update: expected active conversation conv-bot-10k-v2, got {:?}",
                p.active_conversation_id("bot-10k")
            ));
        }
        p.apply_bot_messages_page(
            "bot-10k",
            crate::bots_pane::BotMessagesPageUpdate {
                requested_at: std::time::Instant::now(),
                request_generation: Some(gen_after_reset),
                requested_conversation_id: Some("conv-bot-10k".to_string()),
                response_conversation_id: Some("conv-bot-10k".to_string()),
                before_seq: None,
                messages: vec![crate::bots_pane::BotChatMessageView {
                    message_id: "m-stale-old-conv".to_string(),
                    conversation_id: Some("conv-bot-10k".to_string()),
                    role: "assistant".to_string(),
                    content: "이전 대화 응답".to_string(),
                    page_seq: Some("20001".to_string()),
                    content_revision: Some(2),
                    phase: desk_protocol::BotMessagePhase::Done,
                    is_final: Some(true),
                    ..Default::default()
                }],
                has_more: true,
                next_before_seq: Some("20001".to_string()),
            },
            cx,
        );
        if p.active_conversation_id("bot-10k") != Some("conv-bot-10k-v2")
            || p.bot_paging_by_bot
                .get("bot-10k")
                .is_some_and(|pg| pg.next_before_seq.as_deref() == Some("20001"))
            || p.messages_by_bot
                .get("bot-10k")
                .is_some_and(|msgs| msgs.iter().any(|m| m.message_id == "m-stale-old-conv"))
        {
            failures.push(
                "pr_a3_stale_conv_rejected: stale old-conversation page mutated switched bot state"
                    .to_string(),
            );
        }
    });

    let room_summary = desk_protocol::RoomSummary {
        room_id: "room-10k".to_string(),
        name: "대용량 그룹 대화".to_string(),
        mode: "pipeline".to_string(),
        state: "IDLE".to_string(),
        ..Default::default()
    };
    let room_messages: Vec<desk_protocol::RoomMessage> = (81..=10_080)
        .map(|seq| desk_protocol::RoomMessage {
            message_id: format!("rm-{seq}"),
            room_id: "room-10k".to_string(),
            sender_bot_id: Some("bot-10k".to_string()),
            sender_role: "assistant".to_string(),
            content: format!("그룹 대화 가상화 메시지 #{seq}"),
            turn_seq: Some(seq),
            seq_order: Some(seq),
            ..Default::default()
        })
        .collect();
    bots_pane.update(cx, |p, cx| {
        p.set_rooms(vec![room_summary.clone()], cx);
        p.select_room(Some("room-10k".to_string()), cx);
        p.set_room_detail(
            desk_protocol::RoomDetail {
                room: room_summary.clone(),
                messages: room_messages,
            },
            cx,
        );
        p.apply_room_messages_page(
            "room-10k",
            None,
            desk_protocol::RoomMessagesPage {
                messages: Vec::new(),
                has_more: true,
                next_before_seq: Some("81".to_string()),
                total_count: Some(10_080),
            },
            cx,
        );
    });

    for width in [380.0_f32, 680.0_f32] {
        let _ = prepaint_measured(
            div()
                .w(px(width))
                .h(px(640.0))
                .child(bots_pane.clone())
                .into_any_element(),
            Rc::new(RefCell::new(None)),
            width,
            640.0,
            window,
            cx,
        );
    }
    let room_item_count_before = bots_pane.read(cx).room_list_state.item_count();
    if room_item_count_before < 10_000 {
        failures.push(format!(
            "wave2_10k_room: expected >= 10000 virtualized rows, got {room_item_count_before}"
        ));
    }

    let target_anchor = gpui::ListOffset {
        item_ix: 12,
        offset_in_item: px(14.0),
    };
    bots_pane.read(cx).room_list_state.scroll_to(target_anchor);
    let _ = prepaint_measured(
        div()
            .w(px(680.0))
            .h(px(640.0))
            .child(bots_pane.clone())
            .into_any_element(),
        Rc::new(RefCell::new(None)),
        680.0,
        640.0,
        window,
        cx,
    );
    let room_vp_before = bots_pane
        .read(cx)
        .room_list_state
        .viewport_bounds()
        .origin
        .y;
    let room_row_y_before = bots_pane
        .read(cx)
        .room_list_state
        .bounds_for_item(12)
        .map(|b| f32::from(b.origin.y - room_vp_before));

    let older_page_1: Vec<desk_protocol::RoomMessage> = (41..=80)
        .map(|seq| desk_protocol::RoomMessage {
            message_id: format!("rm-{seq}"),
            room_id: "room-10k".to_string(),
            sender_bot_id: Some("bot-10k".to_string()),
            sender_role: "assistant".to_string(),
            content: format!("이전 페이지 그룹 메시지 #{seq}"),
            turn_seq: Some(seq),
            seq_order: Some(seq),
            ..Default::default()
        })
        .collect();
    bots_pane.update(cx, |p, cx| {
        p.request_load_older_room_messages("room-10k", cx);
        p.apply_room_messages_page(
            "room-10k",
            Some("999"),
            desk_protocol::RoomMessagesPage {
                messages: older_page_1.clone(),
                has_more: true,
                next_before_seq: Some("41".to_string()),
                total_count: Some(10_080),
            },
            cx,
        );
        p.apply_room_messages_page(
            "room-10k",
            Some("81"),
            desk_protocol::RoomMessagesPage {
                messages: older_page_1,
                has_more: true,
                next_before_seq: Some("41".to_string()),
                total_count: Some(10_080),
            },
            cx,
        );
    });
    let _ = prepaint_measured(
        div()
            .w(px(680.0))
            .h(px(640.0))
            .child(bots_pane.clone())
            .into_any_element(),
        Rc::new(RefCell::new(None)),
        680.0,
        640.0,
        window,
        cx,
    );
    let room_vp_after = bots_pane
        .read(cx)
        .room_list_state
        .viewport_bounds()
        .origin
        .y;
    let room_row_y_after = bots_pane
        .read(cx)
        .room_list_state
        .bounds_for_item(52)
        .map(|b| f32::from(b.origin.y - room_vp_after));
    let room_mid_delta_px = match (room_row_y_before, room_row_y_after) {
        (Some(before_y), Some(after_y)) => (after_y - before_y).abs(),
        other => {
            failures.push(format!(
                "wave2_room_mid_prepend: missing measured row bounds {other:?}"
            ));
            999.0
        }
    };
    if room_mid_delta_px > 1.5 {
        failures.push(format!(
            "wave2_room_mid_prepend: measured |delta| = {room_mid_delta_px:.2}px > 1.5px"
        ));
    }

    bots_pane
        .read(cx)
        .room_list_state
        .scroll_to(gpui::ListOffset {
            item_ix: 0,
            offset_in_item: px(0.0),
        });
    let _ = prepaint_measured(
        div()
            .w(px(380.0))
            .h(px(640.0))
            .child(bots_pane.clone())
            .into_any_element(),
        Rc::new(RefCell::new(None)),
        380.0,
        640.0,
        window,
        cx,
    );
    let header_vp_before = bots_pane
        .read(cx)
        .room_list_state
        .viewport_bounds()
        .origin
        .y;
    let first_msg_y_before = bots_pane
        .read(cx)
        .room_list_state
        .bounds_for_item(1)
        .map(|b| f32::from(b.origin.y - header_vp_before));

    let older_page_2: Vec<desk_protocol::RoomMessage> = (1..=40)
        .map(|seq| desk_protocol::RoomMessage {
            message_id: format!("rm-{seq}"),
            room_id: "room-10k".to_string(),
            sender_bot_id: Some("bot-10k".to_string()),
            sender_role: "assistant".to_string(),
            content: format!("최상단 클릭 이전 메시지 #{seq}"),
            turn_seq: Some(seq),
            seq_order: Some(seq),
            ..Default::default()
        })
        .collect();
    bots_pane.update(cx, |p, cx| {
        p.request_load_older_room_messages("room-10k", cx);
        p.apply_room_messages_page(
            "room-10k",
            Some("41"),
            desk_protocol::RoomMessagesPage {
                messages: older_page_2,
                has_more: true,
                next_before_seq: Some("1".to_string()),
                total_count: Some(10_080),
            },
            cx,
        );
    });
    for _ in 0..2 {
        let _ = prepaint_measured(
            div()
                .w(px(380.0))
                .h(px(640.0))
                .child(bots_pane.clone())
                .into_any_element(),
            Rc::new(RefCell::new(None)),
            380.0,
            640.0,
            window,
            cx,
        );
    }
    let header_vp_after = bots_pane
        .read(cx)
        .room_list_state
        .viewport_bounds()
        .origin
        .y;
    let first_msg_y_after = bots_pane
        .read(cx)
        .room_list_state
        .bounds_for_item(41)
        .map(|b| f32::from(b.origin.y - header_vp_after));
    let header_click_delta_px = match (first_msg_y_before, first_msg_y_after) {
        (Some(before_y), Some(after_y)) => (after_y - before_y).abs(),
        other => {
            failures.push(format!(
                "wave2_header_click_prepend: missing measured row bounds {other:?}"
            ));
            999.0
        }
    };
    if header_click_delta_px > 1.5 {
        failures.push(format!(
            "wave2_header_click_prepend: measured |delta| = {header_click_delta_px:.2}px > 1.5px (before={first_msg_y_before:?}, after={first_msg_y_after:?})"
        ));
    }

    println!(
        "MEASURED|wave2_virtualized|10k_bot_items={bot_item_count}|10k_room_items={room_item_count_before}|bot_has_more_flip_delta_px={bot_has_more_delta_px:.3}|room_mid_delta_px={room_mid_delta_px:.3}|header_click_380_delta_px={header_click_delta_px:.3}"
    );
}

fn measure_genui_narrow_table_and_expired_proposal(
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let table = desk_protocol::GenUiTable {
        columns: vec![
            "항목".to_string(),
            "상태".to_string(),
            "담당 봇".to_string(),
            "예상 소요".to_string(),
            "검증 결과".to_string(),
        ],
        rows: vec![
            vec![
                "API 스키마 정리".to_string(),
                "진행 중".to_string(),
                "코딩 봇".to_string(),
                "25분".to_string(),
                "단위 테스트 통과".to_string(),
            ],
            vec![
                "모바일 화면 검수".to_string(),
                "대기 중".to_string(),
                "QA 봇".to_string(),
                "40분".to_string(),
                "좁은 폭 레이아웃 확인".to_string(),
            ],
        ],
    };
    let expired_card = desk_protocol::RoomOwnerCard {
        card_id: "card-exp-layout-1".to_string(),
        kind: "action_proposal".to_string(),
        room_id: "room-ux-layout".to_string(),
        chain_id: "chain-ux-layout".to_string(),
        reason: "next_step".to_string(),
        bot_id: Some("bot-pm".to_string()),
        prompt: Some("조사 결과를 요약 문서로 저장할까요?".to_string()),
        status: Some("expired".to_string()),
        ..Default::default()
    };
    let expected_min_row_w =
        (table.columns.len() as f32) * crate::genui_view::GENUI_TABLE_CELL_MIN_WIDTH_PX;

    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let palette = ThemePalette::for_mode(mode);
        for width in [320.0_f32, 360.0_f32, 380.0_f32, 760.0_f32] {
            let outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
            let rows_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
            let cells_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
            let tbl_el = crate::genui_view::render_genui_table_observed(
                "narrow-check",
                "진행 현황 비교표",
                Some("좁은 창에서도 가로 스크롤로 열 너비를 유지합니다."),
                &table,
                palette,
                Some(Rc::clone(&rows_slot)),
                Some(Rc::clone(&cells_slot)),
            )
            .into_any_element();
            let outer = prepaint_measured(tbl_el, outer_slot, width, 480.0, window, cx);
            let rows = rows_slot.borrow().clone();
            let cells = cells_slot.borrow().clone();
            let tag = format!("genui_table/{mode:?}@{width:.0}");
            if px_f(outer.size.width) > width + EPS {
                failures.push(format!(
                    "{tag}: outer wrapper {:.1} > viewport {:.1}",
                    px_f(outer.size.width),
                    width
                ));
            }
            if rows.len() != 3 {
                failures.push(format!(
                    "{tag}: expected 3 rows (header + 2), got {}",
                    rows.len()
                ));
            }
            for (r_ix, row_b) in rows.iter().enumerate() {
                check_vertical_crush(&format!("{tag}:row-{r_ix}"), *row_b, failures);
                if px_f(row_b.size.width) < expected_min_row_w - 1.0 {
                    failures.push(format!(
                        "{tag}: row-{r_ix} width {:.1} < expected min {:.1}",
                        px_f(row_b.size.width),
                        expected_min_row_w
                    ));
                }
            }
            if cells.len() != 15 {
                failures.push(format!("{tag}: expected 15 cells, got {}", cells.len()));
            }
            let mut min_cell_w = f32::INFINITY;
            let mut max_cell_h = 0.0_f32;
            for (c_ix, cell_b) in cells.iter().enumerate() {
                let cw = px_f(cell_b.size.width);
                let ch = px_f(cell_b.size.height);
                min_cell_w = min_cell_w.min(cw);
                max_cell_h = max_cell_h.max(ch);
                check_vertical_crush(&format!("{tag}:cell-{c_ix}"), *cell_b, failures);
                if cw < crate::genui_view::GENUI_TABLE_CELL_MIN_WIDTH_PX - 1.0 {
                    failures.push(format!(
                        "{tag}: cell-{c_ix} width {:.1} < min {:.1}",
                        cw,
                        crate::genui_view::GENUI_TABLE_CELL_MIN_WIDTH_PX
                    ));
                }
            }

            let exp_outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
            let exp_ctx = crate::genui_view::RoomActionProposalRenderCtx {
                card_ix: 9,
                bot_name: "기획 봇",
                now_ms: 1_700_000_000_000,
                in_flight: false,
                enabled: true,
                palette,
                on_select: None,
            };
            let exp_el =
                crate::genui_view::render_room_action_proposal_card(&expired_card, &exp_ctx)
                    .into_any_element();
            let exp_outer = prepaint_measured(exp_el, exp_outer_slot, width, 400.0, window, cx);
            let exp_tag = format!("expired_proposal/{mode:?}@{width:.0}");
            check_vertical_crush(&exp_tag, exp_outer, failures);
            if px_f(exp_outer.size.width) > width + EPS {
                failures.push(format!(
                    "{exp_tag}: outer width {:.1} > viewport {:.1}",
                    px_f(exp_outer.size.width),
                    width
                ));
            }
            println!(
                "MEASURED|genui_table|{mode:?}|{width:.0}|outer={:.1}x{:.1}|row0_w={:.1}|min_cell_w={:.1}|max_cell_h={:.1}|expired={:.1}x{:.1}",
                px_f(outer.size.width),
                px_f(outer.size.height),
                rows.first().map(|r| px_f(r.size.width)).unwrap_or(0.0),
                min_cell_w,
                max_cell_h,
                px_f(exp_outer.size.width),
                px_f(exp_outer.size.height),
            );
        }
    }
}

struct AuditRoot;

impl Render for AuditRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        canvas(
            move |_, window, cx| {
                let mut failures = Vec::new();
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    measure_connected_devices(window, cx, &mut failures);
                    measure_mobile_pairing_modal_and_devices(window, cx, &mut failures);
                    measure_approval_reason_callouts(window, cx, &mut failures);
                    measure_fixed_height_scroll_containers(window, cx, &mut failures);
                    measure_streaming_markdown(window, cx, &mut failures);
                    measure_manual_refresh_account_card(window, cx, &mut failures);
                    measure_provider_accounts_registry_variants(window, cx, &mut failures);
                    measure_group_room_markdown_and_proposal_cards(window, cx, &mut failures);
                    measure_genui_narrow_table_and_expired_proposal(window, cx, &mut failures);
                    measure_wave2_virtualized_transcript_prepend_anchor_and_compact_card(
                        window,
                        cx,
                        &mut failures,
                    );
                }));
                if outcome.is_err() {
                    eprintln!("FAIL: panic during ux_reliability_layout measurement");
                    std::process::exit(1);
                }
                if !failures.is_empty() {
                    for f in &failures {
                        eprintln!("FAIL: {f}");
                    }
                    std::process::exit(1);
                }
                println!("ux_reliability_layout: all CoreText+Taffy checks passed");
                std::process::exit(0);
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

pub fn run() {
    Application::new().run(move |cx: &mut App| {
        let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(900.0)));
        if let Err(err) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            |_, cx| cx.new(|_| AuditRoot),
        ) {
            eprintln!("FAIL: failed to open hidden layout window: {err}");
            std::process::exit(1);
        }
    });
}
