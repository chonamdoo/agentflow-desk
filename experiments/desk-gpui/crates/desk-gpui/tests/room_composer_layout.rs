use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex};

use desk_protocol::{
    RoomDetail, RoomMemberRef, RoomMessage, RoomProgressEvent, RoomReplyTarget, RoomSummary,
};
use gpui::{
    AnyElement, App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement,
    ParentElement, Pixels, Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point,
    px, size,
};

use crate::bots_pane::{BotListItemView, BotRunItemView, BotsPane, BotsPaneCallbacks, LayoutProbe};
use crate::composer::{
    ComposerBuffer, ComposerDragState, ComposerToolHost, build_composer_text_runs,
    compute_wrapped_caret, hit_test_wrapped_lines,
};
use crate::model_picker::{PickerModelOption, PickerProvider};
use crate::theme::{ThemeMode, ThemePalette, composer_layout};
use crate::thread_pane::ThreadPane;

const EPS: f32 = 1.5;

fn px_f(v: Pixels) -> f32 {
    f32::from(v)
}

fn right_of(b: Bounds<Pixels>) -> f32 {
    px_f(b.origin.x) + px_f(b.size.width)
}

fn bottom_of(b: Bounds<Pixels>) -> f32 {
    px_f(b.origin.y) + px_f(b.size.height)
}

fn rects_overlap(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    let ax1 = px_f(a.origin.x);
    let ay1 = px_f(a.origin.y);
    let ax2 = right_of(a);
    let ay2 = bottom_of(a);
    let bx1 = px_f(b.origin.x);
    let by1 = px_f(b.origin.y);
    let bx2 = right_of(b);
    let by2 = bottom_of(b);
    ax1 < bx2 - EPS && ax2 > bx1 + EPS && ay1 < by2 - EPS && ay2 > by1 + EPS
}

fn sample_picker_providers() -> Vec<PickerProvider> {
    vec![PickerProvider {
        id: "claude".to_string(),
        display_name: "Claude".to_string(),
        supports_effort: true,
        discovery_status: None,
        discovery_error: None,
        models: vec![PickerModelOption {
            id: "sonnet".to_string(),
            label: "Sonnet 4.6".to_string(),
            resolved_id: Some("claude-sonnet-4-6".to_string()),
            efforts: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
            default_effort: Some("medium".to_string()),
            is_default: true,
            description: None,
            service_tiers: Vec::new(),
        }],
    }]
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

pub(crate) fn noop_callbacks() -> BotsPaneCallbacks {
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
    }
}

fn check_inside(
    tag: &str,
    name: &str,
    child: Bounds<Pixels>,
    container: Bounds<Pixels>,
    failures: &mut Vec<String>,
) {
    if px_f(child.size.width) <= 0.5 || px_f(child.size.height) <= 0.5 {
        failures.push(format!("{tag}: {name} not measured ({:?})", child.size));
        return;
    }
    if px_f(child.origin.x) < px_f(container.origin.x) - EPS
        || right_of(child) > right_of(container) + EPS
        || px_f(child.origin.y) < px_f(container.origin.y) - EPS
        || bottom_of(child) > bottom_of(container) + EPS
    {
        failures.push(format!(
            "{tag}: {name} [{:.1}..{:.1}, {:.1}..{:.1}] clipped outside [{:.1}..{:.1}, {:.1}..{:.1}]",
            px_f(child.origin.x),
            right_of(child),
            px_f(child.origin.y),
            bottom_of(child),
            px_f(container.origin.x),
            right_of(container),
            px_f(container.origin.y),
            bottom_of(container),
        ));
    }
    if px_f(child.size.width) < 28.0 && px_f(child.size.height) > 44.0 {
        failures.push(format!(
            "{tag}: {name} vertical crush ({:.1}x{:.1})",
            px_f(child.size.width),
            px_f(child.size.height),
        ));
    }
}

fn measure_room_tools(
    pane: &gpui::Entity<BotsPane>,
    probe: &LayoutProbe,
    size: (f32, f32),
    running: bool,
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) -> Option<Bounds<Pixels>> {
    let (width, height) = size;
    let paint = |window: &mut Window, cx: &mut App| {
        probe.lock().expect("probe").clear();
        prepaint_sized(
            div()
                .w(px(width))
                .h(px(height))
                .child(pane.clone())
                .into_any_element(),
            width,
            height,
            window,
            cx,
        );
    };
    if let Ok(mut slot) = pane.read(cx).context_toggle_bounds.lock() {
        *slot = None;
    }
    for _ in 0..2 {
        paint(window, cx);
    }
    let map = probe.lock().expect("collapsed").clone();
    let card = map["bots-room-composer-card"];
    let has_usage = pane.read(cx).usage_display().is_some();
    let tag = format!("room_toolbar@{width}/{running}");
    let attach = map["bots-room-attach-btn"];
    let model = map["bots-room-model-picker"];
    let send = map["bots-room-send-btn"];
    for (key, bounds) in [("attach", attach), ("model", model), ("submit", send)] {
        check_inside(&tag, key, bounds, card, failures);
        if (px_f(bounds.center().y) - px_f(send.center().y)).abs() > EPS {
            failures.push(format!("{tag}: {key} wrapped"));
        }
    }
    if attach.right() > model.left()
        || model.right() > send.left()
        || map.contains_key("bots-room-reply-picker")
    {
        failures.push(format!("{tag}: wrong compact actions"));
    }
    if has_usage
        && pane
            .read(cx)
            .context_toggle_bounds
            .lock()
            .expect("collapsed context bounds")
            .is_some()
    {
        failures.push(format!(
            "{tag}: context control must stay folded while tray is closed"
        ));
    }
    pane.update(cx, |pane, cx| pane.activate_composer_tools(true, cx));
    paint(window, cx);
    let open_context_bounds = *pane
        .read(cx)
        .context_toggle_bounds
        .lock()
        .expect("open context bounds");
    pane.update(cx, |pane, cx| pane.activate_composer_tools(true, cx));
    if pane
        .read(cx)
        .context_toggle_bounds
        .lock()
        .expect("closed context bounds")
        .is_some()
    {
        failures.push(format!(
            "{tag}: context control bounds must clear immediately after closing tray"
        ));
    }
    open_context_bounds
}

