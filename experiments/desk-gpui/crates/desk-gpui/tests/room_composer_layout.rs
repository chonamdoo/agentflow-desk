#![forbid(unsafe_code)]

#[path = "../src/banners.rs"]
mod banners;
#[path = "../src/bot_avatars.rs"]
mod bot_avatars;
#[path = "../src/bots_pane.rs"]
mod bots_pane;
#[path = "../src/channels_ops_view.rs"]
mod channels_ops_view;
#[path = "../src/cli.rs"]
mod cli;
#[path = "../src/composer.rs"]
mod composer;
#[path = "../src/connections_pane.rs"]
mod connections_pane;
#[path = "../src/genui_view.rs"]
mod genui_view;
#[path = "../src/icons.rs"]
mod icons;
#[path = "../src/ime.rs"]
mod ime;
#[path = "../src/inbox_pane.rs"]
mod inbox_pane;
#[path = "../src/media_preview.rs"]
mod media_preview;
#[path = "../src/model_picker.rs"]
mod model_picker;
#[path = "../src/features"]
mod features {
    pub mod qa;
    pub mod workflows {
        pub mod workflow_progress;
    }
}
#[path = "../src/remote_attach.rs"]
mod remote_attach;
#[path = "../src/selectable_text.rs"]
mod selectable_text;
#[path = "../src/surface_state.rs"]
mod surface_state;
#[path = "../src/task_pane.rs"]
mod task_pane;
#[path = "../src/theme.rs"]
mod theme;
#[path = "../src/thread_pane.rs"]
mod thread_pane;
#[path = "../src/ui_components.rs"]
mod ui_components;
#[path = "../src/working_card.rs"]
mod working_card;

mod backend {
    #[derive(Debug, Clone)]
    pub enum BackendMsg {
        RemoteTunnelExited { reason: String },
    }

    #[derive(Debug, Default)]
    pub struct BotChatSettings {
        pub execution_mode: Option<String>,
        pub instructions_md: Option<String>,
    }

    pub fn is_allowed_local_browser_url(raw: &str) -> bool {
        let trimmed = raw.trim();
        !trimmed.is_empty()
            && (trimmed.starts_with("http://127.0.0.1:")
                || trimmed.starts_with("http://localhost:"))
    }
}

mod add_bot_modal {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct PickerBotRunEntry {
        pub title: String,
        pub state_label: String,
        pub running: bool,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct PickerBotMessageEntry {
        pub preview: String,
        pub timestamp_label: String,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct PickerBotEntry {
        pub bot_id: String,
        pub slug: String,
        pub name: String,
        pub role: String,
        pub avatar_seed: Option<String>,
        pub origin_template_id: Option<String>,
        pub state: String,
        pub autonomy_level: u8,
        pub exec_host_id: Option<String>,
        pub provider_badge: Option<String>,
        pub active_runs: Vec<PickerBotRunEntry>,
        pub last_message: Option<PickerBotMessageEntry>,
    }

    pub fn resolve_latest_template_instructions(
        _slug: &str,
        _origin_template_id: Option<&str>,
        _display_name: &str,
    ) -> Option<&'static str> {
        None
    }

    pub fn is_legacy_or_empty_bot_instructions(_current: Option<&str>) -> bool {
        false
    }
}

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex};

use desk_protocol::{RoomDetail, RoomMemberRef, RoomMessage, RoomReplyTarget, RoomSummary};
use gpui::{
    AnyElement, App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement,
    ParentElement, Pixels, Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point,
    px, size,
};

use crate::bots_pane::{BotListItemView, BotsPane, BotsPaneCallbacks, LayoutProbe};
use crate::composer::{
    ComposerBuffer, ComposerDragState, build_composer_text_runs, compute_wrapped_caret,
    hit_test_wrapped_lines,
};
use crate::model_picker::{PickerModelOption, PickerProvider};
use crate::theme::{ThemeMode, ThemePalette};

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

fn measure_room_composer_matrix(window: &mut Window, cx: &mut App, failures: &mut Vec<String>) {
    let widths = [1440.0_f32, 900.0_f32, 480.0_f32, 360.0_f32];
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
                    avatar_seed: None,
                    state: "active".to_string(),
                    autonomy_level: 2,
                    approval_mode: None,
                    write_mode: Some("workspace_write".to_string()),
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
                    avatar_seed: None,
                    state: "active".to_string(),
                    autonomy_level: 1,
                    approval_mode: None,
                    write_mode: Some("workspace_write".to_string()),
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
                pane
            });

            for (mode_name, target) in &target_modes {
                probe.lock().expect("clear").clear();
                bots_pane.update(cx, |pane, cx| {
                    pane.set_room_reply_target("room-ux-p2", target.clone(), cx);
                });
                prepaint_sized(
                    div()
                        .w(px(width))
                        .h(px(pane_h))
                        .child(bots_pane.clone())
                        .into_any_element(),
                    width,
                    pane_h,
                    window,
                    cx,
                );
                let map = probe.lock().expect("read probe").clone();
                let pane_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(width), px(pane_h)));
                let tag = format!("room_composer/{theme:?}/{mode_name}@{width:.0}");

                let card = map.get("bots-room-composer-card").copied().unwrap_or_default();
                let attach = map.get("bots-room-attach-btn").copied().unwrap_or_default();
                let reply = map.get("bots-room-reply-picker").copied().unwrap_or_default();
                let model = map.get("bots-room-model-picker").copied().unwrap_or_default();
                let send = map.get("bots-room-send-btn").copied().unwrap_or_default();
                let hint = map.get("bots-room-hint").copied().unwrap_or_default();
                let submit = map.get("bots-room-submit").copied().unwrap_or_default();
                let footer = map
                    .get("bots-room-workspace-footer")
                    .copied()
                    .unwrap_or_default();
                let msg_card = map.get("bots-room-msg-card").copied().unwrap_or_default();
                let msg_dur = map.get("bots-room-msg-duration").copied().unwrap_or_default();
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
    let sample = "한글 텍스트 드래그 복사 테스트입니다.\n두 번째 줄 AgentFlow wrapped selection check";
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
    println!("MEASURED|coretext_drag|lines={}|korean_drag_ok=true|double_click_cut_ok=true", lines.len());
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
                println!("room_composer_layout: all 24 CoreText+Taffy cases passed (0 overlap, 0 clipping)");
                std::process::exit(0);
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

fn main() {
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