fn measure_room_composer_matrix(window: &mut Window, cx: &mut App, failures: &mut Vec<String>) {
    let widths = [1440.0_f32, 900.0_f32, 480.0_f32, 400.0_f32, 360.0_f32];
    let themes = [ThemeMode::Dark, ThemeMode::Light];
    let target_modes: [(&str, Option<RoomReplyTarget>); 3] = [
        (
            "long_bot",
            Some(RoomReplyTarget::Bot {
                bot_id: "bot-long-kr".to_string(),
            }),
        ),
        ("all_bots", Some(RoomReplyTarget::All)),
        ("auto", None),
    ];

    for theme in themes {
        for width in widths {
            let pane_h = 820.0_f32;
            let probe: LayoutProbe = Arc::new(Mutex::new(BTreeMap::new()));
            let bots_pane = cx.new(|cx| {
                let mut pane = BotsPane::new(cx, noop_callbacks());
                pane.set_theme(theme, cx);
                pane.layout_probe = Some(Arc::clone(&probe));
                let bot_long = BotListItemView {
                    bot_id: "bot-long-kr".to_string(),
                    slug: "product-strategy-lead".to_string(),
                    execution_mode: None,
                    name: "프로덕트 전략 및 시장조사 분석 리드".to_string(),
                    role: "전략 리드".to_string(),
                    origin_template_id: None,
                    conversation_id: None,
                    project_id: None,
                    avatar_seed: None,
                    exec_host_id: None,
                    state: "active".to_string(),
                    autonomy_level: 2,
                    approval_mode: None,
                    write_mode: Some("workspace_write".to_string()),
                    effective_write_scope: None,
                    exec_tier: 2,
                    policy_epoch: 1,
                    soul_sha256: None,
                    instructions_md: None,
                    is_primary: true,
                };
                let bot_ui = BotListItemView {
                    bot_id: "bot-ui-design".to_string(),
                    slug: "ui-design".to_string(),
                    execution_mode: None,
                    name: "UI 디자인".to_string(),
                    role: "디자인".to_string(),
                    origin_template_id: None,
                    conversation_id: None,
                    project_id: None,
                    avatar_seed: None,
                    exec_host_id: None,
                    state: "active".to_string(),
                    autonomy_level: 1,
                    approval_mode: None,
                    write_mode: Some("workspace_write".to_string()),
                    effective_write_scope: None,
                    exec_tier: 1,
                    policy_epoch: 1,
                    soul_sha256: None,
                    instructions_md: None,
                    is_primary: false,
                };
                pane.set_bots(vec![bot_long, bot_ui], None, cx);
                pane.set_picker_providers(sample_picker_providers(), cx);

                let room = RoomSummary {
                    room_id: "room-ux-p2".to_string(),
                    name: "신사업 디자인 스프린트".to_string(),
                    mode: "pipeline".to_string(),
                    state: "IDLE".to_string(),
                    coordinator_bot_id: Some("bot-long-kr".to_string()),
                    turn_seq: 2,
                    hop_count: 1,
                    max_hops: 6,
                    workspace_path: Some("/tmp/desk-workspaces/rooms/room-ux-p2".to_string()),
                    workspace_label: Some("테스트-워크스페이스".to_string()),
                    members: vec![
                        RoomMemberRef::Id("bot-long-kr".to_string()),
                        RoomMemberRef::Id("bot-ui-design".to_string()),
                    ],
                    ..Default::default()
                };
                let detail = RoomDetail {
                    room: room.clone(),
                    messages: vec![
                        RoomMessage {
                            message_id: "rm-u1".to_string(),
                            room_id: "room-ux-p2".to_string(),
                            sender_role: "user".to_string(),
                            content: "신규 랜딩 페이지 시안을 정리해 주세요.".to_string(),
                            seq_order: Some(1),
                            ..Default::default()
                        },
                        RoomMessage {
                            message_id: "rm-b1".to_string(),
                            room_id: "room-ux-p2".to_string(),
                            sender_role: "assistant".to_string(),
                            sender_bot_id: Some("bot-long-kr".to_string()),
                            content: "핵심 가치 제안과 3단 히어로 구성을 정리했습니다.".to_string(),
                            provider: Some("claude".to_string()),
                            model: Some("sonnet".to_string()),
                            duration_ms: Some(3_200),
                            seq_order: Some(2),
                            ..Default::default()
                        },
                    ],
                };
                pane.set_rooms(vec![room], cx);
                pane.set_room_detail(detail, cx);
                pane.select_room(Some("room-ux-p2".to_string()), cx);
                pane.apply_usage_result_for_conversation(
                    "room:room-ux-p2",
                    None,
                    Some(desk_protocol::UsageSessionSummary {
                        session_id: "room:room-ux-p2".to_string(),
                        context_usage: Some(Default::default()),
                        ..Default::default()
                    }),
                    cx,
                );
                pane.apply_usage_result_for_conversation(
                    "bot:bot-long-kr",
                    None,
                    Some(desk_protocol::UsageSessionSummary {
                        session_id: "bot:bot-long-kr".to_string(),
                        ..Default::default()
                    }),
                    cx,
                );
                pane
            });

            for (mode_name, target) in &target_modes {
                probe.lock().expect("clear").clear();
                bots_pane.update(cx, |pane, cx| {
                    pane.set_room_reply_target("room-ux-p2", target.clone(), cx);
                });
                let open_context_bounds = measure_room_tools(
                    &bots_pane,
                    &probe,
                    (width, pane_h),
                    false,
                    window,
                    cx,
                    failures,
                );
                let map = probe.lock().expect("read probe").clone();
                let pane_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(width), px(pane_h)));
                let tag = format!("room_composer/{theme:?}/{mode_name}@{width:.0}");

                let card = map
                    .get("bots-room-composer-card")
                    .copied()
                    .unwrap_or_default();
                let attach = map.get("bots-room-attach-btn").copied().unwrap_or_default();
                let reply = map
                    .get("bots-room-reply-picker")
                    .copied()
                    .unwrap_or_default();
                let model = map
                    .get("bots-room-model-picker")
                    .copied()
                    .unwrap_or_default();
                let send = map.get("bots-room-send-btn").copied().unwrap_or_default();
                let hint = map.get("bots-room-hint").copied().unwrap_or_default();
                let submit = map.get("bots-room-submit").copied().unwrap_or_default();
                let footer = map
                    .get("bots-room-workspace-footer")
                    .copied()
                    .unwrap_or_default();
                let msg_card = map.get("bots-room-msg-card").copied().unwrap_or_default();
                let msg_dur = map
                    .get("bots-room-msg-duration")
                    .copied()
                    .unwrap_or_default();
                let msg_reply = map.get("bots-room-msg-reply").copied().unwrap_or_default();

                println!(
                    "MEASURED|{tag}|card={:.1}x{:.1}|attach={:.1}x{:.1}|reply={:.1}x{:.1}|model={:.1}x{:.1}|send={:.1}x{:.1}|footer={:.1}x{:.1}|dur={:.1}x{:.1}|msg_reply={:.1}x{:.1}",
                    px_f(card.size.width),
                    px_f(card.size.height),
                    px_f(attach.size.width),
                    px_f(attach.size.height),
                    px_f(reply.size.width),
                    px_f(reply.size.height),
                    px_f(model.size.width),
                    px_f(model.size.height),
                    px_f(send.size.width),
                    px_f(send.size.height),
                    px_f(footer.size.width),
                    px_f(footer.size.height),
                    px_f(msg_dur.size.width),
                    px_f(msg_dur.size.height),
                    px_f(msg_reply.size.width),
                    px_f(msg_reply.size.height),
                );

                check_inside(&tag, "composer_card", card, pane_bounds, failures);
                check_inside(&tag, "hint_bar", hint, card, failures);
                check_inside(&tag, "submit_bar", submit, card, failures);
                check_inside(&tag, "attach_btn", attach, card, failures);
                check_inside(&tag, "reply_picker", reply, card, failures);
                check_inside(&tag, "model_picker", model, card, failures);
                if bots_pane.read(cx).usage_display().is_none() {
                    failures.push(format!("{tag}: room usage lost after stale bot response"));
                }
                let usage =
                    open_context_bounds.expect("room usage retained after stale bot response");
                check_inside(&tag, "context", usage, card, failures);
                if usage.bottom() > model.top() || rects_overlap(usage, reply) {
                    failures.push(format!("{tag}: usage overlaps tray controls or toolbar"));
                }
                check_inside(&tag, "send_btn", send, card, failures);
                check_inside(&tag, "workspace_footer", footer, pane_bounds, failures);
                check_inside(&tag, "msg_duration", msg_dur, msg_card, failures);
                check_inside(&tag, "msg_reply_btn", msg_reply, msg_card, failures);

                if rects_overlap(attach, reply) {
                    failures.push(format!("{tag}: attach_btn overlaps reply_picker"));
                }
                if rects_overlap(model, send) {
                    failures.push(format!("{tag}: model_picker overlaps send_btn"));
                }
                if rects_overlap(hint, submit) {
                    failures.push(format!("{tag}: left hint bar overlaps right action bar"));
                }
                if rects_overlap(card, footer) {
                    failures.push(format!("{tag}: composer_card overlaps workspace_footer"));
                }
                if px_f(footer.origin.y) < bottom_of(card) - EPS {
                    failures.push(format!(
                        "{tag}: workspace_footer top {:.1} < composer_card bottom {:.1}",
                        px_f(footer.origin.y),
                        bottom_of(card),
                    ));
                }
                if rects_overlap(msg_dur, msg_reply) {
                    failures.push(format!("{tag}: msg_duration overlaps msg_reply_btn"));
                }
                if right_of(msg_reply) > right_of(msg_card) + EPS {
                    failures.push(format!(
                        "{tag}: msg_reply_btn right {:.1} > msg_card right {:.1}",
                        right_of(msg_reply),
                        right_of(msg_card),
                    ));
                }
            }
        }
    }
}

fn verify_coretext_wrapped_drag_selection(window: &mut Window, failures: &mut Vec<String>) {
    let sample =
        "한글 텍스트 드래그 복사 테스트입니다.\n두 번째 줄 AgentFlow wrapped selection check";
    let palette = ThemePalette::for_mode(ThemeMode::Dark);
    let runs = build_composer_text_runs(sample.len(), false, None, palette, false);
    let line_height = px(20.0);
    let wrap_width = px(180.0);
    let origin = point(px(16.0), px(12.0));
    let lines: Vec<gpui::WrappedLine> = match window.text_system().shape_text(
        sample.into(),
        px(13.0),
        &runs,
        Some(wrap_width),
        None,
    ) {
        Ok(shaped) => shaped.into_iter().collect(),
        Err(err) => {
            failures.push(format!("coretext_drag: shape_text failed: {err}"));
            return;
        }
    };

    let start_utf8 = sample.find("드래그").unwrap();
    let end_utf8 = sample.find("테스트").unwrap() + "테스트".len();
    let p_start = compute_wrapped_caret(sample, start_utf8, &lines, origin, line_height);
    let p_end = compute_wrapped_caret(sample, end_utf8, &lines, origin, line_height);

    let hit_start = hit_test_wrapped_lines(
        sample,
        &lines,
        origin.x,
        origin.y,
        line_height,
        point(p_start.x + px(1.0), p_start.y + px(8.0)),
    );
    let hit_end = hit_test_wrapped_lines(
        sample,
        &lines,
        origin.x,
        origin.y,
        line_height,
        point(p_end.x + px(1.0), p_end.y + px(8.0)),
    );

    let mut buf = ComposerBuffer::new();
    buf.replace_text_in_range(None, sample);
    let mut drag = ComposerDragState::default();
    drag.begin_click(&mut buf, hit_start, 1, false);
    drag.update_drag(&mut buf, hit_end);
    drag.end_drag();
    if buf.selected_text().as_deref() != Some("드래그 복사 테스트") {
        failures.push(format!(
            "coretext_drag: expected '드래그 복사 테스트', got {:?}",
            buf.selected_text()
        ));
    }

    let line2_utf8 = sample.find("AgentFlow").unwrap();
    let p_line2 = compute_wrapped_caret(sample, line2_utf8, &lines, origin, line_height);
    let hit_line2 = hit_test_wrapped_lines(
        sample,
        &lines,
        origin.x,
        origin.y,
        line_height,
        point(p_line2.x + px(1.0), p_line2.y + px(8.0)),
    );
    drag.begin_click(&mut buf, hit_line2, 2, false);
    drag.end_drag();
    if buf.selected_text().as_deref() != Some("AgentFlow") {
        failures.push(format!(
            "coretext_drag: double-click expected 'AgentFlow', got {:?}",
            buf.selected_text()
        ));
    }

    let cut = buf.cut_selected();
    if cut.as_deref() != Some("AgentFlow") {
        failures.push(format!(
            "coretext_drag: cut_selected expected 'AgentFlow', got {:?}",
            cut
        ));
    }
    println!(
        "MEASURED|coretext_drag|lines={}|korean_drag_ok=true|double_click_cut_ok=true",
        lines.len()
    );
}

fn sample_stop_unify_bots() -> Vec<BotListItemView> {
    vec![
        BotListItemView {
            bot_id: "bot-long-kr".to_string(),
            slug: "product-strategy-lead".to_string(),
            execution_mode: None,
            name: "프로덕트 전략 및 시장조사 분석 리드".to_string(),
            role: "전략 리드".to_string(),
            origin_template_id: None,
            conversation_id: None,
            project_id: None,
            avatar_seed: None,
            exec_host_id: None,
            state: "active".to_string(),
            autonomy_level: 2,
            approval_mode: None,
            write_mode: Some("workspace_write".to_string()),
            effective_write_scope: None,
            exec_tier: 2,
            policy_epoch: 1,
            soul_sha256: None,
            instructions_md: None,
            is_primary: true,
        },
        BotListItemView {
            bot_id: "bot-ui-design".to_string(),
            slug: "ui-design".to_string(),
            execution_mode: None,
            name: "UI 디자인".to_string(),
            role: "디자인".to_string(),
            origin_template_id: None,
            conversation_id: None,
            project_id: None,
            avatar_seed: None,
            exec_host_id: None,
            state: "active".to_string(),
            autonomy_level: 1,
            approval_mode: None,
            write_mode: Some("workspace_write".to_string()),
            effective_write_scope: None,
            exec_tier: 1,
            policy_epoch: 1,
            soul_sha256: None,
            instructions_md: None,
            is_primary: false,
        },
        BotListItemView {
            bot_id: "bot-idle-review".to_string(),
            slug: "idle-review".to_string(),
            execution_mode: None,
            name: "대기 중 리뷰어".to_string(),
            role: "리뷰".to_string(),
            origin_template_id: None,
            conversation_id: None,
            project_id: None,
            avatar_seed: None,
            exec_host_id: None,
            state: "active".to_string(),
            autonomy_level: 1,
            approval_mode: None,
            write_mode: Some("workspace_write".to_string()),
            effective_write_scope: None,
            exec_tier: 1,
            policy_epoch: 1,
            soul_sha256: None,
            instructions_md: None,
            is_primary: false,
        },
    ]
}

fn verify_stop_unification_callbacks(cx: &mut App, failures: &mut Vec<String>) {
    let thread_pane =
        cx.new(|cx| ThreadPane::new(cx, Arc::new(|_| {}), Arc::new(|| {}), Arc::new(|| {})));
    let thread_callbacks = ThreadPane::build_working_card_callbacks_for_provider(thread_pane, None);
    if thread_callbacks.on_stop.is_some() {
        failures.push("stop_unify: thread WorkingCardCallbacks.on_stop must be None".to_string());
    }
    if thread_callbacks.on_retry.is_none()
        || thread_callbacks.on_toggle_details.is_none()
        || thread_callbacks.on_copy_command.is_none()
    {
        failures.push(
            "stop_unify: thread WorkingCardCallbacks must keep retry/toggle/copy".to_string(),
        );
    }

    let bots_pane = cx.new(|cx| {
        let mut pane = BotsPane::new(cx, noop_callbacks());
        pane.set_bots(sample_stop_unify_bots(), None, cx);
        pane.set_runs(
            "bot-long-kr",
            vec![BotRunItemView {
                run_id: "run-1".to_string(),
                state: "running".to_string(),
                prompt: "시장조사 정리".to_string(),
                summary: None,
                created_at: 1_700_000_000_000,
            }],
            std::time::Instant::now(),
            cx,
        );
        pane.set_runs(
            "bot-ui-design",
            vec![BotRunItemView {
                run_id: "run-2".to_string(),
                state: "running".to_string(),
                prompt: "와이어프레임 정리".to_string(),
                summary: None,
                created_at: 1_700_000_000_100,
            }],
            std::time::Instant::now(),
            cx,
        );
        pane
    });

    let bot_callbacks =
        BotsPane::build_bot_working_card_callbacks("bot-long-kr", bots_pane.clone());
    if bot_callbacks.on_stop.is_some() {
        failures.push("stop_unify: 1:1 bot WorkingCardCallbacks.on_stop must be None".to_string());
    }
    if bot_callbacks.on_retry.is_none()
        || bot_callbacks.on_toggle_details.is_none()
        || bot_callbacks.on_copy_command.is_none()
    {
        failures.push(
            "stop_unify: 1:1 bot WorkingCardCallbacks must keep retry/toggle/copy".to_string(),
        );
    }

    let palette = ThemePalette::for_mode(ThemeMode::Dark);
    let bots = sample_stop_unify_bots();
    let active_selected_bot = &bots[0];
    let idle_selected_bot = &bots[2];

    let concurrent_when_active_selected = bots_pane.read(cx).build_concurrent_working_room(
        active_selected_bot,
        "동시 응답 중인 봇",
        palette,
        bots_pane.clone(),
    );
    match concurrent_when_active_selected {
        None => failures.push(
            "stop_unify: expected Some(WorkingRoomData) for 2 concurrent running bots".to_string(),
        ),
        Some(room) => {
            if room.on_stop_all.is_some() {
                failures.push(
                    "stop_unify: concurrent WorkingRoomData.on_stop_all must be None when selected bot is active"
                        .to_string(),
                );
            }
            if room.entries.iter().any(|e| e.callbacks.on_stop.is_some()) {
                failures.push(
                    "stop_unify: concurrent WorkingRoomEntry.callbacks.on_stop must be None"
                        .to_string(),
                );
            }
        }
    }

    let concurrent_when_idle_selected = bots_pane.read(cx).build_concurrent_working_room(
        idle_selected_bot,
        "동시 응답 중인 봇",
        palette,
        bots_pane.clone(),
    );
    match concurrent_when_idle_selected {
        None => failures
            .push("stop_unify: expected Some(WorkingRoomData) when idle bot selected".to_string()),
        Some(room) => {
            if room.on_stop_all.is_none() {
                failures.push(
                    "stop_unify: concurrent WorkingRoomData.on_stop_all must be Some when selected bot is idle"
                        .to_string(),
                );
            }
            if room.entries.iter().any(|e| e.callbacks.on_stop.is_some()) {
                failures.push(
                    "stop_unify: concurrent WorkingRoomEntry.callbacks.on_stop must stay None"
                        .to_string(),
                );
            }
        }
    }

    let running_room = RoomSummary {
        room_id: "room-stop-unify".to_string(),
        name: "실행 중 그룹 대화".to_string(),
        mode: "pipeline".to_string(),
        state: "TURN_ACTIVE".to_string(),
        coordinator_bot_id: Some("bot-long-kr".to_string()),
        turn_owner: Some("bot-long-kr".to_string()),
        turn_seq: 3,
        hop_count: 1,
        max_hops: 6,
        members: vec![
            RoomMemberRef::Id("bot-long-kr".to_string()),
            RoomMemberRef::Id("bot-ui-design".to_string()),
        ],
        ..Default::default()
    };
    bots_pane.update(cx, |pane, cx| {
        pane.set_rooms(vec![running_room.clone()], cx);
        pane.apply_room_progress_event(
            RoomProgressEvent {
                room_id: running_room.room_id.clone(),
                chain_id: Some("chain-1".to_string()),
                bot_id: "bot-long-kr".to_string(),
                display_name: Some("전략 리드".to_string()),
                provider: Some("claude".to_string()),
                model: Some("sonnet".to_string()),
                hop: Some(1),
                max_hops: Some(6),
                phase: "writing".to_string(),
                label: "응답 작성 중…".to_string(),
                heartbeat: false,
                has_output: true,
            },
            cx,
        );
    });
    match bots_pane
        .read(cx)
        .build_active_room_working_card(&running_room, palette)
    {
        None => failures
            .push("stop_unify: expected Some(WorkingRoomData) for running group room".to_string()),
        Some(room_card) => {
            if room_card.on_stop_all.is_some() {
                failures.push(
                    "stop_unify: group room WorkingRoomData.on_stop_all must be None".to_string(),
                );
            }
            if room_card
                .entries
                .iter()
                .any(|e| e.callbacks.on_stop.is_some())
            {
                failures.push(
                    "stop_unify: group room WorkingRoomEntry.callbacks.on_stop must be None"
                        .to_string(),
                );
            }
        }
    }
    println!(
        "MEASURED|stop_unify_callbacks|thread_on_stop=none|bot_on_stop=none|concurrent_active_on_stop_all=none|concurrent_idle_on_stop_all=some|room_on_stop_all=none"
    );
}

fn measure_running_room_composer_stop_and_send_matrix(
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let widths = [1440.0_f32, 900.0_f32, 480.0_f32, 400.0_f32, 360.0_f32];
    let themes = [ThemeMode::Dark, ThemeMode::Light];
    let pane_h = 820.0_f32;

    for theme in themes {
        for width in widths {
            let probe: LayoutProbe = Arc::new(Mutex::new(BTreeMap::new()));
            let room = RoomSummary {
                room_id: "room-running-stop".to_string(),
                name: "실행 중 그룹 대화".to_string(),
                mode: "pipeline".to_string(),
                state: "TURN_ACTIVE".to_string(),
                coordinator_bot_id: Some("bot-long-kr".to_string()),
                turn_owner: Some("bot-long-kr".to_string()),
                turn_seq: 3,
                hop_count: 1,
                max_hops: 6,
                workspace_path: Some("/tmp/desk-workspaces/rooms/room-running-stop".to_string()),
                workspace_label: Some("테스트-워크스페이스".to_string()),
                members: vec![
                    RoomMemberRef::Id("bot-long-kr".to_string()),
                    RoomMemberRef::Id("bot-ui-design".to_string()),
                ],
                ..Default::default()
            };
            let detail = RoomDetail {
                room: room.clone(),
                messages: vec![RoomMessage {
                    message_id: "rm-run-1".to_string(),
                    room_id: room.room_id.clone(),
                    sender_role: "user".to_string(),
                    content: "신규 랜딩 페이지 시안을 정리해 주세요.".to_string(),
                    seq_order: Some(1),
                    ..Default::default()
                }],
            };

            let bots_pane = cx.new(|cx| {
                let mut pane = BotsPane::new(cx, noop_callbacks());
                pane.set_theme(theme, cx);
                pane.layout_probe = Some(Arc::clone(&probe));
                pane.set_bots(sample_stop_unify_bots(), None, cx);
                pane.set_picker_providers(sample_picker_providers(), cx);
                pane.set_rooms(vec![room.clone()], cx);
                pane.set_room_detail(detail, cx);
                pane.select_room(Some(room.room_id.clone()), cx);
                pane.apply_room_progress_event(
                    RoomProgressEvent {
                        room_id: room.room_id.clone(),
                        chain_id: Some("chain-run".to_string()),
                        bot_id: "bot-long-kr".to_string(),
                        display_name: Some("전략 리드".to_string()),
                        provider: Some("claude".to_string()),
                        model: Some("sonnet".to_string()),
                        hop: Some(1),
                        max_hops: Some(6),
                        phase: "writing".to_string(),
                        label: "응답 작성 중…".to_string(),
                        heartbeat: false,
                        has_output: true,
                    },
                    cx,
                );
                pane
            });

            let pane_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(width), px(pane_h)));

            for (draft_tag, draft_text, expect_stop) in [
                ("empty_stop", "", true),
                ("typed_send", "방향을 수정해 주세요", false),
                ("retry", "", true),
            ] {
                probe.lock().expect("clear").clear();
                bots_pane.update(cx, |pane, cx| {
                    pane.set_cloud_context(None, desk_protocol::HostMode::Normal, true, cx);
                    let preview = (draft_tag == "retry").then(|| crate::room_outbox::Preview {
                        id: "pending-a".into(),
                        label: "대기 · 전송 결과를 확인하지 못한 메시지와 첨부 파일 · 첨부 1개"
                            .into(),
                    });
                    pane.room_delivery_changed(
                        room.room_id.clone(),
                        crate::room_outbox::Session::new(
                            &desk_protocol::DeskClient::new(
                                desk_protocol::DeskConfig::new(
                                    "http://127.0.0.1:7123",
                                    "t".repeat(32),
                                )
                                .unwrap(),
                            )
                            .unwrap(),
                            "a".repeat(64),
                            1,
                            None,
                        ),
                        Ok(preview),
                        None,
                        cx,
                    );
                    pane.composer.clear();
                    if !draft_text.is_empty() {
                        pane.composer.replace_text_in_range(None, draft_text);
                    }
                    cx.notify();
                });
                let open_context_bounds = measure_room_tools(
                    &bots_pane,
                    &probe,
                    (width, pane_h),
                    true,
                    window,
                    cx,
                    failures,
                );
                let map = probe.lock().expect("read probe").clone();
                let tag = format!("room_running/{theme:?}/{draft_tag}@{width:.0}");
                if open_context_bounds.is_some() {
                    failures.push(format!(
                        "{tag}: unexpected context bounds without room usage"
                    ));
                }

                let card = map
                    .get("bots-room-composer-card")
                    .copied()
                    .unwrap_or_default();
                let attach = map.get("bots-room-attach-btn").copied().unwrap_or_default();
                let reply = map
                    .get("bots-room-reply-picker")
                    .copied()
                    .unwrap_or_default();
                let model = map
                    .get("bots-room-model-picker")
                    .copied()
                    .unwrap_or_default();
                let action_btn = map.get("bots-room-send-btn").copied().unwrap_or_default();
                let hint = map.get("bots-room-hint").copied().unwrap_or_default();
                let submit = map.get("bots-room-submit").copied().unwrap_or_default();
                let footer = map
                    .get("bots-room-workspace-footer")
                    .copied()
                    .unwrap_or_default();

                if draft_tag == "retry" {
                    let retry = map["room-send-retry"];
                    let discard = map["room-send-discard"];
                    check_inside(&tag, "retry", retry, card, failures);
                    check_inside(&tag, "discard", discard, card, failures);
                    if rects_overlap(retry, discard)
                        || rects_overlap(retry, action_btn)
                        || rects_overlap(discard, action_btn)
                    {
                        failures.push(format!("{tag}: retry actions overlap"));
                    }
                } else if map.contains_key("room-send-retry") {
                    failures.push(format!("{tag}: spurious retry"));
                }
                for mode in ["room-queue", "room-steer", "room-stop-and-send"] {
                    check_inside(&tag, mode, map[mode], card, failures);
                }
                let stop_rendered = map.contains_key("bots-room-stop-btn");
                let send_rendered = map.contains_key("bots-room-send-arrow-btn");
                if expect_stop && (!stop_rendered || send_rendered) {
                    failures.push(format!(
                        "{tag}: expected Stop button (stop={stop_rendered}, send={send_rendered})"
                    ));
                }
                if !expect_stop && (!send_rendered || stop_rendered) {
                    failures.push(format!(
                        "{tag}: expected Send button (stop={stop_rendered}, send={send_rendered})"
                    ));
                }

                println!(
                    "MEASURED|{tag}|btn={:.1}x{:.1}|stop={}|send={}|card={:.1}x{:.1}|model={:.1}x{:.1}|footer={:.1}x{:.1}",
                    px_f(action_btn.size.width),
                    px_f(action_btn.size.height),
                    stop_rendered,
                    send_rendered,
                    px_f(card.size.width),
                    px_f(card.size.height),
                    px_f(model.size.width),
                    px_f(model.size.height),
                    px_f(footer.size.width),
                    px_f(footer.size.height),
                );

                check_inside(&tag, "composer_card", card, pane_bounds, failures);
                check_inside(&tag, "hint_bar", hint, card, failures);
                check_inside(&tag, "submit_bar", submit, card, failures);
                check_inside(&tag, "attach_btn", attach, card, failures);
                check_inside(&tag, "reply_picker", reply, card, failures);
                check_inside(&tag, "model_picker", model, card, failures);
                check_inside(&tag, "primary_action_btn", action_btn, card, failures);
                check_inside(&tag, "workspace_footer", footer, pane_bounds, failures);

                let expected = if px_f(card.size.width) >= crate::theme::composer_layout::FULL {
                    crate::theme::composer_layout::SEND
                } else {
                    crate::theme::composer_layout::COMPACT_SEND
                };
                if (px_f(action_btn.size.width) - expected).abs() > EPS
                    || (px_f(action_btn.size.height) - expected).abs() > EPS
                {
                    failures.push(format!(
                        "{tag}: primary_action_btn expected {expected}x{expected}, got {:.1}x{:.1}",
                        px_f(action_btn.size.width),
                        px_f(action_btn.size.height),
                    ));
                }
                if rects_overlap(attach, reply) {
                    failures.push(format!("{tag}: attach_btn overlaps reply_picker"));
                }
                if rects_overlap(model, action_btn) {
                    failures.push(format!("{tag}: model_picker overlaps primary_action_btn"));
                }
                if rects_overlap(hint, submit) {
                    failures.push(format!("{tag}: left hint bar overlaps right action bar"));
                }
                if rects_overlap(card, footer) {
                    failures.push(format!("{tag}: composer_card overlaps workspace_footer"));
                }
            }
        }
    }
}

fn measure_room_reply_picker_popover_overflow(
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let palette = ThemePalette::for_mode(ThemeMode::Dark);
    let viewport_h = 600.0_f32;
    let viewport_w = 480.0_f32;
    for bot_count in [0usize, 3, 12, 24] {
        let mut bots = Vec::with_capacity(bot_count);
        let mut members = Vec::with_capacity(bot_count);
        for ix in 0..bot_count {
            let bot_id = format!("bot-{ix:02}");
            bots.push(BotListItemView {
                bot_id: bot_id.clone(),
                slug: format!("worker-{ix:02}"),
                execution_mode: None,
                name: format!("참여 봇 {ix:02} · 전략 및 코드 검토 담당"),
                role: "검토".to_string(),
                origin_template_id: None,
                conversation_id: None,
                project_id: None,
                avatar_seed: None,
                exec_host_id: None,
                state: "active".to_string(),
                autonomy_level: 2,
                approval_mode: None,
                write_mode: Some("workspace_write".to_string()),
                effective_write_scope: None,
                exec_tier: 2,
                policy_epoch: 1,
                soul_sha256: None,
                instructions_md: None,
                is_primary: ix == 0,
            });
            members.push(RoomMemberRef::Id(bot_id));
        }
        let room = RoomSummary {
            room_id: "room-overflow".to_string(),
            name: "대규모 봇 룸".to_string(),
            mode: "group".to_string(),
            state: "IDLE".to_string(),
            members,
            ..Default::default()
        };
        let probe: LayoutProbe = Arc::new(Mutex::new(BTreeMap::new()));
        let bots_pane = cx.new(|cx| {
            let mut pane = BotsPane::new(cx, noop_callbacks());
            pane.layout_probe = Some(Arc::clone(&probe));
            pane.set_bots(bots, None, cx);
            pane
        });
        let popover_bounds: Arc<Mutex<Option<Bounds<Pixels>>>> = Arc::new(Mutex::new(None));
        let capture = Arc::clone(&popover_bounds);
        let popover = bots_pane.update(cx, |pane, cx| {
            pane.build_room_reply_picker_popover(&room, palette, cx)
        });
        let wrapper = div()
            .w(px(viewport_w))
            .h(px(viewport_h))
            .flex()
            .items_start()
            .justify_start()
            .on_children_prepainted(move |children, _, _| {
                if let Some(b) = children.first().copied()
                    && let Ok(mut slot) = capture.lock()
                {
                    *slot = Some(b);
                }
            })
            .child(popover)
            .into_any_element();
        prepaint_sized(wrapper, viewport_w, viewport_h, window, cx);
        let measured = popover_bounds
            .lock()
            .expect("read popover bounds")
            .unwrap_or_default();
        let map = probe.lock().expect("read popover probe").clone();
        let auto_opt = map.get("room-reply-opt-auto").copied().unwrap_or_default();
        let all_opt = map.get("room-reply-opt-all").copied().unwrap_or_default();
        let members_box = map.get("room-reply-picker-members").copied();
        let pw = px_f(measured.size.width);
        let ph = px_f(measured.size.height);
        let members_h = members_box.map(|b| px_f(b.size.height)).unwrap_or(0.0);
        println!(
            "MEASURED|room_reply_picker_popover|bots={bot_count}|size={pw:.1}x{ph:.1}|auto_h={:.1}|all_h={:.1}|members_h={members_h:.1}",
            px_f(auto_opt.size.height),
            px_f(all_opt.size.height),
        );
        let tag = format!("room_reply_picker_popover(bots={bot_count})");
        if ph <= 40.0 {
            failures.push(format!("{tag}: collapsed height {ph:.1}"));
        }
        if ph > 420.0 {
            failures.push(format!(
                "{tag}: overflowed bounded height {ph:.1}px > 420.0px"
            ));
        }
        check_inside(&tag, "auto_opt", auto_opt, measured, failures);
        check_inside(&tag, "all_opt", all_opt, measured, failures);
        if rects_overlap(auto_opt, all_opt) {
            failures.push(format!("{tag}: auto_opt overlaps all_opt"));
        }
        if bot_count > 0 {
            match members_box {
                Some(members_bounds) => {
                    check_inside(&tag, "members_scroll", members_bounds, measured, failures);
                    if px_f(members_bounds.size.height) > 256.0 + EPS {
                        failures.push(format!(
                            "{tag}: members scroll height {:.1} exceeded 256px max_h",
                            px_f(members_bounds.size.height),
                        ));
                    }
                    if rects_overlap(all_opt, members_bounds) {
                        failures.push(format!("{tag}: all_opt overlaps members_scroll"));
                    }
                }
                None => failures.push(format!("{tag}: members scroll container not measured")),
            }
        }
    }
}

fn verify_reply_composer_alignment_and_draft(
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    use crate::composer::{ComposerAttachment, ComposerAttachmentKind};
    use crate::thread_pane::PickerScope;
    use std::path::PathBuf;

    for theme in [ThemeMode::Dark, ThemeMode::Light] {
        let theme_tag = match theme {
            ThemeMode::Dark => "dark",
            ThemeMode::Light => "light",
        };
        for with_attachment in [false, true] {
            let probe: LayoutProbe = Arc::new(Mutex::new(BTreeMap::new()));
            let pane = cx.new(|cx| {
                let mut tp =
                    ThreadPane::new(cx, Arc::new(|_| {}), Arc::new(|| {}), Arc::new(|| {}));
                tp.theme_mode = theme;
                tp.begin_session_load("sess-reply-check");
                tp.set_items("sess-reply-check".into(), Vec::new());
                tp.displayed_session_id = Some("sess-reply-check".into());
                tp.session_status = "idle".into();
                tp.set_model_picker_state(
                    PickerScope::Session("sess-reply-check".to_string()),
                    Some(sample_picker_providers()),
                    None,
                    false,
                    cx,
                );
                tp.composer
                    .replace_text_in_range(None, "첫 줄 답장\n둘째 줄 답장");
                if with_attachment {
                    tp.pending_attachments.push(ComposerAttachment {
                        path: PathBuf::from("/tmp/app-login.ts"),
                        name: "app-login.ts".to_string(),
                        size_bytes: 1024,
                        kind: ComposerAttachmentKind::File,
                        media_type: "text/typescript".to_string(),
                    });
                }
                tp.layout_probe = Some(Arc::clone(&probe));
                tp
            });
            prepaint_sized(pane.clone().into_any_element(), 1180.0, 840.0, window, cx);
            let map = probe.lock().expect("thread composer probe").clone();
            let input_b = map
                .get("thread-composer-input")
                .copied()
                .unwrap_or_default();
            let hints_b = map
                .get("thread-composer-hints")
                .copied()
                .unwrap_or_default();
            let card_b = map.get("thread-composer-card").copied().unwrap_or_default();
            let actions_b = map
                .get("thread-composer-actions")
                .copied()
                .unwrap_or_default();
            let send_b = map.get("thread-send-btn").copied().unwrap_or_default();
            let tag = format!("reply_composer({theme_tag}, att={with_attachment})");
            let left_diff = px_f(input_b.left() - hints_b.left());
            println!(
                "GPUI_MEASURE|1440-{theme_tag}-reply-att={with_attachment}|card=({:.2},{:.2},{:.2},{:.2})|input_x={:.2}|hints_x={:.2}|left_diff={:.2}|actions_h={:.2}|send_h={:.2}",
                px_f(card_b.origin.x),
                px_f(card_b.origin.y),
                px_f(card_b.size.width),
                px_f(card_b.size.height),
                px_f(input_b.origin.x),
                px_f(hints_b.origin.x),
                left_diff,
                px_f(actions_b.size.height),
                px_f(send_b.size.height),
            );
            check_inside(&tag, "input", input_b, card_b, failures);
            check_inside(&tag, "hints", hints_b, card_b, failures);
            check_inside(&tag, "actions", actions_b, card_b, failures);
            check_inside(&tag, "send", send_b, actions_b, failures);
            for (name, actual, expected) in [
                (
                    "toolbar left inset",
                    px_f(hints_b.left() - card_b.left()),
                    composer_layout::INSET,
                ),
                (
                    "toolbar right inset",
                    px_f(card_b.right() - actions_b.right()),
                    composer_layout::INSET,
                ),
                ("text inset", left_diff, composer_layout::TEXT_INSET),
                (
                    "input right inset",
                    px_f(card_b.right() - input_b.right()),
                    composer_layout::FIELD_INSET,
                ),
                ("send width", px_f(send_b.size.width), composer_layout::SEND),
                (
                    "send height",
                    px_f(send_b.size.height),
                    composer_layout::SEND,
                ),
            ] {
                if (actual - expected).abs() > EPS {
                    failures.push(format!("{tag}: {name} {actual:.1} != {expected:.1}"));
                }
            }
            if rects_overlap(hints_b, actions_b)
                || rects_overlap(input_b, hints_b)
                || rects_overlap(input_b, actions_b)
            {
                failures.push(format!("{tag}: input or toolbar controls overlap"));
            }
            if pane.read(cx).composer.text() != "첫 줄 답장\n둘째 줄 답장" {
                failures.push(format!("{tag}: draft text was not preserved"));
            }
        }
    }
}

fn verify_folded_context_controls_wide_and_narrow(
    window: &mut Window,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    use crate::thread_pane::PickerScope;

    let usage_cases: [(&str, desk_protocol::SessionContextUsageSummary, bool); 4] = [
        (
            "unknown",
            desk_protocol::SessionContextUsageSummary {
                usage_status: "unknown".to_string(),
                used_tokens: None,
                ..Default::default()
            },
            false,
        ),
        (
            "zero",
            desk_protocol::SessionContextUsageSummary {
                usage_status: "observed".to_string(),
                used_tokens: Some(0),
                ..Default::default()
            },
            false,
        ),
        (
            "measured",
            desk_protocol::SessionContextUsageSummary {
                usage_status: "observed".to_string(),
                used_tokens: Some(12_000),
                ..Default::default()
            },
            false,
        ),
        (
            "stale",
            desk_protocol::SessionContextUsageSummary {
                usage_status: "observed".to_string(),
                used_tokens: Some(12_000),
                ..Default::default()
            },
            true,
        ),
    ];

    for theme in [ThemeMode::Dark, ThemeMode::Light] {
        for (width, height) in [(1440.0_f32, 900.0_f32), (400.0_f32, 840.0_f32)] {
            let probe: LayoutProbe = Arc::new(Mutex::new(BTreeMap::new()));
            let pane = cx.new(|cx| {
                let mut tp =
                    ThreadPane::new(cx, Arc::new(|_| {}), Arc::new(|| {}), Arc::new(|| {}));
                tp.theme_mode = theme;
                tp.begin_session_load("sess-folded-context");
                tp.set_items("sess-folded-context".into(), Vec::new());
                tp.displayed_session_id = Some("sess-folded-context".into());
                tp.session_status = "idle".into();
                tp.set_model_picker_state(
                    PickerScope::Session("sess-folded-context".to_string()),
                    Some(sample_picker_providers()),
                    None,
                    false,
                    cx,
                );
                tp.layout_probe = Some(Arc::clone(&probe));
                tp
            });
            let paint_thread = |window: &mut Window, cx: &mut App| {
                probe.lock().expect("clear thread probe").clear();
                prepaint_sized(pane.clone().into_any_element(), width, height, window, cx);
                probe.lock().expect("read thread probe").clone()
            };

            let _ = paint_thread(window, cx);
            let base_map = paint_thread(window, cx);
            let base_card = base_map
                .get("thread-composer-card")
                .copied()
                .unwrap_or_default();
            let base_actions = base_map
                .get("thread-composer-actions")
                .copied()
                .unwrap_or_default();
            let base_tag = format!("thread_folded_context/{theme:?}/none@{width:.0}");
            check_inside(&base_tag, "actions", base_actions, base_card, failures);

            pane.update(cx, |tp, cx| tp.activate_composer_tools(true, cx));
            let empty_toggle_map = paint_thread(window, cx);
            let empty_toggle_card = empty_toggle_map
                .get("thread-composer-card")
                .copied()
                .unwrap_or_default();
            if (px_f(empty_toggle_card.size.height) - px_f(base_card.size.height)).abs() > EPS {
                failures.push(format!(
                    "{base_tag}: empty context must not add a tray row (base={:.1}, toggled={:.1})",
                    px_f(base_card.size.height),
                    px_f(empty_toggle_card.size.height),
                ));
            }
            pane.update(cx, |tp, cx| tp.activate_composer_tools(true, cx));

            for (case_name, summary, stale) in &usage_cases {
                let tag = format!("thread_folded_context/{theme:?}/{case_name}@{width:.0}");
                pane.update(cx, |tp, cx| {
                    tp.new_task_draft = false;
                    tp.set_session_context_usage(
                        summary.used_tokens.and_then(|v| u64::try_from(v).ok()),
                        Some(summary.clone()),
                        *stale,
                        cx,
                    );
                });
                let _ = paint_thread(window, cx);
                let closed_map = paint_thread(window, cx);
                let closed_card = closed_map
                    .get("thread-composer-card")
                    .copied()
                    .unwrap_or_default();
                let closed_hints = closed_map
                    .get("thread-composer-hints")
                    .copied()
                    .unwrap_or_default();
                let closed_actions = closed_map
                    .get("thread-composer-actions")
                    .copied()
                    .unwrap_or_default();
                let closed_send = closed_map
                    .get("thread-send-btn")
                    .copied()
                    .unwrap_or_default();
                check_inside(&tag, "hints", closed_hints, closed_card, failures);
                check_inside(&tag, "actions", closed_actions, closed_card, failures);
                check_inside(&tag, "send", closed_send, closed_card, failures);
                if rects_overlap(closed_hints, closed_actions) {
                    failures.push(format!("{tag}: hints overlap actions"));
                }
                if (px_f(closed_actions.size.width) - px_f(base_actions.size.width)).abs() > EPS {
                    failures.push(format!(
                        "{tag}: main action row width changed with context present (base={:.1}, got={:.1})",
                        px_f(base_actions.size.width),
                        px_f(closed_actions.size.width),
                    ));
                }
                if (px_f(closed_card.size.height) - px_f(base_card.size.height)).abs() > EPS {
                    failures.push(format!(
                        "{tag}: collapsed card height changed with folded context (base={:.1}, got={:.1})",
                        px_f(base_card.size.height),
                        px_f(closed_card.size.height),
                    ));
                }

                pane.update(cx, |tp, cx| tp.activate_composer_tools(true, cx));
                let open_map = paint_thread(window, cx);
                let open_card = open_map
                    .get("thread-composer-card")
                    .copied()
                    .unwrap_or_default();
                let open_actions = open_map
                    .get("thread-composer-actions")
                    .copied()
                    .unwrap_or_default();
                if px_f(open_card.size.height) <= px_f(closed_card.size.height) + EPS {
                    failures.push(format!(
                        "{tag}: folded tools tray did not open (closed={:.1}, open={:.1})",
                        px_f(closed_card.size.height),
                        px_f(open_card.size.height),
                    ));
                }
                if (px_f(open_actions.size.width) - px_f(base_actions.size.width)).abs() > EPS {
                    failures.push(format!(
                        "{tag}: open tray changed main action row width (base={:.1}, got={:.1})",
                        px_f(base_actions.size.width),
                        px_f(open_actions.size.width),
                    ));
                }

                pane.update(cx, |tp, cx| tp.activate_composer_tools(true, cx));
                let reopened_closed_map = paint_thread(window, cx);
                let reopened_closed_card = reopened_closed_map
                    .get("thread-composer-card")
                    .copied()
                    .unwrap_or_default();
                if (px_f(reopened_closed_card.size.height) - px_f(closed_card.size.height)).abs()
                    > EPS
                {
                    failures.push(format!(
                        "{tag}: closing tools tray did not restore card height (closed={:.1}, after={:.1})",
                        px_f(closed_card.size.height),
                        px_f(reopened_closed_card.size.height),
                    ));
                }
            }

            let home_tag = format!("thread_folded_context/{theme:?}/home_draft@{width:.0}");
            pane.update(cx, |tp, cx| {
                tp.new_task_draft = true;
                cx.notify();
            });
            let _ = paint_thread(window, cx);
            let home_map = paint_thread(window, cx);
            let home_card = home_map
                .get("thread-composer-card")
                .copied()
                .unwrap_or_default();
            let home_actions = home_map
                .get("thread-composer-actions")
                .copied()
                .unwrap_or_default();
            if (px_f(home_actions.size.width) - px_f(base_actions.size.width)).abs() > EPS {
                failures.push(format!(
                    "{home_tag}: home draft main action row width changed (base={:.1}, got={:.1})",
                    px_f(base_actions.size.width),
                    px_f(home_actions.size.width),
                ));
            }
            pane.update(cx, |tp, cx| tp.activate_composer_tools(true, cx));
            let home_toggled_map = paint_thread(window, cx);
            let home_toggled_card = home_toggled_map
                .get("thread-composer-card")
                .copied()
                .unwrap_or_default();
            if (px_f(home_toggled_card.size.height) - px_f(home_card.size.height)).abs() > EPS {
                failures.push(format!(
                    "{home_tag}: home draft must not open an empty context tray (base={:.1}, toggled={:.1})",
                    px_f(home_card.size.height),
                    px_f(home_toggled_card.size.height),
                ));
            }
            pane.update(cx, |tp, cx| tp.activate_composer_tools(true, cx));
        }

        for (width, height) in [(1440.0_f32, 820.0_f32), (400.0_f32, 820.0_f32)] {
            let probe: LayoutProbe = Arc::new(Mutex::new(BTreeMap::new()));
            let bots_pane = cx.new(|cx| {
                let mut pane = BotsPane::new(cx, noop_callbacks());
                pane.set_theme(theme, cx);
                pane.layout_probe = Some(Arc::clone(&probe));
                let bot = BotListItemView {
                    bot_id: "bot-folded-ctx".to_string(),
                    slug: "bot-folded-ctx".to_string(),
                    execution_mode: None,
                    name: "컨텍스트 접힘 검증 봇".to_string(),
                    role: "검증".to_string(),
                    origin_template_id: None,
                    conversation_id: None,
                    project_id: None,
                    avatar_seed: None,
                    exec_host_id: None,
                    state: "active".to_string(),
                    autonomy_level: 1,
                    approval_mode: None,
                    write_mode: Some("workspace_write".to_string()),
                    effective_write_scope: None,
                    exec_tier: 1,
                    policy_epoch: 1,
                    soul_sha256: None,
                    instructions_md: None,
                    is_primary: true,
                };
                pane.set_bots(vec![bot], Some("bot-folded-ctx".to_string()), cx);
                pane.set_picker_providers(sample_picker_providers(), cx);
                pane
            });
            let paint_bot = |window: &mut Window, cx: &mut App| {
                probe.lock().expect("clear bot probe").clear();
                prepaint_sized(
                    div()
                        .w(px(width))
                        .h(px(height))
                        .child(bots_pane.clone())
                        .into_any_element(),
                    width,
                    height,
                    window,
                    cx,
                );
                probe.lock().expect("read bot probe").clone()
            };

            let _ = paint_bot(window, cx);
            let base_map = paint_bot(window, cx);
            let base_actions = base_map
                .get("bots-composer-actions")
                .copied()
                .unwrap_or_default();

            bots_pane.update(cx, |pane, cx| {
                pane.apply_usage_result_for_conversation(
                    "bot:bot-folded-ctx",
                    None,
                    Some(desk_protocol::UsageSessionSummary {
                        session_id: "bot:bot-folded-ctx".to_string(),
                        context_usage: Some(desk_protocol::SessionContextUsageSummary {
                            usage_status: "observed".to_string(),
                            used_tokens: Some(8_400),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                    cx,
                );
            });

            if let Ok(mut slot) = bots_pane.read(cx).context_toggle_bounds.lock() {
                *slot = None;
            }
            let _ = paint_bot(window, cx);
            let closed_map = paint_bot(window, cx);
            let tag = format!("bot_folded_context/{theme:?}@{width:.0}");
            let closed_card = closed_map
                .get("bots-composer-card")
                .copied()
                .unwrap_or_default();
            let closed_hints = closed_map
                .get("bots-composer-hints")
                .copied()
                .unwrap_or_default();
            let closed_actions = closed_map
                .get("bots-composer-actions")
                .copied()
                .unwrap_or_default();
            check_inside(&tag, "hints", closed_hints, closed_card, failures);
            check_inside(&tag, "actions", closed_actions, closed_card, failures);
            if rects_overlap(closed_hints, closed_actions) {
                failures.push(format!("{tag}: hints overlap actions"));
            }
            if bots_pane
                .read(cx)
                .context_toggle_bounds
                .lock()
                .expect("closed bot context bounds")
                .is_some()
            {
                failures.push(format!(
                    "{tag}: context control must stay folded while tray is closed"
                ));
            }
            if (px_f(closed_actions.size.width) - px_f(base_actions.size.width)).abs() > EPS {
                failures.push(format!(
                    "{tag}: main action row width changed with context present (base={:.1}, got={:.1})",
                    px_f(base_actions.size.width),
                    px_f(closed_actions.size.width),
                ));
            }

            bots_pane.update(cx, |pane, cx| pane.activate_composer_tools(true, cx));
            let open_map = paint_bot(window, cx);
            let open_card = open_map
                .get("bots-composer-card")
                .copied()
                .unwrap_or_default();
            let open_actions = open_map
                .get("bots-composer-actions")
                .copied()
                .unwrap_or_default();
            match bots_pane
                .read(cx)
                .context_toggle_bounds
                .lock()
                .expect("open bot context bounds")
                .as_ref()
                .copied()
            {
                Some(usage) => {
                    check_inside(&tag, "context", usage, open_card, failures);
                    if px_f(usage.bottom()) > px_f(open_actions.top()) + EPS {
                        failures.push(format!(
                            "{tag}: folded context control must stay above main action row"
                        ));
                    }
                }
                None => {
                    failures.push(format!(
                        "{tag}: context control missing when folded tools tray is open"
                    ));
                }
            }
            if (px_f(open_actions.size.width) - px_f(base_actions.size.width)).abs() > EPS {
                failures.push(format!(
                    "{tag}: open tray changed main action row width (base={:.1}, got={:.1})",
                    px_f(base_actions.size.width),
                    px_f(open_actions.size.width),
                ));
            }

            bots_pane.update(cx, |pane, cx| pane.activate_composer_tools(true, cx));
            if let Ok(mut slot) = bots_pane.read(cx).context_toggle_bounds.lock() {
                *slot = None;
            }
            let _ = paint_bot(window, cx);
            if bots_pane
                .read(cx)
                .context_toggle_bounds
                .lock()
                .expect("reclosed bot context bounds")
                .is_some()
            {
                failures.push(format!(
                    "{tag}: context control remained painted after closing tools tray"
                ));
            }
        }
    }
}

struct RoomComposerAuditRoot;

impl Render for RoomComposerAuditRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        canvas(
            move |_, window, cx| {
                let mut failures = Vec::new();
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    measure_room_composer_matrix(window, cx, &mut failures);
                    verify_coretext_wrapped_drag_selection(window, &mut failures);
                    verify_stop_unification_callbacks(cx, &mut failures);
                    measure_running_room_composer_stop_and_send_matrix(window, cx, &mut failures);
                    measure_room_reply_picker_popover_overflow(window, cx, &mut failures);
                    verify_reply_composer_alignment_and_draft(window, cx, &mut failures);
                    verify_folded_context_controls_wide_and_narrow(window, cx, &mut failures);
                }));
                if outcome.is_err() {
                    eprintln!("FAIL: panic during room_composer_layout measurement");
                    std::process::exit(1);
                }
                if !failures.is_empty() {
                    for f in &failures {
                        eprintln!("FAIL: {f}");
                    }
                    std::process::exit(1);
                }
                println!(
                    "room_composer_layout: all CoreText+Taffy cases passed (0 overlap, 0 clipping)"
                );
                std::process::exit(0);
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

pub fn run() {
    Application::new().run(move |cx: &mut App| {
        let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1440.0), px(900.0)));
        if let Err(err) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            |_, cx| cx.new(|_| RoomComposerAuditRoot),
        ) {
            eprintln!("FAIL: failed to open hidden layout window: {err}");
            std::process::exit(1);
        }
    });
}
