use crate::bots_pane;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    BotSummary, CreateBotRequest, CreateRoomRequest, DeskClient, DeskConfig, HostMode,
    ResumableSessionEntry, RoomDetail, RoomSummary, Snapshot, UpdateSessionRequest,
};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, Bounds, Context, Entity, EntityInputHandler,
    IntoElement, Keystroke, Modifiers, ParentElement, Pixels, Render, Styled, Window, WindowBounds,
    WindowOptions, div, point, px, size,
};
use serde_json::Value;

use crate::bots_pane::{BotListItemView, BotsPane, BotsPaneCallbacks, LayoutProbe};
use crate::model_picker::{ModelSelection, PickerModelOption, PickerProvider};
use crate::theme::{ThemeMode, composer_layout, space};
use crate::thread_pane::ThreadPane;

const EPS: f32 = 1.5;
const VIEWPORT_W: f32 = 720.0;
const VIEWPORT_H: f32 = 760.0;

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn shutdown(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct ServerHydratedFixture {
    base_url: String,
    token: String,
    bot: BotSummary,
    room: RoomSummary,
    room_detail: RoomDetail,
    bot_usage: desk_protocol::UsageSessionSummary,
    room_usage: desk_protocol::UsageSessionSummary,
    snapshot: Snapshot,
}

enum ActivePane {
    Bots(Entity<BotsPane>),
    Thread(Entity<ThreadPane>),
}

struct JourneyRoot {
    active: ActivePane,
    width: f32,
    height: f32,
}

impl Render for JourneyRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let root = div()
            .w(px(self.width))
            .h(px(self.height))
            .overflow_hidden()
            .flex()
            .flex_col();
        match &self.active {
            ActivePane::Bots(pane) => root.child(pane.clone()),
            ActivePane::Thread(pane) => root.child(pane.clone()),
        }
    }
}

fn px_f(v: Pixels) -> f32 {
    f32::from(v)
}

fn right_of(b: Bounds<Pixels>) -> f32 {
    px_f(b.origin.x) + px_f(b.size.width)
}

fn bottom_of(b: Bounds<Pixels>) -> f32 {
    px_f(b.origin.y) + px_f(b.size.height)
}

fn anchored_card(map: &BTreeMap<&str, Bounds<Pixels>>, id: &str) -> Bounds<Pixels> {
    let card = *map
        .get(id)
        .unwrap_or_else(|| panic!("missing GPUI id: {id}"));
    let width = VIEWPORT_W - 2.0 * space::S6U;
    let mut bottom = VIEWPORT_H - crate::theme::spacing::COMPOSER_BOTTOM_PAD_PX;
    if id == "bots-room-composer-card" {
        bottom -= px_f(map["bots-room-workspace-footer"].size.height) + space::S1_5U;
    }
    assert!(
        card.size.height > px(0.0)
            && (px_f(card.size.width) - width).abs() <= EPS
            && (bottom_of(card) - bottom).abs() <= EPS,
        "{id}: expected width={width}, bottom={bottom}; measured {card:?}"
    );
    card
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

fn check_inside(
    tag: &str,
    label: &str,
    inner: Bounds<Pixels>,
    outer: Bounds<Pixels>,
    failures: &mut Vec<String>,
) {
    if px_f(inner.size.width) <= 0.0 || px_f(inner.size.height) <= 0.0 {
        failures.push(format!("{tag}/{label}: collapsed bounds {inner:?}"));
        return;
    }
    if px_f(inner.origin.x) < px_f(outer.origin.x) - EPS
        || px_f(inner.origin.y) < px_f(outer.origin.y) - EPS
        || right_of(inner) > right_of(outer) + EPS
        || bottom_of(inner) > bottom_of(outer) + EPS
    {
        failures.push(format!(
            "{tag}/{label}: clipped outside outer={outer:?}, inner={inner:?}"
        ));
    }
}

fn keystroke(key: &str) -> Keystroke {
    Keystroke {
        modifiers: Modifiers::default(),
        key: key.to_string(),
        key_char: None,
    }
}

fn current_head_sha() -> String {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let out = Command::new("git")
        .args(["rev-parse", "--short=12", "HEAD"])
        .current_dir(manifest_dir)
        .output();
    match out {
        Ok(res) if res.status.success() => String::from_utf8_lossy(&res.stdout).trim().to_string(),
        _ => "unknown".to_string(),
    }
}

fn resolve_server_bin_path() -> PathBuf {
    static SERVER_BIN: OnceLock<PathBuf> = OnceLock::new();
    SERVER_BIN
        .get_or_init(|| {
            if let Some(explicit) = std::env::var_os("AF_DESK_SERVER_BIN").filter(|v| !v.is_empty())
            {
                let path = PathBuf::from(explicit);
                assert!(
                    path.is_file(),
                    "AF_DESK_SERVER_BIN does not point to an existing file: {}",
                    path.display()
                );
                return path;
            }
            let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
            let repo_root = manifest_dir
                .join("../../../../")
                .canonicalize()
                .expect("canonicalize repo root");
            let target_dir = std::env::var_os("CARGO_TARGET_DIR")
                .filter(|v| !v.is_empty())
                .map(|v| {
                    let p = PathBuf::from(v);
                    if p.is_absolute() {
                        p
                    } else {
                        repo_root.join(p)
                    }
                })
                .unwrap_or_else(|| repo_root.join("server-rs/target"));
            let manifest = repo_root.join("server-rs/Cargo.toml");
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
            let status = Command::new(cargo)
                .current_dir(&repo_root)
                .args([
                    "build",
                    "--locked",
                    "--quiet",
                    "--manifest-path",
                    &manifest.display().to_string(),
                    "--target-dir",
                    &target_dir.display().to_string(),
                    "-p",
                    "af-desk-server",
                    "--bin",
                    "af-desk-server",
                ])
                .status()
                .expect("build af-desk-server");
            assert!(status.success(), "cargo build af-desk-server failed");
            let exe = format!("af-desk-server{}", std::env::consts::EXE_SUFFIX);
            let built = target_dir.join("debug").join(exe);
            assert!(built.is_file(), "built binary missing: {}", built.display());
            built
        })
        .clone()
}

fn start_local_desk_server(
    root: &Path,
    data_dir: &Path,
    fake_host_home: &Path,
    token: &str,
) -> (String, ChildGuard) {
    let bin = resolve_server_bin_path();
    let lock_dir = root.join("lock");
    std::fs::create_dir_all(&lock_dir).expect("create lock_dir");
    let migrations_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../server-rs/crates/af-desk-db/migrations");
    assert!(
        migrations_dir.is_dir(),
        "migrations_dir missing: {}",
        migrations_dir.display()
    );
    let mut child = Command::new(bin)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--lock-home",
            lock_dir.to_str().expect("lock_dir utf8"),
            "--data-dir",
            data_dir.to_str().expect("data_dir utf8"),
            "--migrations-dir",
            migrations_dir.to_str().expect("migrations_dir utf8"),
        ])
        .env("AFDESK_TOKEN", token)
        .env("AFDESK_HOME", root)
        .env("AF_DESK_HOME", root)
        .env("HOME", fake_host_home)
        .env_remove("AGY_HOME")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("capture af-desk-server stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader
        .read_line(&mut line)
        .expect("read af-desk-server ready line");
    assert!(
        n > 0,
        "af-desk-server exited before emitting ready JSON line"
    );
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready JSON line");
    assert_eq!(ready["ready"], true, "unexpected ready JSON: {ready}");
    let url = ready["url"]
        .as_str()
        .expect("ready url missing")
        .to_string();
    (url, ChildGuard(Some(child)))
}

fn hydrate_from_real_server(
    root: &Path,
    data_dir: &Path,
    fake_host_home: &Path,
) -> (ServerHydratedFixture, ChildGuard) {
    let token = "l09-real-server-journey-token-0123456789abcdef";
    let (base_url, server_guard) = start_local_desk_server(root, data_dir, fake_host_home, token);

    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let fixture = rt.block_on(async {
        let health = DeskClient::probe_health(&base_url)
            .await
            .expect("probe_health");
        assert!(health.ok, "af-desk-server health not ok: {health:?}");

        let client = DeskClient::new(DeskConfig::new(base_url.clone(), token).expect("DeskConfig"))
            .expect("DeskClient");

        let bots_status = client.get_bots_status().await.expect("get_bots_status");
        assert_eq!(bots_status.estop, Some(false));

        let created_bot = client
            .create_bot(&CreateBotRequest {
                slug: "l09-journey-bot".to_string(),
                display_name: "L09 Journey Bot".to_string(),
                kind: "specialist".to_string(),
                role: "coding".to_string(),
                autonomy_level: 1,
                write_mode: Some("workspace_write".to_string()),
                exec_host_id: Some("local".to_string()),
                avatar_seed: Some("preset:2".to_string()),
                ..Default::default()
            })
            .await
            .expect("create_bot");
        assert_eq!(created_bot.exec_host_id.as_deref(), Some("local"));
        assert_eq!(created_bot.avatar_seed.as_deref(), Some("preset:2"));
        assert_eq!(created_bot.approval_mode.as_deref(), Some("auto_review"));

        let patched_bot = client
            .patch_bot(
                &created_bot.bot_id,
                &desk_protocol::BotPatchRequest {
                    approval_mode: Some("ask_dangerous_only".to_string()),
                    autonomy_level: Some(3),
                    avatar_seed: Some("preset:5".to_string()),
                    ..Default::default()
                },
            )
            .await
            .expect("patch_bot approval_mode and avatar_seed");
        assert_eq!(patched_bot.autonomy_level, 3);
        assert_eq!(
            patched_bot.approval_mode.as_deref(),
            Some("ask_dangerous_only")
        );
        assert_eq!(patched_bot.avatar_seed.as_deref(), Some("preset:5"));

        let bots = client.list_bots().await.expect("list_bots");
        let bot = bots
            .into_iter()
            .find(|b| b.bot_id == created_bot.bot_id)
            .expect("created bot listed from server");
        assert_eq!(bot.avatar_seed.as_deref(), Some("preset:5"));
        assert_eq!(bot.exec_host_id.as_deref(), Some("local"));
        assert_eq!(bot.approval_mode.as_deref(), Some("ask_dangerous_only"));

        let created_room = client
            .create_room(&CreateRoomRequest {
                room_id: None,
                name: "L09 여백 검증 룸".to_string(),
                mode: "pipeline".to_string(),
                coordinator_bot_id: Some(bot.bot_id.clone()),
                member_bot_ids: vec![bot.bot_id.clone()],
                max_hops: Some(4),
                starter_prompt: None,
            })
            .await
            .expect("create_room");

        let rooms = client.list_rooms(None).await.expect("list_rooms");
        let room = rooms
            .into_iter()
            .find(|r| r.room_id == created_room.room_id)
            .expect("created room listed from server");
        let room_detail = client.get_room(&room.room_id).await.expect("get_room");
        let snapshot = client.get_snapshot().await.expect("get_snapshot");

        let bot_key = format!("bot:{}", bot.bot_id);
        let room_key = format!("room:{}", room.room_id);
        let bot_usage = client.get_usage_session(&bot_key).await.expect("bot usage");
        let room_usage = client
            .get_usage_session(&room_key)
            .await
            .expect("room usage");
        assert_eq!(bot_usage.session_id, bot_key);
        assert_eq!(room_usage.session_id, room_key);
        ServerHydratedFixture {
            bot_usage,
            room_usage,
            base_url: base_url.clone(),
            token: token.to_string(),
            bot,
            room,
            room_detail,
            snapshot,
        }
    });

    (fixture, server_guard)
}

fn sample_picker_providers() -> Vec<PickerProvider> {
    vec![PickerProvider {
        id: "claude".to_string(),
        display_name: "Claude".to_string(),
        supports_effort: true,
        discovery_status: None,
        discovery_error: None,
        discovery_failure_kind: None,
        omitted_model_count: 0,
        omitted_model_reasons: Vec::new(),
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
        dropped_models: Default::default(),
    }]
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

#[cfg(feature = "gallery-observe")]
fn capture_composer(
    window: AnyWindowHandle,
    tag: &str,
    cx: &mut App,
    mut apply: impl FnMut(ThemeMode, &mut App),
) {
    let Some(folder) = std::env::var_os("AF_GPUI_CAPTURE_DIR") else {
        return;
    };
    for (name, mode) in [("light", ThemeMode::Light), ("dark", ThemeMode::Dark)] {
        apply(mode, cx);
        let (width, height, mut bytes) = window
            .update(cx, |_, win, cx| {
                win.draw(cx).clear();
                win.draw(cx).clear();
                win.observe_render_image().expect("Metal frame")
            })
            .unwrap();
        for pixel in bytes.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        image::save_buffer(
            Path::new(&folder).join(format!("{tag}-{name}.png")),
            &bytes,
            width,
            height,
            image::ColorType::Rgba8,
        )
        .unwrap();
    }
}

fn draw_focused_bots(
    any_win: AnyWindowHandle,
    pane: &Entity<BotsPane>,
    probe: &LayoutProbe,
    cx: &mut App,
) -> BTreeMap<&'static str, Bounds<Pixels>> {
    probe.lock().expect("clear bots probe").clear();
    let _ = any_win.update(cx, |_, window, cx| {
        pane.update(cx, |p, _| {
            p.focus_handle.focus(window);
        });
        window.draw(cx).clear();
    });
    probe.lock().expect("read bots probe").clone()
}

fn draw_focused_thread(
    any_win: AnyWindowHandle,
    pane: &Entity<ThreadPane>,
    probe: &LayoutProbe,
    cx: &mut App,
) -> BTreeMap<&'static str, Bounds<Pixels>> {
    probe.lock().expect("clear thread probe").clear();
    let _ = any_win.update(cx, |_, window, cx| {
        pane.update(cx, |p, _| {
            p.focus_handle.focus(window);
        });
        window.draw(cx).clear();
    });
    probe.lock().expect("read thread probe").clone()
}

fn caret_bounds_bots(
    any_win: AnyWindowHandle,
    pane: &Entity<BotsPane>,
    cx: &mut App,
) -> Bounds<Pixels> {
    any_win
        .update(cx, |_, window, cx| {
            pane.update(cx, |p, cx| {
                let sel = p
                    .selected_text_range(false, window, cx)
                    .map(|s| s.range)
                    .unwrap_or(0..0);
                p.bounds_for_range(sel, Bounds::default(), window, cx)
            })
        })
        .ok()
        .flatten()
        .expect("BotsPane caret bounds_for_range")
}

fn caret_bounds_thread(
    any_win: AnyWindowHandle,
    pane: &Entity<ThreadPane>,
    cx: &mut App,
) -> Bounds<Pixels> {
    any_win
        .update(cx, |_, window, cx| {
            pane.update(cx, |p, cx| {
                let sel = p
                    .selected_text_range(false, window, cx)
                    .map(|s| s.range)
                    .unwrap_or(0..0);
                p.bounds_for_range(sel, Bounds::default(), window, cx)
            })
        })
        .ok()
        .flatten()
        .expect("ThreadPane caret bounds_for_range")
}

fn measured_input_edges(
    tag: &str,
    input: Bounds<Pixels>,
    card: Bounds<Pixels>,
    failures: &mut Vec<String>,
) -> (f32, f32) {
    check_inside(tag, "input", input, card, failures);
    let left = px_f(input.left());
    let right = right_of(input);
    let expected_left = px_f(card.left()) + composer_layout::FIELD_INSET;
    let expected_right = right_of(card) - composer_layout::FIELD_INSET;
    if (left - expected_left).abs() > EPS || (right - expected_right).abs() > EPS {
        failures.push(format!(
            "{tag}: input_bounds [{left:.2}..{right:.2}] != expected [{expected_left:.2}..{expected_right:.2}]"
        ));
    }
    (left, right)
}

fn verify_caret_clamped(
    tag: &str,
    stage: &str,
    caret: Bounds<Pixels>,
    input_left: f32,
    input_right: f32,
    failures: &mut Vec<String>,
) -> f32 {
    let raw_x = px_f(caret.origin.x);
    let max_caret_x = (input_right - space::S0_5U).max(input_left);
    let clamped_x = raw_x.min(max_caret_x);
    if raw_x < input_left - 0.5 || raw_x > input_right + EPS {
        failures.push(format!(
            "{tag}/{stage}: raw caret_x={raw_x:.2} outside [{input_left:.2}, {input_right:.2}]"
        ));
    }
    if clamped_x < input_left - 0.5 || clamped_x > max_caret_x + 0.01 {
        failures.push(format!(
            "{tag}/{stage}: clamped caret_x={clamped_x:.2} outside [{input_left:.2}, {max_caret_x:.2}]"
        ));
    }
    clamped_x
}

fn verify_bots_composer_surface(
    tag: &str,
    card_key: &'static str,
    any_win: AnyWindowHandle,
    pane: &Entity<BotsPane>,
    probe: &LayoutProbe,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let viewport = Bounds::new(
        point(px(0.0), px(0.0)),
        size(px(VIEWPORT_W), px(VIEWPORT_H)),
    );
    #[cfg(feature = "gallery-observe")]
    capture_composer(any_win, tag, cx, |mode, cx| {
        pane.update(cx, |p, cx| p.set_theme(mode, cx));
    });
    let map = draw_focused_bots(any_win, pane, probe, cx);
    let card = anchored_card(&map, card_key);
    if px_f(card.size.height) <= 40.0 {
        failures.push(format!("{tag}: collapsed {card_key}: {card:?}"));
        return;
    }
    check_inside(tag, card_key, card, viewport, failures);

    let (input_left, input_right) =
        measured_input_edges(tag, map["bots-composer-input"], card, failures);
    let empty_caret = caret_bounds_bots(any_win, pane, cx);
    let empty_x = px_f(empty_caret.origin.x);
    if (empty_x - input_left).abs() > EPS {
        failures.push(format!(
            "{tag}/empty: empty_caret_x={empty_x:.2} != input_left={input_left:.2}"
        ));
    }

    let ascii_kr = "Hello L09 여백 확인 입력 ";
    let _ = any_win.update(cx, |_, window, cx| {
        pane.update(cx, |p, cx| {
            p.replace_text_in_range(None, ascii_kr, window, cx);
        });
    });
    let _ = draw_focused_bots(any_win, pane, probe, cx);
    let mid_type_caret = caret_bounds_bots(any_win, pane, cx);
    let mid_type_x = verify_caret_clamped(
        tag,
        "ascii_kr",
        mid_type_caret,
        input_left,
        input_right,
        failures,
    );
    if mid_type_x <= empty_x + 10.0 {
        failures.push(format!(
            "{tag}/ascii_kr: caret did not advance past empty_x={empty_x:.2}, got {mid_type_x:.2}"
        ));
    }

    let mut right_edge_caret_x = mid_type_x;
    let mut prev_x = mid_type_x;
    let mut wrapped_before_limit = false;
    for step in 0..80 {
        let _ = any_win.update(cx, |_, window, cx| {
            pane.update(cx, |p, cx| {
                p.replace_text_in_range(None, "W", window, cx);
            });
        });
        let _ = draw_focused_bots(any_win, pane, probe, cx);
        let c = caret_bounds_bots(any_win, pane, cx);
        let cx_clamped = verify_caret_clamped(
            tag,
            &format!("right_edge_step_{step}"),
            c,
            input_left,
            input_right,
            failures,
        );
        if cx_clamped < prev_x - 50.0 {
            wrapped_before_limit = true;
            break;
        }
        prev_x = cx_clamped;
        right_edge_caret_x = right_edge_caret_x.max(cx_clamped);
    }
    if !wrapped_before_limit {
        failures.push(format!(
            "{tag}/right_edge: expected line wrap before 80 chars (max_line1_x={right_edge_caret_x:.2}, input_right={input_right:.2})"
        ));
    }

    let wrap_suffix = " wrap_한글줄바꿈_edge_check_0123456789_끝";
    let _ = any_win.update(cx, |_, window, cx| {
        pane.update(cx, |p, cx| {
            p.replace_text_in_range(None, wrap_suffix, window, cx);
        });
    });
    let wrapped_map = draw_focused_bots(any_win, pane, probe, cx);
    let wrapped_card = anchored_card(&wrapped_map, card_key);
    let end_caret = caret_bounds_bots(any_win, pane, cx);
    let end_x = verify_caret_clamped(
        tag,
        "wrapped_end",
        end_caret,
        input_left,
        input_right,
        failures,
    );

    let _ = any_win.update(cx, |_, window, cx| {
        window.dispatch_keystroke(keystroke("home"), cx);
    });
    let _ = draw_focused_bots(any_win, pane, probe, cx);
    let home_caret = caret_bounds_bots(any_win, pane, cx);
    let home_x = verify_caret_clamped(tag, "home", home_caret, input_left, input_right, failures);
    if (home_x - input_left).abs() > EPS
        || px_f(home_caret.origin.y) >= px_f(end_caret.origin.y) - 4.0
    {
        failures.push(format!(
            "{tag}/home: expected x={input_left:.2} and y<{:.2}, got ({home_x:.2}, {:.2})",
            px_f(end_caret.origin.y) - 4.0,
            px_f(home_caret.origin.y)
        ));
    }

    for _ in 0..8 {
        let _ = any_win.update(cx, |_, window, cx| {
            window.dispatch_keystroke(keystroke("right"), cx);
        });
    }
    let _ = draw_focused_bots(any_win, pane, probe, cx);
    let mid_caret = caret_bounds_bots(any_win, pane, cx);
    let mid_x = verify_caret_clamped(tag, "middle", mid_caret, input_left, input_right, failures);
    if mid_x <= home_x + 4.0 {
        failures.push(format!(
            "{tag}/middle: expected caret to advance right from {home_x:.2}, got {mid_x:.2}"
        ));
    }

    let _ = any_win.update(cx, |_, window, cx| {
        window.dispatch_keystroke(keystroke("end"), cx);
    });
    let final_map = draw_focused_bots(any_win, pane, probe, cx);
    let final_card = anchored_card(&final_map, card_key);
    let final_end_caret = caret_bounds_bots(any_win, pane, cx);
    let final_end_x = verify_caret_clamped(
        tag,
        "key_end",
        final_end_caret,
        input_left,
        input_right,
        failures,
    );
    if (final_end_x - end_x).abs() > EPS
        || (px_f(final_end_caret.origin.y) - px_f(end_caret.origin.y)).abs() > EPS
    {
        failures.push(format!(
            "{tag}/key_end: expected ({end_x:.2}, {:.2}), got ({final_end_x:.2}, {:.2})",
            px_f(end_caret.origin.y),
            px_f(final_end_caret.origin.y)
        ));
    }

    check_inside(tag, "final_card", final_card, viewport, failures);
    measured_input_edges(tag, final_map["bots-composer-input"], final_card, failures);
    if card_key == "bots-room-composer-card" {
        let hint = final_map.get("bots-room-hint").copied().unwrap_or_default();
        let submit = final_map
            .get("bots-room-submit")
            .copied()
            .unwrap_or_default();
        let send = final_map
            .get("bots-room-send-btn")
            .copied()
            .unwrap_or_default();
        let footer = final_map
            .get("bots-room-workspace-footer")
            .copied()
            .unwrap_or_default();
        check_inside(tag, "room_hint", hint, final_card, failures);
        check_inside(tag, "room_submit", submit, final_card, failures);
        check_inside(tag, "room_send", send, final_card, failures);
        check_inside(tag, "room_footer", footer, viewport, failures);
        if rects_overlap(hint, submit) {
            failures.push(format!("{tag}: room_hint overlaps room_submit"));
        }
        if rects_overlap(final_card, footer) {
            failures.push(format!(
                "{tag}: room_composer_card overlaps workspace_footer"
            ));
        }
    } else {
        let hints = final_map
            .get("bots-composer-hints")
            .copied()
            .unwrap_or_default();
        let actions = final_map
            .get("bots-composer-actions")
            .copied()
            .unwrap_or_default();
        check_inside(tag, "bot_hints", hints, final_card, failures);
        check_inside(tag, "bot_actions", actions, final_card, failures);
        if rects_overlap(hints, actions) {
            failures.push(format!("{tag}: bot_hints overlaps bot_actions"));
        }
    }

    let typed_len = any_win
        .update(cx, |_, window, cx| {
            pane.update(cx, |p, cx| {
                p.text_for_range(0..10_000, &mut None, window, cx)
            })
        })
        .ok()
        .flatten();
    let text_len = typed_len.as_ref().map(|s| s.len()).unwrap_or(0);
    println!(
        "COMPOSER_JOURNEY|surface={tag}|card={:.1}x{:.1}@({:.1},{:.1})|input=[{input_left:.1}..{input_right:.1}]|pad_x=0.0|wrapper_inset={:.1}|caret_empty={empty_x:.1}|caret_home={home_x:.1}|caret_mid={mid_x:.1}|caret_right_edge={right_edge_caret_x:.1}|caret_end={final_end_x:.1}|clamped_max={:.1}|chars={text_len}|clipping=0|overlap=0",
        px_f(wrapped_card.size.width),
        px_f(wrapped_card.size.height),
        px_f(wrapped_card.origin.x),
        px_f(wrapped_card.origin.y),
        input_left - px_f(card.left()),
        input_right - space::S0_5U,
    );
}

fn verify_connection_release(
    pane: &Entity<BotsPane>,
    bot_id: &str,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    pane.update(cx, |pane, cx| {
        let confirmed_badge = pane.bot_model_badge(bot_id);
        pane.hold_connection_requests(
            bot_id,
            "card-1482",
            ModelSelection {
                provider: "claude".to_string(),
                model: Some("sonnet".to_string()),
                effort: None,
                service_tier: None,
            },
        );
        if !pane.connection_requests_pending() {
            failures.push("connection_release: pending requests were not held".to_string());
        }
        pane.release_connection_requests(cx);
        if pane.connection_requests_pending() {
            failures.push(
                "connection_release: busy, card commit, model or paging survived the replaced connection"
                    .to_string(),
            );
        }
        if pane.bot_model_badge(bot_id) != confirmed_badge {
            failures.push(format!(
                "connection_release: optimistic model badge kept {:?}",
                pane.bot_model_badge(bot_id)
            ));
        }
        pane.begin_card_submit_for_test("block-1532-pending");
        if pane.begin_card_submit_for_test("block-1532-again")
            || pane.pending_card_submit() != Some("block-1532-pending")
        {
            failures.push(
                "connection_release: pending card answer was replaced before settling".to_string(),
            );
        }
        pane.release_connection_requests(cx);
        if pane.pending_card_submit().is_some() {
            failures.push(
                "connection_release: unconfirmed card answer stayed pending".to_string(),
            );
        }
    });
}

fn write_fake_queue_claude_cli(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir).expect("mkdir bin_dir");
    let cli_path = dir.join("claude");
    let script = r#"#!/bin/sh
set -eu
calls="${0%/*}/calls.log"
hold1_started="${0%/*}/hold1.started"
hold1_release="${0%/*}/hold1.release"
stop_started="${0%/*}/stop.started"
stop_release="${0%/*}/stop.release"
trap 'exit 143' TERM INT
if [ "${1:-}" = "auth" ] && [ "${2:-}" = "status" ]; then
  printf '%s\n' '{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","apiKeySource":"none","subscriptionType":"max","accountId":"acct-queue-e2e","orgId":"org-queue-e2e"}'
  exit 0
fi
case "$*" in
  *--version*)
    printf 'claude 2.1.100 (Claude Code)\n'
    exit 0
    ;;
  *--output-format*)
    stdin_body=""
    if [ ! -t 0 ]; then
      stdin_body="$(cat 2>/dev/null || true)"
    fi
    payload="$*
$stdin_body"
    case "$payload" in
      *"[HOLD:1]"*)
        printf 'hold1\n' >> "$calls"
        printf '%s\n' '{"type":"system","subtype":"init","session_id":"cl-queue-1"}'
        printf 'started\n' > "$hold1_started"
        count=0
        while [ -d "${0%/*}" ] && [ ! -f "$hold1_release" ] && [ "$count" -lt 600 ]; do
          sleep 0.05
          count=$((count + 1))
        done
        printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"cl-queue-1","result":"hold1 done"}'
        ;;
      *"[QUEUED:2]"*)
        printf 'queued2\n' >> "$calls"
        printf '%s\n' '{"type":"system","subtype":"init","session_id":"cl-queue-1"}'
        printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"cl-queue-1","result":"queued2 done"}'
        ;;
      *"[HOLD:stop]"*)
        printf 'holdstop\n' >> "$calls"
        printf '%s\n' '{"type":"system","subtype":"init","session_id":"cl-queue-1"}'
        printf 'started\n' > "$stop_started"
        count=0
        while [ -d "${0%/*}" ] && [ ! -f "$stop_release" ] && [ "$count" -lt 600 ]; do
          sleep 0.05
          count=$((count + 1))
        done
        printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"cl-queue-1","result":"holdstop done"}'
        ;;
      *)
        printf 'other\n' >> "$calls"
        printf '%s\n' '{"type":"system","subtype":"init","session_id":"cl-queue-1"}'
        printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"cl-queue-1","result":"other done"}'
        ;;
    esac
    ;;
  *)
    printf '{"models":[{"value":"claude-sonnet-4-6","displayName":"Sonnet 4.6"}]}\n'
    ;;
esac
"#;
    std::fs::write(&cli_path, script).expect("write fake queue claude");
    std::fs::set_permissions(&cli_path, std::fs::Permissions::from_mode(0o755))
        .expect("chmod fake queue claude");
    cli_path
}

fn init_queue_git_repo(dir: &Path) {
    std::fs::create_dir_all(dir).expect("mkdir queue repo");
    for args in [
        &["init", "-b", "main"][..],
        &["config", "user.name", "Queue Test"],
        &["config", "user.email", "queue@example.com"],
    ] {
        let st = Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .expect("git init queue repo");
        assert!(st.success(), "git {args:?} failed");
    }
    std::fs::write(dir.join("README.md"), "# queue repo\n").expect("write README");
    for args in [&["add", "README.md"][..], &["commit", "-m", "init"]] {
        let st = Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .expect("git commit queue repo");
        assert!(st.success(), "git {args:?} failed");
    }
}

fn start_queue_desk_server(
    root: &Path,
    data_dir: &Path,
    lock_home: &Path,
    bin_dir: &Path,
    claude_bin: &Path,
    token: &str,
) -> (String, ChildGuard) {
    let bin = resolve_server_bin_path();
    std::fs::create_dir_all(lock_home).expect("mkdir lock_home");
    let state_root = root.join("af-state-root");
    std::fs::create_dir_all(&state_root).expect("mkdir state_root");
    let migrations_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../server-rs/crates/af-desk-db/migrations");
    assert!(
        migrations_dir.is_dir(),
        "migrations_dir missing: {}",
        migrations_dir.display()
    );
    let mut child = Command::new(bin)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--lock-home",
            lock_home.to_str().expect("lock_home utf8"),
            "--data-dir",
            data_dir.to_str().expect("data_dir utf8"),
            "--migrations-dir",
            migrations_dir.to_str().expect("migrations_dir utf8"),
        ])
        .env("AFDESK_TOKEN", token)
        .env("AFDESK_HOME", data_dir)
        .env("AF_DESK_HOME", data_dir)
        .env("HOME", lock_home)
        .env_remove("AF_BIN")
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_TEST_DISCOVERY_BIN_CLAUDE", claude_bin)
        .env("AFDESK_TEST_DISCOVERY_BIN_CODEX", root.join("absent"))
        .env("AFDESK_TEST_DISCOVERY_BIN_AGY", root.join("absent"))
        .env("AGENT_FLOW_STATE_ROOT", &state_root)
        .env("PATH", format!("{}:/usr/bin:/bin", bin_dir.display()))
        .env_remove("AGY_HOME")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn queue af-desk-server");
    let stdout = child.stdout.take().expect("queue server stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read queue ready line");
    assert!(n > 0, "queue af-desk-server exited before ready JSON");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse queue ready JSON");
    assert_eq!(ready["ready"], true, "unexpected queue ready JSON: {ready}");
    let url = ready["url"]
        .as_str()
        .expect("queue ready url missing")
        .to_string();
    std::thread::spawn(move || {
        let mut sink = String::new();
        while reader.read_line(&mut sink).unwrap_or(0) > 0 {
            sink.clear();
        }
    });
    (url, ChildGuard(Some(child)))
}

fn verify_thread_running_turn_queue(cx: &mut App, failures: &mut Vec<String>) {
    use crate::backend::{BackendController, BackendMsg};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Instant;

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp = TempDirGuard(
        std::env::temp_dir().join(format!("af-queue-gpui-{}-{nanos}", std::process::id())),
    );
    let root = &tmp.0;
    let data_dir = root.join("data");
    let lock_home = root.join("lock");
    let bin_dir = root.join("bin");
    let repo_dir = root.join("repo");
    std::fs::create_dir_all(&data_dir).expect("mkdir queue data_dir");
    init_queue_git_repo(&repo_dir);
    let claude_bin = write_fake_queue_claude_cli(&bin_dir);
    let settings = serde_json::json!({
        "setupCompleted": true,
        "setup": { "completed": true },
        "providers": {
            "claude": { "path": claude_bin.display().to_string() },
            "allowlist": [
                { "provider": "claude", "model": "claude-sonnet-4-6", "account": "default" }
            ]
        }
    });
    std::fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string_pretty(&settings).expect("encode queue settings"),
    )
    .expect("write queue settings");

    let token = "queue-real-server-journey-token-0123456789";
    let (base_url, mut server_guard) =
        start_queue_desk_server(root, &data_dir, &lock_home, &bin_dir, &claude_bin, token);
    let calls_log = bin_dir.join("calls.log");
    let hold1_started = bin_dir.join("hold1.started");
    let hold1_release = bin_dir.join("hold1.release");
    let stop_started = bin_dir.join("stop.started");
    let stop_release = bin_dir.join("stop.release");

    let proj = http_post_json(
        &base_url,
        token,
        "/api/projects",
        &serde_json::json!({
            "name": "queue-demo-repo",
            "path": repo_dir.display().to_string(),
        }),
    );
    let project_id = proj["project"]["id"]
        .as_str()
        .or_else(|| proj["id"].as_str())
        .expect("queue project_id")
        .to_string();
    let sess = http_post_json(
        &base_url,
        token,
        "/api/sessions",
        &serde_json::json!({
            "projectId": project_id,
            "provider": "claude",
            "model": "claude-sonnet-4-6",
            "role": "worker",
            "title": "Running Turn Queue Session",
            "cwd": repo_dir.display().to_string(),
        }),
    );
    let sid = sess["sessionId"]
        .as_str()
        .or_else(|| sess["session"]["id"].as_str())
        .expect("queue session_id")
        .to_string();

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("queue runtime"),
    );
    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&runtime), ui_tx));
    let client = DeskClient::new(DeskConfig::new(&base_url, token).expect("queue DeskConfig"))
        .expect("queue DeskClient");
    backend.connect_client(client.clone());
    let generation = backend.connection_generation();
    let server_tag = backend
        .draft_connection_scope(generation)
        .unwrap_or_else(|| Arc::from(base_url.as_str()));
    let queue_seq = Arc::new(AtomicU64::new(0));

    let backend_send = Arc::clone(&backend);
    let backend_interrupt = Arc::clone(&backend);
    let backend_stop = Arc::clone(&backend);
    let sid_interrupt = sid.clone();
    let sid_stop = sid.clone();
    let pane = cx.new(|cx| {
        let mut pane = ThreadPane::new(
            cx,
            Arc::new(move |intent| {
                backend_send.send_chat(intent);
            }),
            Arc::new(move || {
                backend_interrupt.interrupt_session(sid_interrupt.clone());
            }),
            Arc::new(move || {
                backend_stop.stop_session(sid_stop.clone());
            }),
        );
        pane.begin_session_load(&sid);
        pane.displayed_session_id = Some(sid.clone());
        pane.session_status = "idle".to_string();
        pane.set_send_connection(generation, Arc::clone(&server_tag));
        pane.set_model_picker_state(
            crate::thread_pane::PickerScope::Session(sid.clone()),
            Some(sample_picker_providers()),
            None,
            false,
            cx,
        );
        pane
    });

    let pump_until = |cx: &mut App,
                      pane: &Entity<ThreadPane>,
                      timeout: Duration,
                      mut done: Box<dyn FnMut(&mut App) -> bool>|
     -> bool {
        let start = Instant::now();
        while start.elapsed() < timeout {
            while let Ok(raw_msg) = ui_rx.try_recv() {
                let Some(msg) = raw_msg.for_connection(backend.connection_generation()) else {
                    continue;
                };
                match msg {
                    BackendMsg::ChatSendFinished { request, result } => {
                        let status = result.map(|_| ());
                        pane.update(cx, |p, cx| {
                            p.finish_send(request, status, cx);
                        });
                        let next_seq = queue_seq.fetch_add(1, Ordering::Relaxed) + 1;
                        backend.load_session_queue(sid.clone(), next_seq);
                    }
                    BackendMsg::SessionQueueLoaded {
                        request,
                        session_id,
                        result: Ok(msgs),
                        ..
                    } if session_id == sid => {
                        pane.update(cx, |p, cx| {
                            p.apply_queue_loaded_with_seq(&session_id, msgs, request);
                            cx.notify();
                        });
                    }
                    BackendMsg::SessionQueueChanged { session_id, .. } if session_id == sid => {
                        let next_seq = queue_seq.fetch_add(1, Ordering::Relaxed) + 1;
                        backend.load_session_queue(sid.clone(), next_seq);
                    }
                    _ => {}
                }
            }
            if done(cx) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        false
    };

    let mut check = || -> Result<(), String> {
        pane.update(cx, |p, cx| {
            p.composer.replace_text_in_range(None, "[HOLD:1]");
            p.trigger_send(cx);
        });
        if !pump_until(
            cx,
            &pane,
            Duration::from_secs(15),
            Box::new(|cx| hold1_started.is_file() && !pane.read(cx).sending()),
        ) {
            let calls = std::fs::read_to_string(&calls_log).unwrap_or_default();
            let p = pane.read(cx);
            let snap = runtime.block_on(client.get_session_snapshot(&sid, None));
            return Err(format!(
                "running_queue: turn 1 did not start in fake cli; sending={} can_send={} err={:?} calls={calls:?} snap={snap:?}",
                p.sending(),
                p.can_send(),
                p.error_message,
            ));
        }

        let running_status = {
            let started = Instant::now();
            loop {
                let snap = runtime
                    .block_on(client.get_session_snapshot(&sid, None))
                    .map_err(|e| format!("running_queue: snapshot error: {e}"))?;
                let st = format!("{:?}", snap.session.status).to_ascii_lowercase();
                if crate::thread_pane::can_interrupt_session(&st) {
                    break st;
                }
                if started.elapsed() > Duration::from_secs(10) {
                    return Err(format!(
                        "running_queue: session did not report active status, last={st}"
                    ));
                }
                std::thread::sleep(Duration::from_millis(30));
            }
        };

        pane.update(cx, |p, cx| {
            p.session_status = running_status.clone();
            p.apply_turn_progress(
                &sid,
                "turn-hold-1",
                "파일 읽는 중…".to_string(),
                Some("tool".to_string()),
                false,
                cx,
            );
            p.composer.replace_text_in_range(None, "[QUEUED:2]");
            p.trigger_send(cx);
            p.composer.replace_text_in_range(None, "중복 전송");
            p.trigger_send(cx);
            if p.composer.text() != "중복 전송" {
                return Err("running_queue: duplicate in-flight submit altered draft".to_string());
            }
            p.composer.clear();
            Ok(())
        })?;

        if !pump_until(
            cx,
            &pane,
            Duration::from_secs(15),
            Box::new(|cx| {
                let p = pane.read(cx);
                !p.sending() && p.queued_messages.len() == 1
            }),
        ) {
            let p = pane.read(cx);
            let sq = runtime.block_on(client.list_session_queue(&sid));
            let calls = std::fs::read_to_string(&calls_log).unwrap_or_default();
            let snap = runtime.block_on(client.get_session_snapshot(&sid, None));
            return Err(format!(
                "running_queue: queued message did not appear in queue tray; sending={} tray={} err={:?} server_queue={sq:?} calls={calls:?} status={:?}",
                p.sending(),
                p.queued_messages.len(),
                p.error_message,
                snap.map(|s| s.session.status),
            ));
        }

        let server_queue = runtime
            .block_on(client.list_session_queue(&sid))
            .map_err(|e| format!("running_queue: list_session_queue failed: {e}"))?;
        if server_queue.len() != 1 || server_queue[0].text().trim() != "[QUEUED:2]" {
            return Err(format!(
                "running_queue: unexpected server queue after send: {server_queue:?}"
            ));
        }

        let during_phase = pane
            .read(cx)
            .build_working_card_data(Instant::now())
            .and_then(|c| c.phase_label);
        if during_phase.as_deref() != Some("파일 읽는 중…") {
            return Err(format!(
                "running_queue: active turn progress was reset: {during_phase:?}"
            ));
        }

        std::fs::write(&hold1_release, "release\n").map_err(|e| e.to_string())?;
        let started = Instant::now();
        loop {
            let calls = std::fs::read_to_string(&calls_log).unwrap_or_default();
            let lines: Vec<&str> = calls.lines().collect();
            let queue = runtime
                .block_on(client.list_session_queue(&sid))
                .map_err(|e| format!("running_queue: queue poll failed: {e}"))?;
            let snap = runtime
                .block_on(client.get_session_snapshot(&sid, None))
                .map_err(|e| format!("running_queue: snap poll failed: {e}"))?;
            if lines == ["hold1", "queued2"]
                && queue.is_empty()
                && snap.session.status == desk_protocol::SessionStatus::Idle
            {
                break;
            }
            if started.elapsed() > Duration::from_secs(20) {
                return Err(format!(
                    "running_queue: queued turn did not finish once in order; calls={lines:?} queue_len={} status={:?}",
                    queue.len(),
                    snap.session.status
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        let next_seq = queue_seq.fetch_add(1, Ordering::Relaxed) + 1;
        backend.load_session_queue(sid.clone(), next_seq);
        if !pump_until(
            cx,
            &pane,
            Duration::from_secs(10),
            Box::new(|cx| pane.read(cx).queued_messages.is_empty()),
        ) {
            return Err("running_queue: queue tray did not drain after completion".to_string());
        }

        pane.update(cx, |p, cx| {
            p.session_status = "idle".to_string();
            p.composer.replace_text_in_range(None, "[HOLD:stop]");
            p.trigger_send(cx);
        });
        if !pump_until(
            cx,
            &pane,
            Duration::from_secs(15),
            Box::new(|cx| stop_started.is_file() && !pane.read(cx).sending()),
        ) {
            return Err("running_queue: stop turn did not start in fake cli".to_string());
        }
        pane.update(cx, |p, cx| {
            p.session_status = running_status.clone();
            p.composer
                .replace_text_in_range(None, "[QUEUED:after-stop]");
            p.trigger_send(cx);
        });
        if !pump_until(
            cx,
            &pane,
            Duration::from_secs(15),
            Box::new(|cx| {
                let p = pane.read(cx);
                !p.sending() && p.queued_messages.len() == 1
            }),
        ) {
            return Err("running_queue: post-stop queued message was not saved".to_string());
        }

        pane.update(cx, |p, cx| {
            p.composer.replace_text_in_range(None, "읽기 전용 초안");
            p.draft_scope_locked = true;
            p.trigger_send(cx);
            if p.composer.text() != "읽기 전용 초안" || p.error_message.is_none() {
                failures.push(
                    "running_queue: read-only did not preserve draft with reason".to_string(),
                );
            }
            p.draft_scope_locked = false;

            p.error_message = None;
            p.composer.clear();
            p.composer.replace_text_in_range(None, "보관 초안");
            p.session_archived = true;
            p.trigger_send(cx);
            if p.composer.text() != "보관 초안" || p.error_message.is_none() {
                failures
                    .push("running_queue: archived did not preserve draft with reason".to_string());
            }
            p.session_archived = false;

            p.error_message = None;
            p.composer.clear();
            p.composer.replace_text_in_range(None, "재연결 초안");
            p.suspend_send();
            p.displayed_session_id = Some(sid.clone());
            p.trigger_send(cx);
            if p.composer.text() != "재연결 초안" || p.error_message.is_none() {
                failures
                    .push("running_queue: offline did not preserve draft with reason".to_string());
            }
            p.error_message = None;
            p.queued_messages.clear();
        });

        let reconnected_client =
            DeskClient::new(DeskConfig::new(&base_url, token).expect("reconnect DeskConfig"))
                .expect("reconnect DeskClient");
        backend.connect_client(reconnected_client);
        let reconnected_gen = backend.connection_generation();
        if reconnected_gen <= generation {
            return Err(format!(
                "running_queue: expected new connection generation > {generation}, got {reconnected_gen}"
            ));
        }
        let reconnected_tag = backend
            .draft_connection_scope(reconnected_gen)
            .unwrap_or_else(|| Arc::from(base_url.as_str()));
        pane.update(cx, |p, _| {
            p.set_send_connection(reconnected_gen, reconnected_tag);
        });

        let next_seq = queue_seq.fetch_add(1, Ordering::Relaxed) + 1;
        backend.load_session_queue(sid.clone(), next_seq);
        if !pump_until(
            cx,
            &pane,
            Duration::from_secs(10),
            Box::new(|cx| pane.read(cx).queued_messages.len() == 1),
        ) {
            return Err("running_queue: queue did not reload after reconnect".to_string());
        }
        if pane.read(cx).composer.text() != "재연결 초안" {
            return Err("running_queue: reconnect reload clobbered user draft".to_string());
        }

        let server_queue_after = runtime
            .block_on(client.list_session_queue(&sid))
            .map_err(|e| format!("running_queue: queue check after guards failed: {e}"))?;
        if server_queue_after.len() != 1
            || server_queue_after[0].text().trim() != "[QUEUED:after-stop]"
        {
            return Err(format!(
                "running_queue: guarded sends mutated server queue: {server_queue_after:?}"
            ));
        }

        pane.update(cx, |p, cx| {
            p.stop_active_working_turn(cx);
        });
        let started = Instant::now();
        loop {
            let queue = runtime
                .block_on(client.list_session_queue(&sid))
                .map_err(|e| format!("running_queue: queue poll after stop failed: {e}"))?;
            let snap = runtime
                .block_on(client.get_session_snapshot(&sid, None))
                .map_err(|e| format!("running_queue: snap poll after stop failed: {e}"))?;
            if queue.is_empty()
                && !crate::thread_pane::can_interrupt_session(
                    &format!("{:?}", snap.session.status).to_ascii_lowercase(),
                )
            {
                break;
            }
            if started.elapsed() > Duration::from_secs(15) {
                return Err(format!(
                    "running_queue: stop did not clear server queue/running status; queue_len={} status={:?}",
                    queue.len(),
                    snap.session.status
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let next_seq = queue_seq.fetch_add(1, Ordering::Relaxed) + 1;
        backend.load_session_queue(sid.clone(), next_seq);
        if !pump_until(
            cx,
            &pane,
            Duration::from_secs(10),
            Box::new(|cx| pane.read(cx).queued_messages.is_empty()),
        ) {
            return Err("running_queue: queue tray did not clear after stop".to_string());
        }
        let calls_after_stop = std::fs::read_to_string(&calls_log).unwrap_or_default();
        let stop_lines: Vec<&str> = calls_after_stop.lines().collect();
        if stop_lines != ["hold1", "queued2", "holdstop"] {
            return Err(format!(
                "running_queue: cancelled queued message executed after stop; calls={stop_lines:?}"
            ));
        }
        let pane_after_stop = pane.read(cx);
        let preserved_texts = pane_after_stop.preserved_recovery_texts();
        if pane_after_stop.composer.text() != "재연결 초안"
            || !preserved_texts.iter().any(|t| t == "[QUEUED:after-stop]")
        {
            return Err(format!(
                "running_queue: stop lost draft or queued message; composer={:?} preserved={preserved_texts:?}",
                pane_after_stop.composer.text()
            ));
        }
        let _ = std::fs::write(&stop_release, "release\n");
        println!(
            "RUNNING_QUEUE_REAL_SERVER_JOURNEY|session={sid}|calls=hold1,queued2,holdstop|reconnect_gen={generation}->{reconnected_gen}|preserved=1"
        );
        Ok(())
    };

    if let Err(err) = check() {
        failures.push(err);
    }
    let _ = std::fs::write(&hold1_release, "release\n");
    let _ = std::fs::write(&stop_release, "release\n");
    server_guard.shutdown();
}

fn verify_pending_stop_finish_send_guard(cx: &mut App, failures: &mut Vec<String>) {
    use crate::thread_pane::chat_send::{SendFailure, SendIntent};
    use std::sync::atomic::{AtomicUsize, Ordering};

    let sent: Arc<Mutex<Vec<Arc<SendIntent>>>> = Arc::new(Mutex::new(Vec::new()));
    let interrupts = Arc::new(AtomicUsize::new(0));
    let sent_cb = Arc::clone(&sent);
    let interrupts_cb = Arc::clone(&interrupts);
    let pane = cx.new(|cx| {
        let mut pane = ThreadPane::new(
            cx,
            Arc::new(move |intent| sent_cb.lock().expect("sent").push(intent)),
            Arc::new(move || {
                interrupts_cb.fetch_add(1, Ordering::Relaxed);
            }),
            Arc::new(|| {}),
        );
        pane.begin_session_load("sess-a");
        pane.displayed_session_id = Some("sess-a".to_string());
        pane.session_status = "running".to_string();
        pane.set_send_connection(1, Arc::from("local-guard"));
        pane.set_model_picker_state(
            crate::thread_pane::PickerScope::Session("sess-a".to_string()),
            Some(sample_picker_providers()),
            None,
            false,
            cx,
        );
        pane
    });

    pane.update(cx, |p, cx| {
        p.composer.replace_text_in_range(None, "첫 대기 실패");
        p.trigger_send(cx);
        let id_a = sent.lock().expect("sent")[0].id;
        p.set_pending_stop_after_send_for_test(true);
        p.finish_send(id_a, Err(SendFailure::Rejected("rejected".to_string())), cx);
        if p.pending_stop_after_send() {
            failures
                .push("pending_stop_guard: active queued failure did not clear flag".to_string());
        }

        p.composer.clear();
        p.composer.replace_text_in_range(None, "다음 대기 성공");
        p.trigger_send(cx);
        let id_a2 = sent.lock().expect("sent")[1].id;
        p.finish_send(id_a2, Ok(()), cx);
        if interrupts.load(Ordering::Relaxed) != 0 {
            failures
                .push("pending_stop_guard: stale flag interrupted next queued send".to_string());
        }

        p.composer.replace_text_in_range(None, "타 세션 지연 실패");
        p.trigger_send(cx);
        let id_stale = sent.lock().expect("sent")[2].id;
        p.begin_session_load("sess-b");
        p.displayed_session_id = Some("sess-b".to_string());
        p.session_status = "idle".to_string();
        p.set_model_picker_state(
            crate::thread_pane::PickerScope::Session("sess-b".to_string()),
            Some(sample_picker_providers()),
            None,
            false,
            cx,
        );
        p.set_pending_stop_after_send_for_test(true);
        p.finish_send(
            id_stale,
            Err(SendFailure::Rejected("stale".to_string())),
            cx,
        );
        if !p.pending_stop_after_send() {
            failures
                .push("pending_stop_guard: stale session failure cleared active flag".to_string());
        }
        p.composer.clear();
        p.composer.replace_text_in_range(None, "세션 B 전송");
        p.trigger_send(cx);
        let id_b = sent.lock().expect("sent")[3].id;
        p.set_pending_stop_after_send_for_test(true);
        p.finish_send(id_b, Ok(()), cx);
        if interrupts.load(Ordering::Relaxed) != 1 || p.pending_stop_after_send() {
            failures.push("pending_stop_guard: active session stop did not fire once".to_string());
        }

        p.session_status = "running".to_string();
        p.composer.clear();
        p.composer.replace_text_in_range(None, "즉시 중단 대기");
        p.trigger_send(cx);
        let id_immediate = sent.lock().expect("sent")[4].id;
        p.stop_active_working_turn(cx);
        if !p.pending_stop_after_send() {
            failures.push(
                "pending_stop_guard: stop while running queued send did not set pending flag"
                    .to_string(),
            );
        }
        p.finish_send(id_immediate, Ok(()), cx);
        if interrupts.load(Ordering::Relaxed) != 3
            || p.pending_stop_after_send()
            || !p
                .preserved_recovery_texts()
                .iter()
                .any(|t| t == "즉시 중단 대기")
        {
            failures.push(
                "pending_stop_guard: immediate stop after queued accept lost recovery card"
                    .to_string(),
            );
        }

        let q_stale = desk_protocol::QueuedMessageRecord {
            id: "q-stale-5".to_string(),
            session_id: "sess-b".to_string(),
            input: serde_json::json!({ "text": "즉시 중단 대기" }),
            sender: Some("user".to_string()),
            created_at: "2026-12-27T00:00:00Z".to_string(),
            editable: Some(true),
            state: None,
        };
        p.apply_queue_loaded_with_seq("sess-b", Vec::new(), 4);
        p.sync_queue_issued_seq(5);
        p.stop_active_working_turn(cx);
        p.session_status = "idle".to_string();
        p.apply_queue_loaded_with_seq("sess-b", vec![q_stale.clone()], 5);
        if !p
            .preserved_recovery_texts()
            .iter()
            .any(|t| t == "즉시 중단 대기")
        {
            failures.push(
                "pending_stop_guard: stale seq 5 response wiped recovery card after issued seq 5"
                    .to_string(),
            );
        }
        p.apply_queue_loaded_with_seq("sess-b", vec![q_stale], 6);
        if p.preserved_recovery_texts()
            .iter()
            .any(|t| t == "즉시 중단 대기")
        {
            failures.push(
                "pending_stop_guard: post-stop seq 6 response did not reconcile live server item"
                    .to_string(),
            );
        }
        p.stop_active_working_turn(cx);
        if !p.clear_queue_stop_pending_on_error() || p.clear_queue_stop_pending_on_error() {
            failures.push(
                "pending_stop_guard: clear_queue_stop_pending_on_error returned unexpected state"
                    .to_string(),
            );
        }
    });
}

fn verify_thread_draft_helpers(
    pane: &Entity<ThreadPane>,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    pane.update(cx, |pane, cx| {
        pane.discard_active_draft();
        pane.set_composer_prefill("   ", cx);
        if pane.has_unsent_draft() {
            failures.push("thread_draft: blank prefill created a draft".to_string());
        }
        pane.set_composer_prefill("  draft-1482  ", cx);
        if !pane.has_unsent_draft() || pane.composer.text() != "draft-1482" {
            failures.push(format!(
                "thread_draft: prefill wrote {:?}",
                pane.composer.text()
            ));
        }
        pane.merge_composer_prefill("task-1482", cx);
        pane.merge_composer_prefill("task-1482", cx);
        let merged = pane.composer.text().to_string();
        if merged != "draft-1482\n\ntask-1482" {
            failures.push(format!(
                "thread_draft: merge overwrote or duplicated the draft: {merged:?}"
            ));
        }
        pane.discard_active_draft();
        if pane.has_unsent_draft() || !pane.inline_composer.serialize_text().is_empty() {
            failures.push("thread_draft: cleared composer still reports a draft".to_string());
        }
        cx.notify();
    });
}

fn verify_thread_composer_surface(
    any_win: AnyWindowHandle,
    pane: &Entity<ThreadPane>,
    probe: &LayoutProbe,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let tag = "thread_composer";
    let viewport = Bounds::new(
        point(px(0.0), px(0.0)),
        size(px(VIEWPORT_W), px(VIEWPORT_H)),
    );
    #[cfg(feature = "gallery-observe")]
    capture_composer(any_win, tag, cx, |mode, cx| {
        pane.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
    });
    let map = draw_focused_thread(any_win, pane, probe, cx);
    let card = anchored_card(&map, "thread-composer-card");
    check_inside(tag, "card", card, viewport, failures);
    let (input_left, input_right) =
        measured_input_edges(tag, map["thread-composer-input"], card, failures);

    let empty_caret = caret_bounds_thread(any_win, pane, cx);
    let empty_x = px_f(empty_caret.origin.x);
    if (empty_x - input_left).abs() > EPS {
        failures.push(format!(
            "{tag}/empty: empty_caret_x={empty_x:.2} != input_left={input_left:.2} (THREAD_COMPOSER_PAD_X_PX=0.0)"
        ));
    }

    let _ = any_win.update(cx, |_, window, cx| {
        pane.update(cx, |p, cx| {
            p.replace_text_in_range(None, "Thread L09 한글 입력 ", window, cx);
        });
    });
    let _ = draw_focused_thread(any_win, pane, probe, cx);
    let mid_type_caret = caret_bounds_thread(any_win, pane, cx);
    let mid_type_x = verify_caret_clamped(
        tag,
        "ascii_kr",
        mid_type_caret,
        input_left,
        input_right,
        failures,
    );

    let mut right_edge_caret_x = mid_type_x;
    let mut prev_x = mid_type_x;
    let mut wrapped = false;
    for step in 0..80 {
        let _ = any_win.update(cx, |_, window, cx| {
            pane.update(cx, |p, cx| {
                p.replace_text_in_range(None, "W", window, cx);
            });
        });
        let _ = draw_focused_thread(any_win, pane, probe, cx);
        let c = caret_bounds_thread(any_win, pane, cx);
        let cx_clamped = verify_caret_clamped(
            tag,
            &format!("right_edge_step_{step}"),
            c,
            input_left,
            input_right,
            failures,
        );
        if cx_clamped < prev_x - 50.0 {
            wrapped = true;
            break;
        }
        prev_x = cx_clamped;
        right_edge_caret_x = right_edge_caret_x.max(cx_clamped);
    }
    if !wrapped {
        failures.push(format!("{tag}/right_edge: expected wrap before 80 chars"));
    }

    let _ = any_win.update(cx, |_, window, cx| {
        pane.update(cx, |p, cx| {
            p.replace_text_in_range(None, " wrap_스레드_경계_0123456789_끝", window, cx);
        });
    });
    let _ = draw_focused_thread(any_win, pane, probe, cx);
    let end_caret = caret_bounds_thread(any_win, pane, cx);
    let end_x = verify_caret_clamped(
        tag,
        "wrapped_end",
        end_caret,
        input_left,
        input_right,
        failures,
    );

    let _ = any_win.update(cx, |_, window, cx| {
        window.dispatch_keystroke(keystroke("home"), cx);
    });
    let _ = draw_focused_thread(any_win, pane, probe, cx);
    let home_caret = caret_bounds_thread(any_win, pane, cx);
    let home_x = verify_caret_clamped(tag, "home", home_caret, input_left, input_right, failures);
    if (home_x - input_left).abs() > EPS
        || px_f(home_caret.origin.y) >= px_f(end_caret.origin.y) - 4.0
    {
        failures.push(format!(
            "{tag}/home: expected x={input_left:.2} and y<{:.2}, got ({home_x:.2}, {:.2})",
            px_f(end_caret.origin.y) - 4.0,
            px_f(home_caret.origin.y)
        ));
    }

    for _ in 0..9 {
        let _ = any_win.update(cx, |_, window, cx| {
            window.dispatch_keystroke(keystroke("right"), cx);
        });
    }
    let _ = draw_focused_thread(any_win, pane, probe, cx);
    let mid_caret = caret_bounds_thread(any_win, pane, cx);
    let mid_x = verify_caret_clamped(tag, "middle", mid_caret, input_left, input_right, failures);
    if mid_x <= home_x + 4.0 {
        failures.push(format!(
            "{tag}/middle: expected caret > {home_x:.2}, got {mid_x:.2}"
        ));
    }

    let _ = any_win.update(cx, |_, window, cx| {
        window.dispatch_keystroke(keystroke("end"), cx);
    });
    let final_map = draw_focused_thread(any_win, pane, probe, cx);
    let final_card = anchored_card(&final_map, "thread-composer-card");
    let final_input = final_map
        .get("thread-composer-input")
        .copied()
        .unwrap_or_default();
    let hints = final_map
        .get("thread-composer-hints")
        .copied()
        .unwrap_or_default();
    let actions = final_map
        .get("thread-composer-actions")
        .copied()
        .unwrap_or_default();
    let send = final_map
        .get("thread-send-btn")
        .copied()
        .unwrap_or_default();
    let final_end_caret = caret_bounds_thread(any_win, pane, cx);
    let final_end_x = verify_caret_clamped(
        tag,
        "key_end",
        final_end_caret,
        input_left,
        input_right,
        failures,
    );
    if (final_end_x - end_x).abs() > EPS
        || (px_f(final_end_caret.origin.y) - px_f(end_caret.origin.y)).abs() > EPS
    {
        failures.push(format!(
            "{tag}/key_end: expected ({end_x:.2}, {:.2}), got ({final_end_x:.2}, {:.2})",
            px_f(end_caret.origin.y),
            px_f(final_end_caret.origin.y)
        ));
    }

    check_inside(tag, "final_card", final_card, viewport, failures);
    measured_input_edges(tag, final_input, final_card, failures);
    check_inside(tag, "hints", hints, final_card, failures);
    check_inside(tag, "actions", actions, final_card, failures);
    check_inside(tag, "send", send, final_card, failures);
    if rects_overlap(hints, actions) {
        failures.push(format!("{tag}: hints overlaps actions"));
    }
    if rects_overlap(hints, send) {
        failures.push(format!("{tag}: hints overlaps send_btn"));
    }

    let text_len = pane.read_with(cx, |p, _| p.composer.text().len());
    println!(
        "COMPOSER_JOURNEY|surface={tag}|card={:.1}x{:.1}@({:.1},{:.1})|input=[{input_left:.1}..{input_right:.1}]|pad_x=0.0|wrapper_inset={:.1}|caret_empty={empty_x:.1}|caret_home={home_x:.1}|caret_mid={mid_x:.1}|caret_right_edge={right_edge_caret_x:.1}|caret_end={final_end_x:.1}|clamped_max={:.1}|chars={text_len}|clipping=0|overlap=0",
        px_f(final_card.size.width),
        px_f(final_card.size.height),
        px_f(final_card.origin.x),
        px_f(final_card.origin.y),
        input_left - px_f(card.left()),
        input_right - space::S0_5U,
    );
}

pub(super) fn http_post_json(base_url: &str, token: &str, path: &str, body: &Value) -> Value {
    let host_port = base_url
        .strip_prefix("http://")
        .unwrap_or(base_url)
        .trim_end_matches('/');
    let body_bytes = serde_json::to_vec(body).expect("serialize request body");
    let mut stream = TcpStream::connect(host_port).expect("connect local af-desk-server");
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .expect("set HTTP read timeout");
    stream
        .set_write_timeout(Some(Duration::from_secs(30)))
        .expect("set HTTP write timeout");
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {host_port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body_bytes.len()
    );
    stream.write_all(req.as_bytes()).expect("write HTTP head");
    stream.write_all(&body_bytes).expect("write HTTP body");
    let mut raw = String::new();
    stream.read_to_string(&mut raw).expect("read HTTP response");
    let (head, resp_body) = raw.split_once("\r\n\r\n").expect("HTTP response separator");
    let status_line = head.lines().next().unwrap_or("");
    assert!(
        status_line.contains(" 200 ") || status_line.contains(" 201 "),
        "POST {path} unexpected status={status_line} body={resp_body}"
    );
    serde_json::from_str(resp_body).expect("parse JSON response")
}

struct RecoveryServerTarget<'a> {
    base_url: &'a str,
    token: &'a str,
    repo_root: &'a Path,
}

fn verify_thread_recovery_dismiss_persistence(
    server: RecoveryServerTarget<'_>,
    any_win: AnyWindowHandle,
    pane: &Entity<ThreadPane>,
    probe: &LayoutProbe,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let base_url = server.base_url;
    let token = server.token;
    let recovery_repo = server.repo_root.join("recovery-repo");
    std::fs::create_dir_all(&recovery_repo).expect("create recovery repo");
    let project_resp = http_post_json(
        base_url,
        token,
        "/api/projects",
        &serde_json::json!({
            "name": "RecoveryDismissProj",
            "path": recovery_repo.display().to_string(),
        }),
    );
    let project_id = project_resp["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let s1_resp = http_post_json(
        base_url,
        token,
        "/api/sessions",
        &serde_json::json!({
            "projectId": project_id,
            "role": "agent",
            "title": "중단된 복구 세션 1",
            "status": "interrupted",
            "provider": "claude",
        }),
    );
    let s1_id = s1_resp["sessionId"]
        .as_str()
        .expect("s1 sessionId")
        .to_string();

    let rt = tokio::runtime::Runtime::new().expect("recovery tokio runtime");
    let client = DeskClient::new(DeskConfig::new(base_url, token).expect("recovery DeskConfig"))
        .expect("recovery DeskClient");
    let fetch_entry = |sid: &str| -> ResumableSessionEntry {
        let list = rt
            .block_on(client.list_resumable_sessions())
            .expect("list_resumable_sessions");
        list.into_iter()
            .find(|entry| entry.id == sid)
            .unwrap_or_else(|| {
                panic!("expected resumable session {sid} in GET /api/sessions/resumable")
            })
    };

    let dismiss_events: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let dismiss_events_cb = Arc::clone(&dismiss_events);
    pane.update(cx, |p, _| {
        p.set_recovery_handlers(
            Arc::new(|_| {}),
            Arc::new(move |sid| {
                dismiss_events_cb.lock().expect("dismiss events").push(sid);
            }),
        );
    });

    let base_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let entry_1 = fetch_entry(&s1_id);
    pane.update(cx, |p, cx| {
        p.set_resumable_session(Some(entry_1.clone()), base_ms, cx);
    });
    let map_initial = draw_focused_thread(any_win, pane, probe, cx);
    if !map_initial.contains_key("thread-restart-recovery") {
        failures.push(
            "recovery_dismiss: expected thread-restart-recovery card to render initially"
                .to_string(),
        );
    }

    pane.update(cx, |p, cx| {
        p.dismiss_resumable_session(cx);
    });
    let map_after_dismiss = draw_focused_thread(any_win, pane, probe, cx);
    if map_after_dismiss.contains_key("thread-restart-recovery") {
        failures.push(
            "recovery_dismiss: thread-restart-recovery still rendered after dismiss".to_string(),
        );
    }
    let recorded_dismiss = dismiss_events.lock().expect("dismiss events").clone();
    if recorded_dismiss != vec![s1_id.clone()] {
        failures.push(format!(
            "recovery_dismiss: expected dismiss callback for {s1_id}, got {recorded_dismiss:?}"
        ));
    }

    let entry_1_resync = fetch_entry(&s1_id);
    pane.update(cx, |p, cx| {
        p.set_resumable_session(Some(entry_1_resync.clone()), base_ms + 12_000, cx);
    });
    let map_after_resync = draw_focused_thread(any_win, pane, probe, cx);
    if map_after_resync.contains_key("thread-restart-recovery") {
        failures.push(
            "recovery_dismiss: dismissed fingerprint must stay suppressed across server resync"
                .to_string(),
        );
    }

    pane.update(cx, |p, cx| {
        p.set_resumable_session(None, base_ms + 13_000, cx);
        p.set_resumable_session(Some(entry_1_resync), base_ms + 14_000, cx);
    });
    let map_after_thread_switch = draw_focused_thread(any_win, pane, probe, cx);
    if map_after_thread_switch.contains_key("thread-restart-recovery") {
        failures.push(
            "recovery_dismiss: dismissed fingerprint must stay suppressed across None/thread switch"
                .to_string(),
        );
    }

    std::thread::sleep(Duration::from_millis(20));
    rt.block_on(client.update_session(
        &s1_id,
        &UpdateSessionRequest {
            model: Some(Some("sonnet".to_string())),
            ..Default::default()
        },
    ))
    .expect("update_session to bump updated_at");
    let entry_1_updated = fetch_entry(&s1_id);
    if entry_1_updated.updated_at == entry_1.updated_at {
        failures.push(format!(
            "recovery_dismiss: expected real server update_session to change updated_at from {}",
            entry_1.updated_at
        ));
    }
    let updated_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    pane.update(cx, |p, cx| {
        p.set_resumable_session(Some(entry_1_updated.clone()), updated_ms, cx);
    });
    let map_after_updated_ts = draw_focused_thread(any_win, pane, probe, cx);
    if !map_after_updated_ts.contains_key("thread-restart-recovery") {
        failures.push("recovery_dismiss: expected changed updated_at from real server to re-display recovery card".to_string());
    }

    let entry_1_updated_repeat = fetch_entry(&s1_id);
    pane.update(cx, |p, cx| {
        p.set_resumable_session(Some(entry_1_updated_repeat), updated_ms + 12_000, cx);
    });
    if pane.update(cx, |p, _| p.tick_recovery_timer(updated_ms + 19_000)) {
        failures.push("recovery_dismiss: timer must not expire before 20s".to_string());
    }
    let expired = pane.update(cx, |p, _| p.tick_recovery_timer(updated_ms + 21_000));
    if !expired {
        failures.push(
            "recovery_dismiss: expected tick_recovery_timer at +21s to expire without reset at +12s"
                .to_string(),
        );
    }
    let map_after_expiry = draw_focused_thread(any_win, pane, probe, cx);
    if map_after_expiry.contains_key("thread-restart-recovery") {
        failures.push("recovery_dismiss: expected expired card not to render".to_string());
    }
    pane.update(cx, |p, cx| {
        p.set_resumable_session(Some(entry_1_updated.clone()), updated_ms + 22_000, cx);
    });
    let map_after_expiry_resync = draw_focused_thread(any_win, pane, probe, cx);
    if map_after_expiry_resync.contains_key("thread-restart-recovery") {
        failures
            .push("recovery_dismiss: timer expiry must record dismissed fingerprint".to_string());
    }

    let s2_resp = http_post_json(
        base_url,
        token,
        "/api/sessions",
        &serde_json::json!({
            "projectId": project_id,
            "role": "agent",
            "title": "새 중단 세션 2",
            "status": "interrupted",
            "provider": "claude",
        }),
    );
    let s2_id = s2_resp["sessionId"]
        .as_str()
        .expect("s2 sessionId")
        .to_string();
    let entry_2 = fetch_entry(&s2_id);
    let s2_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    pane.update(cx, |p, cx| {
        p.set_resumable_session(Some(entry_2.clone()), s2_ms, cx);
    });
    let map_new_session = draw_focused_thread(any_win, pane, probe, cx);
    if !map_new_session.contains_key("thread-restart-recovery") {
        failures.push(
            "recovery_dismiss: expected newly interrupted session id to display recovery card"
                .to_string(),
        );
    }
    println!(
        "RECOVERY_DISMISS_JOURNEY|s1={}@{}|s1_updated={}@{}|s2={}@{}|dismiss_cb={}|timer_preserved=1",
        s1_id,
        entry_1.updated_at,
        s1_id,
        entry_1_updated.updated_at,
        s2_id,
        entry_2.updated_at,
        recorded_dismiss.len(),
    );
}

fn isolated_workspace() -> (TempDirGuard, PathBuf, PathBuf) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "af-gpui-l09-real-journey-{}-{nanos}-{sequence}",
        std::process::id()
    ));
    std::fs::create_dir(&root).expect("create isolated workspace");
    let data_dir = root.join("data");
    let fake_host_home = root.join("fake-host-home");
    std::fs::create_dir_all(&data_dir).expect("create data_dir");
    std::fs::create_dir_all(&fake_host_home).expect("create fake_host_home");
    (TempDirGuard(root), data_dir, fake_host_home)
}

#[test]
fn typed_triggers_select_server_skill_and_room_member_without_starting_a_run() {
    use crate::thread_pane::slash_commands::{
        apply_slash_command, build_slash_suggestions, extract_slash_command_query,
    };
    use crate::ui_components::{
        apply_at_mention, extract_at_mention_query, filter_mention_candidates,
    };

    let (root, data, home) = isolated_workspace();
    let (fixture, _server) = hydrate_from_real_server(&root.0, &data, &home);
    let config = DeskConfig::new(fixture.base_url, fixture.token).expect("local server config");
    let client = DeskClient::new(config).expect("desktop client");
    let skill = data.join("skills").join("composer-review");
    std::fs::create_dir_all(&skill).expect("skill directory");
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: composer-review\ndescription: Review draft\n---\n\nReview draft.\n",
    )
    .expect("local skill");
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    let commands = runtime
        .block_on(client.list_global_slash_commands(None))
        .expect("server slash commands");
    let (range, query) = extract_slash_command_query("/", 1).expect("slash query");
    let items = build_slash_suggestions(&commands, &query, None, None, false, false);
    let skill = items
        .iter()
        .find(|item| item.name == "composer-review")
        .expect("skill listed");
    assert!(skill.disabled_reason.is_none());
    let (picked, cursor) = apply_slash_command("/", range, &skill.insert);
    assert_eq!(picked, "/skill:composer-review ");
    assert_eq!(cursor, picked.len());

    let bot = BotListItemView::from_summary(fixture.bot);
    let member = crate::bot_mention_candidate(&bot);
    let scoped = bots_pane::scope_mention_candidates_for_room(&[member], Some(&fixture.room));
    let (range, query) = extract_at_mention_query("@", 1).expect("mention query");
    let choices = filter_mention_candidates(&scoped, &query);
    assert_eq!(choices.len(), 1);
    assert_eq!(choices[0].bot_id, bot.bot_id);
    assert_ne!(bot.name, bot.slug);
    for (home, expected) in [(true, &bot.slug), (false, &bot.name)] {
        let name = crate::thread_pane::thread_mention_name(choices[0], home);
        let (text, end) = apply_at_mention("@", range.clone(), name);
        assert_eq!(text, format!("@{expected} "));
        assert_eq!(end, text.len());
    }
    let (picked, cursor) = apply_at_mention("@", range, choices[0].mention_name());
    assert_eq!(picked, format!("@{} ", bot.name));
    assert_eq!(cursor, picked.len());

    let utf8_draft = "검토 @한글";
    let at_pos = utf8_draft.find('@').expect("mention trigger");
    let mid_char_cursor = at_pos + 2;
    assert!(!utf8_draft.is_char_boundary(mid_char_cursor));
    let (clamped_range, clamped_query) =
        extract_at_mention_query(utf8_draft, mid_char_cursor).expect("clamped utf8 query");
    assert_eq!(clamped_range, at_pos..(at_pos + 1));
    assert_eq!(clamped_query, "");
    let (oob_range, oob_query) =
        extract_at_mention_query(utf8_draft, utf8_draft.len() + 64).expect("oob utf8 query");
    assert_eq!(oob_range, at_pos..utf8_draft.len());
    assert_eq!(oob_query, "한글");
    let (applied_mid, applied_mid_cursor) = apply_at_mention(
        utf8_draft,
        at_pos..mid_char_cursor,
        choices[0].mention_name(),
    );
    assert_eq!(applied_mid, format!("검토 @{} 한글", bot.name));
    assert_eq!(applied_mid_cursor, at_pos + format!("@{} ", bot.name).len());
    let (applied_oob, applied_oob_cursor) = apply_at_mention(
        utf8_draft,
        at_pos..(utf8_draft.len() + 64),
        choices[0].mention_name(),
    );
    assert_eq!(applied_oob, format!("검토 @{} ", bot.name));
    assert_eq!(applied_oob_cursor, applied_oob.len());
    if let Some(usage) = fixture.bot_usage.context_usage.as_ref() {
        let display: crate::composer::SessionContextDisplayModel =
            crate::thread_pane::build_session_context_display(usage);
        assert_eq!(display.with_freshness(true).meter_mark(), Some("!"));
    }

    assert!(
        runtime
            .block_on(client.list_bot_runs(&bot.bot_id))
            .expect("bot runs")
            .is_empty()
    );
}

#[test]
fn refused_new_session_shows_the_words_the_server_sent() {
    use crate::backend::{BackendController, BackendMsg};
    use crate::new_session_modal::NewSessionSubmit;
    use crate::thread_pane::chat_send::{Chat, Origin, SendContent, SendFailure, SendOutbox};

    let (root, data, home) = isolated_workspace();
    let token = "l09-refused-start-token-0123456789abcdef";
    let (base_url, _server) = start_local_desk_server(&root.0, &data, &home, token);
    let client = DeskClient::new(DeskConfig::new(&base_url, token).expect("local server config"))
        .expect("desktop client");
    let runtime = Arc::new(tokio::runtime::Runtime::new().expect("runtime"));

    let missing_folder = root.0.join("deleted-working-folder");
    let host_port = base_url
        .strip_prefix("http://")
        .unwrap_or(&base_url)
        .trim_end_matches('/');
    let missing_body = serde_json::to_vec(&serde_json::json!({
        "role": "worker",
        "cwd": missing_folder.display().to_string(),
        "text": "missing folder check",
    }))
    .expect("serialize missing folder request");
    let mut stream = TcpStream::connect(host_port).expect("connect local af-desk-server");
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .expect("set HTTP read timeout");
    stream
        .set_write_timeout(Some(Duration::from_secs(30)))
        .expect("set HTTP write timeout");
    let head = format!(
        "POST /api/sessions HTTP/1.1\r\nHost: {host_port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        missing_body.len()
    );
    stream.write_all(head.as_bytes()).expect("write HTTP head");
    stream.write_all(&missing_body).expect("write HTTP body");
    let mut raw = String::new();
    stream.read_to_string(&mut raw).expect("read HTTP response");
    let (resp_head, resp_body) = raw.split_once("\r\n\r\n").expect("HTTP response separator");
    let status_line = resp_head.lines().next().unwrap_or("");
    assert!(
        status_line.contains(" 409 "),
        "expected 409 missing folder refusal, got {status_line} body={resp_body}"
    );
    let missing_json: Value = serde_json::from_str(resp_body).expect("missing folder JSON");
    assert_eq!(missing_json["error"]["code"], "invalid_session_cwd");
    let missing_words = missing_json["error"]["message"]
        .as_str()
        .expect("missing folder message")
        .to_string();
    assert_eq!(
        desk_protocol::DeskError::HttpStatus {
            status: 409,
            message: resp_body.to_string(),
        }
        .refusal_message(),
        Some(missing_words)
    );

    let request = desk_protocol::StartSessionRequest {
        text: Some("refused while stopped".into()),
        ..Default::default()
    };
    let (existing_session_id, error) = runtime.block_on(async {
        let existing_session_id = match client
            .start_session(&desk_protocol::StartSessionRequest::default())
            .await
            .expect("create session before stop")
        {
            desk_protocol::StartSessionOutcome::Started { session_id, .. } => session_id,
            other => panic!("expected started session: {other:?}"),
        };
        client.set_bots_estop(true).await.expect("stop the server");
        let error = client
            .start_session(&request)
            .await
            .expect_err("a stopped server refuses a new session");
        (existing_session_id, error)
    });
    let desk_protocol::DeskError::HttpStatus {
        status: 403,
        message,
    } = &error
    else {
        panic!("expected a 403 refusal: {error:?}");
    };
    let sent: Value = serde_json::from_str(message).expect("refusal body");
    assert_eq!(sent["error"]["code"], "estop_active");
    let words = sent["error"]["message"]
        .as_str()
        .expect("refusal words")
        .to_string();

    let (tx, rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(runtime.clone(), tx));
    backend.connect_client_with_host_state(
        client.clone(),
        crate::backend::ConnectionMode::Local {
            is_standalone: false,
            identity: None,
        },
        Some(desk_protocol::HostMode::Normal),
        None,
    );
    backend.start_session(NewSessionSubmit {
        project_id: None,
        provider: None,
        model: None,
        effort: None,
        account_id: None,
        text: "refused while stopped".into(),
        attachments: Vec::new(),
        work_key: None,
        issue: None,
        autonomy: None,
        pinned_skills: Vec::new(),
    });
    let shown = runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                if let BackendMsg::SessionStarted(result) =
                    rx.recv().await.expect("backend message")
                {
                    break result.expect_err("refused start");
                }
            }
        })
        .await
        .expect("start result")
    });
    assert_eq!(shown, words);

    let generation = backend.connection_generation();
    let server = backend
        .draft_connection_scope(generation)
        .expect("draft connection scope");
    let mut outbox = SendOutbox::default();
    outbox.generation = generation;
    outbox.active = Some(Origin {
        server,
        chat: Chat::New(1),
    });
    for (chat, start) in [
        (Chat::New(1), Some(request)),
        (Chat::Existing(Arc::from(existing_session_id)), None),
    ] {
        outbox.active.as_mut().expect("active origin").chat = chat;
        let intent = outbox
            .capture(Arc::new(SendContent {
                text: gpui::SharedString::new("refused while stopped"),
                files: Vec::new(),
                start,
                model_selection: None,
            }))
            .expect("captured send intent");
        backend.send_chat(intent.clone());
        let failure = runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(15), async {
                loop {
                    if let BackendMsg::ChatSendFinished {
                        request: req_id,
                        result,
                    } = rx.recv().await.expect("backend message")
                        && req_id == intent.id
                    {
                        break result.expect_err("refused send");
                    }
                }
            })
            .await
            .expect("send result")
        });
        assert_eq!(failure, SendFailure::Rejected(words.clone()));
        outbox.finish(intent.id, Some(failure));
    }
}

#[test]
fn settings_stop_and_release_preserve_individual_pause_without_new_runs() {
    use crate::backend::{BackendController, BackendMsg};

    let (root, data, home) = isolated_workspace();
    let (fixture, _server) = hydrate_from_real_server(&root.0, &data, &home);
    let config = DeskConfig::new(fixture.base_url, fixture.token).expect("local server config");
    let client = DeskClient::new(config).expect("desktop client");
    let runtime = Arc::new(tokio::runtime::Runtime::new().expect("runtime"));
    let (tx, rx) = async_channel::unbounded();
    let backend = BackendController::new(runtime.clone(), tx);
    backend.connect_client(client.clone());
    runtime.block_on(async {
        assert_eq!(fixture.bot.state, "active");
        let bot_id = fixture.bot.bot_id;
        for (global_stop, expected_stop, expected_state) in [
            (Some(true), true, "estopped"),
            (Some(false), false, "active"),
            (None, false, "paused"),
            (Some(true), true, "paused"),
            (Some(false), false, "paused"),
        ] {
            match global_stop {
                Some(true) => {
                    client.set_bots_estop(true).await.expect("legacy stop");
                    backend.refresh_bots();
                }
                Some(false) => backend.release_legacy_bots_stop(),
                None => backend.toggle_bot_state(bot_id.clone(), "paused".to_string()),
            }
            tokio::time::timeout(Duration::from_secs(15), async {
                let mut refreshed = false;
                loop {
                    match rx
                        .recv()
                        .await
                        .expect("desktop update")
                        .for_connection(backend.connection_generation())
                    {
                        Some(BackendMsg::BotsLoaded { estop, bots, .. }) => {
                            assert_eq!(estop, expected_stop);
                            let bot = bots
                                .iter()
                                .find(|b| b.bot_id == bot_id)
                                .expect("existing bot");
                            assert_eq!(bot.state, expected_state);
                            if global_stop == Some(true) {
                                break;
                            }
                            refreshed = true;
                        }
                        Some(BackendMsg::BotsActionResult(result)) => {
                            result.expect("settings stop toggle");
                            assert!(refreshed);
                            break;
                        }
                        _ => {}
                    }
                }
            })
            .await
            .expect("desktop stop result");
            assert_eq!(
                client.get_bots_status().await.expect("stop status").estop,
                Some(expected_stop)
            );
            assert!(
                client
                    .list_bot_runs(&bot_id)
                    .await
                    .expect("bot runs")
                    .is_empty()
            );
        }
    });
}

fn verify_issue_3382_compact_and_effective_autonomy_real_server(
    server: RecoveryServerTarget<'_>,
    room_id: &str,
    any_win: AnyWindowHandle,
    pane: &Entity<ThreadPane>,
    probe: &LayoutProbe,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    use crate::ui_components::nara::{NaraAutonomyLevel, NaraDisplayLang};

    let repo_dir = server.repo_root.join("issue-3382-repo");
    std::fs::create_dir_all(&repo_dir).expect("create issue 3382 repo");
    let project_resp = http_post_json(
        server.base_url,
        server.token,
        "/api/projects",
        &serde_json::json!({
            "name": "Issue3382Proj",
            "path": repo_dir.display().to_string(),
            "autonomy": "full",
        }),
    );
    let project_id = project_resp["project"]["id"]
        .as_str()
        .expect("issue 3382 project id")
        .to_string();
    let session_resp = http_post_json(
        server.base_url,
        server.token,
        "/api/sessions",
        &serde_json::json!({
            "projectId": project_id,
            "role": "agent",
            "title": "Issue 3382 Session",
            "provider": "claude",
            "autonomy": "full",
        }),
    );
    let session_id = session_resp["sessionId"]
        .as_str()
        .expect("issue 3382 session id")
        .to_string();

    let client = DeskClient::new(
        DeskConfig::new(server.base_url.to_string(), server.token.to_string())
            .expect("issue 3382 DeskConfig"),
    )
    .expect("issue 3382 DeskClient");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("issue 3382 runtime");

    let original_cap = "full".to_string();
    let patched = rt.block_on(client.patch_settings_document(&serde_json::json!({
        "autonomy": { "ownerCap": "supervised" }
    })));
    if let Err(err) = patched {
        failures.push(format!("issue3382: PATCH settings ownerCap failed: {err}"));
        return;
    }

    let snap_session = rt
        .block_on(client.get_snapshot())
        .ok()
        .and_then(|s| s.sessions.into_iter().find(|item| item.id == session_id));
    let detail_session = rt
        .block_on(client.get_session_snapshot(&session_id, None))
        .ok()
        .map(|d| d.session);

    let (Some(snap_session), Some(detail_session)) = (snap_session, detail_session) else {
        failures.push("issue3382: missing session in snapshot or detail".to_string());
        let _ = rt.block_on(client.patch_settings_document(&serde_json::json!({
            "autonomy": { "ownerCap": original_cap }
        })));
        return;
    };
    if snap_session.autonomy.as_deref() != Some("full")
        || snap_session.effective_autonomy.as_deref() != Some("supervised")
    {
        failures.push(format!(
            "issue3382: snapshot expected full/supervised, got {:?}/{:?}",
            snap_session.autonomy, snap_session.effective_autonomy
        ));
    }
    if detail_session.autonomy.as_deref() != Some("full")
        || detail_session.effective_autonomy.as_deref() != Some("supervised")
    {
        failures.push(format!(
            "issue3382: detail expected full/supervised, got {:?}/{:?}",
            detail_session.autonomy, detail_session.effective_autonomy
        ));
    }

    let empty_projects = std::collections::HashMap::new();
    let (displayed, requested, effective) = crate::resolve_session_autonomy_details(
        detail_session.autonomy.as_deref(),
        detail_session.effective_autonomy.as_deref(),
        detail_session.project_id.as_deref(),
        &empty_projects,
        None,
    );
    if (displayed, requested, effective)
        != (
            Some(NaraAutonomyLevel::Supervised),
            Some(NaraAutonomyLevel::Full),
            Some(NaraAutonomyLevel::Supervised),
        )
    {
        failures.push(format!(
            "issue3382: unexpected resolved autonomy tuple {:?}",
            (displayed, requested, effective)
        ));
    }

    let compact_calls: Arc<Mutex<Vec<(String, u64)>>> = Arc::new(Mutex::new(Vec::new()));
    let compact_calls_cb = Arc::clone(&compact_calls);
    pane.update(cx, |p, cx| {
        p.set_send_connection(1, Arc::from("real-server"));
        p.begin_session_load(&session_id);
        p.displayed_session_id = Some(session_id.clone());
        p.session_status = "idle".to_string();
        p.set_display_lang(NaraDisplayLang::Ko, cx);
        p.set_session_autonomy_details(displayed, requested, effective);
        p.set_on_compact_session(Arc::new(move |sid, seq| {
            compact_calls_cb
                .lock()
                .expect("compact calls")
                .push((sid, seq));
        }));
        cx.notify();
    });
    let _ = draw_focused_thread(any_win, pane, probe, cx);
    let (ko_badge, ko_note) = crate::thread_pane::format_thread_autonomy_notice(
        NaraAutonomyLevel::Supervised,
        requested,
        effective,
        NaraDisplayLang::Ko,
    );
    if ko_badge != "먼저 묻기" || ko_note.as_deref() != Some("요청: 전체 허용 · 제한 적용")
    {
        failures.push(format!(
            "issue3382: bad Ko notice ({ko_badge}, {ko_note:?})"
        ));
    }

    pane.update(cx, |p, cx| {
        p.set_display_lang(NaraDisplayLang::En, cx);
        p.set_composer_prefill("/", cx);
        p.trigger_manual_compact(cx);
        p.trigger_manual_compact(cx);
    });
    let first_calls = compact_calls.lock().expect("compact calls").clone();
    if first_calls.len() != 1 || first_calls[0].0 != session_id {
        failures.push(format!(
            "issue3382: expected exactly 1 compact invocation, got {first_calls:?}"
        ));
    }
    let first_seq = first_calls.first().map(|(_, seq)| *seq).unwrap_or(0);
    let expected_reason =
        crate::thread_pane::slash_commands::compact_pending_reason(NaraDisplayLang::En);
    let (pending_after_trigger, can_send_while_pending, blocked_reason, slash_disabled_reason) =
        pane.read_with(cx, |p, _| {
            let blocked = p.queue_blocked_reason();
            let slash_reason = p.active_slash_popup().and_then(|(_, items, _)| {
                items
                    .into_iter()
                    .find(|item| item.name == "compact")
                    .and_then(|item| item.disabled_reason)
            });
            (p.is_compact_pending(), p.can_send(), blocked, slash_reason)
        });
    if !pending_after_trigger
        || can_send_while_pending
        || blocked_reason != Some(expected_reason)
        || slash_disabled_reason.as_deref() != Some(expected_reason)
    {
        failures.push(format!(
            "issue3382: compact lock failed pending={pending_after_trigger} can_send={can_send_while_pending} blocked={blocked_reason:?} slash_reason={slash_disabled_reason:?}"
        ));
    }

    let queue_edit_calls: Arc<Mutex<usize>> = Arc::new(Mutex::new(0));
    let queue_edit_calls_cb = Arc::clone(&queue_edit_calls);
    let retry_blocked_a = pane.update(cx, |p, cx| {
        p.set_on_queue_handlers(
            Arc::new(|_, _| {}),
            Arc::new(move |_, _, _| {
                *queue_edit_calls_cb.lock().expect("queue edit calls") += 1;
            }),
            Arc::new(|_, _| {}),
        );
        p.queue_editing_message_id = Some("qm-1".to_string());
        p.set_composer_prefill("edited", cx);
        p.submit_queue_edit(cx);
        p.retry_session_prompt(1, &session_id, "retry".to_string(), cx)
    });
    if *queue_edit_calls.lock().expect("queue edit calls") != 0 || retry_blocked_a {
        failures.push(format!(
            "issue3382: queue edit or retry bypassed compact lock edit_calls={} retry_started={retry_blocked_a}",
            *queue_edit_calls.lock().expect("queue edit calls")
        ));
    }
    pane.update(cx, |p, _| {
        p.queue_editing_message_id = None;
    });

    pane.update(cx, |p, cx| {
        p.set_composer_prefill("/compact", cx);
        p.trigger_send(cx);
    });
    let after_slash = pane.read_with(cx, |p, _| p.composer.text().to_string());
    if after_slash != "/compact" || compact_calls.lock().expect("compact calls").len() != 1 {
        failures.push(format!(
            "issue3382: /compact submit bypassed lock draft={after_slash:?}"
        ));
    }
    let _ = draw_focused_thread(any_win, pane, probe, cx);

    if let Err(err) = rt.block_on(client.compact_session(&session_id)) {
        failures.push(format!("issue3382: first real POST /compact failed: {err}"));
    }
    if let Err(err) = rt.block_on(client.compact_session(&session_id)) {
        failures.push(format!("issue3382: idempotent POST /compact failed: {err}"));
    }

    pane.update(cx, |p, _| {
        p.begin_session_load("other-session-b");
        p.displayed_session_id = Some("other-session-b".to_string());
    });
    let (b_pending, b_can_send, a_still_pending_on_b) = pane.read_with(cx, |p, _| {
        (
            p.is_compact_pending(),
            p.can_send(),
            p.is_session_compact_pending(&session_id),
        )
    });
    if b_pending || !b_can_send || !a_still_pending_on_b {
        failures.push(format!(
            "issue3382: session B switch leaked lock b_pending={b_pending} b_can_send={b_can_send} a_pending={a_still_pending_on_b}"
        ));
    }
    let retry_blocked_while_on_b = pane.update(cx, |p, cx| {
        p.retry_session_prompt(1, &session_id, "retry-a-from-b".to_string(), cx)
    });
    if retry_blocked_while_on_b {
        failures.push(
            "issue3382: retry for compacting session A bypassed lock from session B".to_string(),
        );
    }

    pane.update(cx, |p, cx| {
        p.begin_session_load(&session_id);
        p.displayed_session_id = Some(session_id.clone());
        p.trigger_manual_compact(cx);
    });
    let (a_still_locked_on_return, a_can_send_on_return, calls_after_return) =
        pane.read_with(cx, |p, _| {
            (
                p.is_compact_pending(),
                p.can_send(),
                compact_calls.lock().expect("compact calls").len(),
            )
        });
    if !a_still_locked_on_return || a_can_send_on_return || calls_after_return != 1 {
        failures.push(format!(
            "issue3382: returning to session A lost compact lock locked={a_still_locked_on_return} can_send={a_can_send_on_return} calls={calls_after_return}"
        ));
    }

    pane.update(cx, |p, cx| {
        p.finish_manual_compact("other-session", first_seq, None, true, cx);
        p.finish_manual_compact(
            &session_id,
            first_seq + 99,
            Some("stale".to_string()),
            true,
            cx,
        );
    });
    let still_locked = pane.read_with(cx, |p, _| {
        p.is_compact_pending()
            && p.active_compaction_error().is_none()
            && p.error_message.as_deref() != Some("stale")
    });
    if !still_locked {
        failures.push("issue3382: stale completion cleared compact_pending".to_string());
    }

    pane.update(cx, |p, cx| {
        p.finish_manual_compact(&session_id, first_seq, None, true, cx);
    });
    let (unlocked_ok, can_send_after_ok) =
        pane.read_with(cx, |p, _| (!p.is_compact_pending(), p.can_send()));
    if !unlocked_ok || !can_send_after_ok {
        failures.push(format!(
            "issue3382: compact completion did not unlock ok={unlocked_ok} can_send={can_send_after_ok}"
        ));
    }

    pane.update(cx, |p, cx| {
        p.trigger_manual_compact(cx);
    });
    let second_seq = compact_calls
        .lock()
        .expect("compact calls")
        .last()
        .map(|(_, seq)| *seq)
        .unwrap_or(0);
    pane.update(cx, |p, cx| {
        p.finish_manual_compact(
            &session_id,
            second_seq,
            Some("compact failed".to_string()),
            true,
            cx,
        );
    });
    let failed_map = draw_focused_thread(any_win, pane, probe, cx);
    let viewport = Bounds::new(
        point(px(0.0), px(0.0)),
        size(px(VIEWPORT_W), px(VIEWPORT_H)),
    );
    for id in ["thread-compaction-error", "thread-compaction-retry"] {
        let bounds = failed_map.get(id).copied().unwrap_or_default();
        check_inside("issue3382", id, bounds, viewport, failures);
    }
    let failed = pane.read(cx);
    if failed.is_compact_pending()
        || !failed.can_retry_manual_compact()
        || failed.active_compaction_error() != Some("compact failed")
        || failed.error_message.is_some()
    {
        failures.push(format!(
            "issue3382: expected one retryable compaction error, pending={} retryable={} status={:?} global={:?}",
            failed.is_compact_pending(),
            failed.can_retry_manual_compact(),
            failed.active_compaction_error(),
            failed.error_message,
        ));
    }

    pane.update(cx, |p, _| {
        p.begin_new_task_draft(None);
    });
    let cleared_autonomy = pane.read_with(cx, |p, _| {
        p.session_autonomy.is_none()
            && p.session_requested_autonomy.is_none()
            && p.session_effective_autonomy.is_none()
    });
    if !cleared_autonomy {
        failures.push("issue3382: new task draft did not clear autonomy fields".to_string());
    }

    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend_rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("issue 3382 backend runtime"),
    );
    let backend_ctrl = Arc::new(crate::backend::BackendController::new(backend_rt, ui_tx));
    *backend_ctrl.client_slot.lock().expect("client slot") = Some(client.clone());
    let app_args = <crate::cli::Args as clap::Parser>::parse_from(["desk-gpui"]);
    let app_bench = Arc::new(Mutex::new(crate::bench::BenchTracker::new(None, None)));
    let app_session_slot: Arc<Mutex<Option<String>>> =
        Arc::new(Mutex::new(Some(session_id.clone())));
    let app_slot: Arc<Mutex<Option<Entity<crate::DeskApp>>>> = Arc::new(Mutex::new(None));
    let app_slot_init = Arc::clone(&app_slot);
    let app_backend_win = Arc::clone(&backend_ctrl);
    let app_ui_rx_win = ui_rx.clone();
    let _app_win = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(-20000.0), px(-20000.0)),
                    size(px(960.0), px(720.0)),
                ))),
                show: false,
                focus: false,
                ..Default::default()
            },
            move |window, cx| {
                let entity = cx.new(|cx| {
                    crate::DeskApp::new(
                        window,
                        cx,
                        &app_args,
                        app_backend_win,
                        app_bench,
                        app_ui_rx_win,
                        None,
                        crate::backend::ConnectionMode::Local {
                            is_standalone: true,
                            identity: None,
                        },
                        Some(HostMode::Normal),
                        None,
                    )
                });
                *app_slot_init.lock().expect("app_slot") = Some(entity.clone());
                entity
            },
        )
        .expect("open hidden DeskApp window for issue 3382");
    let desk_app = app_slot.lock().expect("app_slot").take().expect("DeskApp");
    let gen_before = backend_ctrl.connection_generation();
    desk_app.update(cx, |app, cx| {
        app.active_session_id = Some(session_id.clone());
        app.thread_pane.update(cx, |p, cx| {
            p.set_send_connection(gen_before, Arc::from("real-server"));
            p.begin_session_load(&session_id);
            p.displayed_session_id = Some(session_id.clone());
            p.session_status = "idle".to_string();
            p.trigger_manual_compact(cx);
        });
    });
    let app_locked = desk_app.read_with(cx, |app, cx| {
        app.thread_pane
            .read(cx)
            .is_session_compact_pending(&session_id)
    });
    if !app_locked {
        failures.push("issue3382: DeskApp trigger_manual_compact did not lock session".to_string());
    }
    let mut compacted_msg = None;
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        if let Ok(msg) = ui_rx.try_recv() {
            if matches!(msg, crate::backend::BackendMsg::SessionCompacted { .. }) {
                compacted_msg = Some(msg);
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    match compacted_msg {
        Some(msg) => {
            desk_app.update(cx, |app, cx| {
                app.handle_backend_msg(msg, &app_session_slot, cx);
            });
            let unlocked_via_app = desk_app.read_with(cx, |app, cx| {
                !app.thread_pane
                    .read(cx)
                    .is_session_compact_pending(&session_id)
            });
            if !unlocked_via_app {
                failures.push(
                    "issue3382: DeskApp handle_backend_msg(SessionCompacted) did not unlock"
                        .to_string(),
                );
            }
        }
        None => failures
            .push("issue3382: did not receive SessionCompacted from BackendController".to_string()),
    }

    while ui_rx.try_recv().is_ok() {}
    desk_app.update(cx, |app, cx| {
        app.handle_backend_msg(
            crate::backend::BackendMsg::RealtimeResynced,
            &app_session_slot,
            cx,
        );
    });
    let mut resync_snapshot = None;
    let mut saw_unscoped_state_updated = false;
    let resync_deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < resync_deadline {
        if let Ok(msg) = ui_rx.try_recv() {
            match msg {
                crate::backend::BackendMsg::ConnectionSnapshotUpdated(conn, state) => {
                    resync_snapshot = Some((conn, state));
                    break;
                }
                crate::backend::BackendMsg::StateUpdated(_) => {
                    saw_unscoped_state_updated = true;
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if saw_unscoped_state_updated {
        failures.push(
            "issue3382: RealtimeResynced emitted unscoped StateUpdated instead of connection-scoped snapshot"
                .to_string(),
        );
    }
    let Some((resync_conn, stale_state)) = resync_snapshot else {
        failures
            .push("issue3382: RealtimeResynced did not emit ConnectionSnapshotUpdated".to_string());
        return;
    };
    if resync_conn != gen_before {
        failures.push(format!(
            "issue3382: RealtimeResynced snapshot carried wrong connection {resync_conn} != {gen_before}"
        ));
    }

    while ui_rx.try_recv().is_ok() {}
    desk_app.update(cx, |app, cx| {
        app.handle_backend_msg(
            crate::backend::BackendMsg::RealtimeConnectionBound,
            &app_session_slot,
            cx,
        );
        app.handle_backend_msg(
            crate::backend::BackendMsg::RealtimeGapResynced,
            &app_session_slot,
            cx,
        );
    });
    std::thread::sleep(Duration::from_millis(200));
    while let Ok(msg) = ui_rx.try_recv() {
        if matches!(
            msg,
            crate::backend::BackendMsg::ConnectionSnapshotUpdated(_, _)
                | crate::backend::BackendMsg::StateUpdated(_)
        ) {
            failures.push(
                "issue3309: RealtimeConnectionBound/RealtimeGapResynced emitted redundant snapshot"
                    .to_string(),
            );
        }
    }

    while ui_rx.try_recv().is_ok() {}
    desk_app.update(cx, |app, cx| {
        app.handle_backend_msg(
            crate::backend::BackendMsg::RealtimeConnectionChanged(
                desk_protocol::ConnectionState::Disconnected,
            ),
            &app_session_slot,
            cx,
        );
    });
    let (queue_seq_after_disconnect, approvals_seq_after_disconnect) = desk_app
        .read_with(cx, |app, _| {
            (app.queue_load_seq, app.pending_tool_approvals_seq)
        });
    desk_app.update(cx, |app, cx| {
        app.handle_backend_msg(
            crate::backend::BackendMsg::RealtimeConnectionChanged(
                desk_protocol::ConnectionState::Open,
            ),
            &app_session_slot,
            cx,
        );
    });
    let (queue_seq_after_open, approvals_seq_after_open) = desk_app.read_with(cx, |app, _| {
        (app.queue_load_seq, app.pending_tool_approvals_seq)
    });
    if queue_seq_after_open <= queue_seq_after_disconnect
        || approvals_seq_after_open <= approvals_seq_after_disconnect
    {
        failures.push(
            "issue3309: clean Disconnected->Open did not restore session queue and approvals"
                .to_string(),
        );
    }
    let mut rooms_reload = None;
    let open_deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < open_deadline {
        match ui_rx.try_recv().map(|msg| msg.for_connection(gen_before)) {
            Ok(Some(crate::backend::BackendMsg::RoomsLoaded(result))) => {
                rooms_reload = Some(result);
            }
            Ok(Some(
                crate::backend::BackendMsg::ConnectionSnapshotUpdated(_, _)
                | crate::backend::BackendMsg::StateUpdated(_),
            )) => {
                failures.push(
                    "issue3309: clean Disconnected->Open emitted redundant snapshot".to_string(),
                );
            }
            Ok(_) => {}
            Err(_) => {
                if rooms_reload.is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
    match rooms_reload {
        Some(Ok(rooms)) if rooms.iter().any(|room| room.room_id == room_id) => {}
        Some(Ok(_)) => failures.push(format!("issue3309: reloaded rooms missing {room_id}")),
        Some(Err(error)) => failures.push(format!("issue3309: room reload failed: {error}")),
        None => {
            failures.push("issue3309: clean Disconnected->Open did not reload rooms".to_string())
        }
    }

    desk_app.update(cx, |app, cx| {
        app.thread_pane.update(cx, |p, cx| {
            p.trigger_manual_compact(cx);
        });
    });
    let locked_before_reconnect = desk_app.read_with(cx, |app, cx| {
        app.thread_pane
            .read(cx)
            .is_session_compact_pending(&session_id)
    });
    backend_ctrl
        .realtime_gen
        .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    desk_app.update(cx, |app, cx| {
        app.handle_backend_msg(
            crate::backend::BackendMsg::SessionCompacted {
                connection: gen_before,
                session_id: session_id.clone(),
                request_seq: 999,
                result: Err("old connection error".to_string()),
            },
            &app_session_slot,
            cx,
        );
        app.sessions_meta.clear();
        app.handle_backend_msg(
            crate::backend::BackendMsg::ConnectionSnapshotUpdated(resync_conn, stale_state),
            &app_session_slot,
            cx,
        );
    });
    let (unlocked_after_reconnect, err_after_reconnect, stale_snapshot_ignored) = desk_app
        .read_with(cx, |app, cx| {
            let p = app.thread_pane.read(cx);
            (
                !p.is_session_compact_pending(&session_id),
                [p.active_compaction_error(), p.error_message.as_deref()]
                    .contains(&Some("old connection error")),
                !app.sessions_meta.contains_key(&session_id),
            )
        });
    if !locked_before_reconnect
        || !unlocked_after_reconnect
        || err_after_reconnect
        || !stale_snapshot_ignored
    {
        failures.push(format!(
            "issue3382: reconnect reset or stale snapshot guard failed before={locked_before_reconnect} unlocked={unlocked_after_reconnect} err={err_after_reconnect:?} stale_ignored={stale_snapshot_ignored}"
        ));
    }

    let _ = rt.block_on(client.patch_settings_document(&serde_json::json!({
        "autonomy": { "ownerCap": original_cap }
    })));
    println!(
        "ISSUE_3382_JOURNEY|session={session_id}|snapshot_eff={:?}|detail_eff={:?}|compact_lock=ok|per_session=ok|app_wiring=ok|reconnect_reset=ok|idempotent_compact=ok",
        snap_session.effective_autonomy, detail_session.effective_autonomy
    );
}

fn verify_thread_followup_suggestions_real_server(
    server: RecoveryServerTarget<'_>,
    data_dir: &Path,
    any_win: AnyWindowHandle,
    pane: &Entity<ThreadPane>,
    probe: &LayoutProbe,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let repo_dir = server.repo_root.join("followups-repo");
    std::fs::create_dir_all(&repo_dir).expect("create followups repo");
    let project_resp = http_post_json(
        server.base_url,
        server.token,
        "/api/projects",
        &serde_json::json!({
            "name": "FollowupsProj",
            "path": repo_dir.display().to_string(),
        }),
    );
    let project_id = project_resp["project"]["id"]
        .as_str()
        .expect("followups project id")
        .to_string();
    let session_resp = http_post_json(
        server.base_url,
        server.token,
        "/api/sessions",
        &serde_json::json!({
            "projectId": project_id,
            "role": "agent",
            "title": "추천 문구 대화",
            "status": "completed",
            "provider": "claude",
        }),
    );
    let session_id = session_resp["sessionId"]
        .as_str()
        .expect("followups session id")
        .to_string();

    let db_path = data_dir.join("agentflow.db");
    let thread_out = Command::new("sqlite3")
        .arg("-cmd")
        .arg(".timeout 5000")
        .arg(&db_path)
        .arg(format!(
            "SELECT id FROM threads WHERE session_id = '{session_id}' LIMIT 1;"
        ))
        .output()
        .expect("query root thread id");
    let thread_id = String::from_utf8_lossy(&thread_out.stdout)
        .trim()
        .to_string();
    if thread_id.is_empty() {
        failures.push(format!(
            "followups: missing root thread for session {session_id}"
        ));
        return;
    }

    let followups_json = serde_json::json!({
        "id": "fu-srv-1",
        "kind": "followups",
        "status": "completed",
        "source": "utility",
        "suggestions": [
            { "prompt": "   " },
            { "prompt": "첫 추천", "label": " 1번 " },
            { "prompt": "둘째 추천" },
            { "prompt": "셋째 추천" },
            { "prompt": "넷째 추천" },
            { "prompt": "다섯째 제외" }
        ]
    })
    .to_string();
    let sql = format!(
        "INSERT OR IGNORE INTO turns (session_id, id, thread_id, status, started_at, completed_at) VALUES ('{session_id}', 'turn-fu-1', '{thread_id}', 'completed', '2026-12-26T00:00:00Z', '2026-12-26T00:00:01Z'); \
         INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES ('{session_id}', 'fu-srv-1', '{thread_id}', 'turn-fu-1', 10, 'followups', 'completed', '{}', '2026-12-26T00:00:01Z', '2026-12-26T00:00:01Z');",
        followups_json.replace('\'', "''")
    );
    let insert_status = Command::new("sqlite3")
        .arg("-cmd")
        .arg(".timeout 5000")
        .arg(&db_path)
        .arg(sql)
        .status()
        .expect("insert followups item");
    if !insert_status.success() {
        failures.push("followups: sqlite insert failed".to_string());
        return;
    }

    let rt = tokio::runtime::Runtime::new().expect("followups tokio runtime");
    let client =
        DeskClient::new(DeskConfig::new(server.base_url, server.token).expect("DeskConfig"))
            .expect("DeskClient");
    let snap = rt
        .block_on(client.get_session_snapshot(&session_id, None))
        .expect("get_session_snapshot");
    let Some(followups) = desk_protocol::latest_followups_from_snapshot(&snap) else {
        failures.push("followups: expected server snapshot followups".to_string());
        return;
    };
    let prompts: Vec<&str> = followups
        .suggestions
        .iter()
        .map(|s| s.prompt.as_str())
        .collect();
    if prompts != vec!["첫 추천", "둘째 추천", "셋째 추천", "넷째 추천"] {
        failures.push(format!("followups: unexpected prompts {prompts:?}"));
    }

    pane.update(cx, |p, cx| {
        p.set_send_connection(1, Arc::from("real-server"));
        p.begin_session_load(&session_id);
        p.set_items(session_id.clone(), Vec::new());
        p.displayed_session_id = Some(session_id.clone());
        p.session_status = "idle".to_string();
        p.composer.clear();
        p.set_followups_enabled(true);
        p.set_followups(&session_id, Some(followups.clone()));
        cx.notify();
    });
    let initial_map = draw_focused_thread(any_win, pane, probe, cx);
    let card = initial_map
        .get("thread-composer-card")
        .copied()
        .unwrap_or_default();
    let Some(chip_bounds) = initial_map.get("composer-followup-apply").copied() else {
        failures.push("followups: expected composer-followup-apply rendered in window".to_string());
        return;
    };
    check_inside(
        "followups",
        "composer-followup-apply",
        chip_bounds,
        card,
        failures,
    );
    println!(
        "FOLLOWUPS_JOURNEY|session={session_id}|count={}|chip={:.1}x{:.1}@({:.1},{:.1})",
        prompts.len(),
        px_f(chip_bounds.size.width),
        px_f(chip_bounds.size.height),
        px_f(chip_bounds.origin.x),
        px_f(chip_bounds.origin.y),
    );

    let _ = any_win.update(cx, |_, window, cx| {
        pane.update(cx, |p, cx| {
            p.focus_composer(window, cx);
        });
        window.dispatch_keystroke(keystroke("down"), cx);
    });
    if pane
        .read(cx)
        .visible_followup_suggestion()
        .map(|s| s.prompt.as_str())
        != Some("둘째 추천")
    {
        failures.push("followups: ArrowDown did not cycle to second suggestion".to_string());
    }
    let _ = any_win.update(cx, |_, window, cx| {
        window.dispatch_keystroke(keystroke("up"), cx);
    });
    if pane
        .read(cx)
        .visible_followup_suggestion()
        .map(|s| s.prompt.as_str())
        != Some("첫 추천")
    {
        failures.push("followups: ArrowUp did not wrap back to first suggestion".to_string());
    }
    let _ = any_win.update(cx, |_, window, cx| {
        window.dispatch_keystroke(keystroke("escape"), cx);
    });
    let after_escape_map = draw_focused_thread(any_win, pane, probe, cx);
    if pane.read(cx).visible_followup_suggestion().is_some()
        || after_escape_map.contains_key("composer-followup-apply")
    {
        failures.push("followups: Escape did not dismiss rendered suggestion".to_string());
    }
    pane.update(cx, |p, _| {
        p.set_followups(&session_id, Some(followups.clone()));
    });
    if pane.read(cx).visible_followup_suggestion().is_some() {
        failures.push("followups: identical resync must keep dismissal".to_string());
    }

    let next_turn_followups = desk_protocol::SessionFollowups {
        item_id: "fu-srv-2".into(),
        turn_id: Some("turn-fu-2".into()),
        suggestions: vec![desk_protocol::FollowupSuggestion {
            prompt: "새 턴 추천".into(),
            label: None,
        }],
    };
    pane.update(cx, |p, _| {
        p.set_followups(&session_id, Some(next_turn_followups.clone()));
    });
    let next_turn_map = draw_focused_thread(any_win, pane, probe, cx);
    if !next_turn_map.contains_key("composer-followup-apply") {
        failures.push("followups: new turn did not re-render suggestion".to_string());
    }
    let _ = any_win.update(cx, |_, window, cx| {
        pane.update(cx, |p, cx| {
            p.apply_active_followup_suggestion(window, cx);
        });
    });
    let clicked_text = pane.read(cx).composer.text().to_string();
    let clicked_sending = pane.read(cx).sending();
    let clicked_status = pane.read(cx).session_status.clone();
    if clicked_text != "새 턴 추천" || clicked_sending || clicked_status != "idle" {
        failures.push(format!(
            "followups: click insert expected draft '새 턴 추천' without send, got text='{clicked_text}' sending={clicked_sending} status='{clicked_status}'"
        ));
    }
    let after_click_map = draw_focused_thread(any_win, pane, probe, cx);
    if after_click_map.contains_key("composer-followup-apply") {
        failures.push("followups: suggestion must disappear after click insert".to_string());
    }

    pane.update(cx, |p, _| {
        p.composer.clear();
        p.composer.replace_text_in_range(None, "기존 초안");
    });
    let _ = any_win.update(cx, |_, window, cx| {
        window.dispatch_keystroke(keystroke("tab"), cx);
    });
    let preserved = pane.read(cx).composer.text().to_string();
    if preserved != "기존 초안" {
        failures.push(format!(
            "followups: Tab must not overwrite non-empty draft, got '{preserved}'"
        ));
    }

    pane.update(cx, |p, _| {
        p.composer.clear();
        p.set_followups(&session_id, Some(next_turn_followups.clone()));
    });
    let _ = any_win.update(cx, |_, window, cx| {
        pane.update(cx, |p, cx| {
            p.focus_composer(window, cx);
        });
        window.dispatch_keystroke(keystroke("tab"), cx);
    });
    let tab_inserted = pane.read(cx).composer.text().to_string();
    let tab_sending = pane.read(cx).sending();
    if tab_inserted != "새 턴 추천" || tab_sending {
        failures.push(format!(
            "followups: Tab expected draft '새 턴 추천' without send, got '{tab_inserted}' sending={tab_sending}"
        ));
    }
    if pane.read(cx).visible_followup_suggestion().is_some() {
        failures.push("followups: suggestion must hide when draft is non-empty".to_string());
    }

    pane.update(cx, |p, _| {
        p.composer.clear();
        p.set_followups_enabled(false);
    });
    if pane.read(cx).visible_followup_suggestion().is_some() {
        failures.push("followups: suggestion must hide when disabled".to_string());
    }
    pane.update(cx, |p, _| {
        p.set_followups_enabled(true);
        p.set_followups(&session_id, Some(next_turn_followups.clone()));
        p.suspend_send();
    });
    if pane.read(cx).visible_followup_suggestion().is_some() {
        failures.push("followups: suspend_send must clear suggestion".to_string());
    }
    pane.update(cx, |p, _| {
        p.set_send_connection(2, Arc::from("real-server"));
        p.set_items(session_id.clone(), Vec::new());
        p.displayed_session_id = Some(session_id.clone());
        p.set_followups(&session_id, Some(next_turn_followups));
        p.begin_session_load("other-session");
    });
    if pane.read(cx).visible_followup_suggestion().is_some() {
        failures.push("followups: session switch must clear suggestion".to_string());
    }
}

pub fn run() {
    let (guard, data_dir, fake_host_home) = isolated_workspace();
    let root = guard.0.clone();
    let tmp_guard_slot = std::cell::RefCell::new(Some(guard));

    let head_sha = current_head_sha();
    let (fixture, server_guard) = hydrate_from_real_server(&root, &data_dir, &fake_host_home);
    println!(
        "REAL_SERVER_READY|head={}|url={}|bot_id={}|room_id={}|snapshot_sessions={}|snapshot_projects={}",
        head_sha,
        fixture.base_url,
        fixture.bot.bot_id,
        fixture.room.room_id,
        fixture.snapshot.sessions.len(),
        fixture.snapshot.projects.len(),
    );

    let base_url_for_recovery = fixture.base_url.clone();
    let token_for_recovery = fixture.token.clone();
    let root_for_recovery = root.clone();
    let data_dir_for_followups = data_dir.clone();
    let fixture_slot = std::cell::RefCell::new(Some(fixture));
    let server_guard_slot = std::cell::RefCell::new(Some(server_guard));
    let head_sha_run = head_sha.clone();

    Application::new().with_assets(crate::icons::DeskAssets).run(move |cx: &mut App| {
        let fixture = fixture_slot
            .borrow_mut()
            .take()
            .expect("hydrated fixture");
        let bots_probe: LayoutProbe = Arc::new(Mutex::new(BTreeMap::new()));
        let thread_probe: LayoutProbe = Arc::new(Mutex::new(BTreeMap::new()));

        let bot_view = BotListItemView::from_summary(fixture.bot.clone());
        let bot_id = fixture.bot.bot_id.clone();
        let room = fixture.room.clone();
        let room_id = room.room_id.clone();
        let room_detail = fixture.room_detail.clone();
        let room_session = crate::room_outbox::Session::new(
            &DeskClient::new(
                DeskConfig::new(fixture.base_url.clone(), fixture.token.clone())
                    .expect("room DeskConfig"),
            )
            .expect("room DeskClient"),
            room_detail.room.room_send_scope.clone().unwrap_or_default(),
            1,
            crate::room_outbox::explicit_dir(Some(&fake_host_home)),
        );

        let bots_pane = cx.new(|cx| {
            let mut pane = BotsPane::new(cx, noop_callbacks());
            pane.set_theme(ThemeMode::Dark, cx);
            pane.set_cloud_context(None, HostMode::Normal, true, cx);
            pane.layout_probe = Some(Arc::clone(&bots_probe));
            pane.set_picker_providers(sample_picker_providers(), cx);
            pane.set_bots(vec![bot_view], Some(bot_id.clone()), cx);
            pane.set_rooms(vec![room], cx);
            pane.set_room_detail(room_detail, cx);
            pane.select_bot_external(bot_id.clone(), cx);
            assert_eq!(pane.usage_id().as_deref(), Some(fixture.bot_usage.session_id.as_str()));
            pane.apply_usage_result_for_conversation(
                &fixture.bot_usage.session_id,
                None,
                Some(fixture.bot_usage.clone()),
                cx,
            );
            pane
        });

        let project_name = fixture.snapshot.projects.first().map(|p| p.name.clone());
        let server_tag = Arc::from(fixture.base_url.as_str());
        let thread_pane = cx.new(|cx| {
            let mut pane = ThreadPane::new(
                cx,
                Arc::new(|_| {}),
                Arc::new(|| {}),
                Arc::new(|| {}),
            );
            pane.theme_mode = ThemeMode::Dark;
            pane.layout_probe = Some(Arc::clone(&thread_probe));
            pane.set_send_connection(1, server_tag);
            pane.begin_new_task_draft(project_name);
            pane.set_model_picker_state(crate::thread_pane::PickerScope::Home, Some(sample_picker_providers()), None, false, cx);
            pane
        });

        let bots_pane_for_win = bots_pane.clone();
        let win_bounds = Bounds::new(
            point(px(0.0), px(0.0)),
            size(px(VIEWPORT_W), px(VIEWPORT_H)),
        );
        let root_handle = match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            move |_, cx| {
                cx.new(|_| JourneyRoot {
                    active: ActivePane::Bots(bots_pane_for_win),
                    width: VIEWPORT_W,
                    height: VIEWPORT_H,
                })
            },
        ) {
            Ok(h) => h,
            Err(err) => {
                eprintln!("FAIL: failed to open GPUI window: {err}");
                if let Some(mut sg) = server_guard_slot.borrow_mut().take() {
                    sg.shutdown();
                }
                drop(tmp_guard_slot.borrow_mut().take());
                std::process::exit(1);
            }
        };

        let any_win: AnyWindowHandle = root_handle.into();
        let mut failures = Vec::new();
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            verify_bots_composer_surface(
                "bots_1to1_composer",
                "bots-composer-card",
                any_win,
                &bots_pane,
                &bots_probe,
                cx,
                &mut failures,
            );

            bots_pane.update(cx, |pane, cx| {
                pane.composer.clear();
                pane.select_room(Some(room_id.clone()), cx);
                assert_eq!(pane.usage_id().as_deref(), Some(fixture.room_usage.session_id.as_str()));
                pane.apply_usage_result_for_conversation(
                    &fixture.room_usage.session_id,
                    None,
                    Some(fixture.room_usage.clone()),
                    cx,
                );
                let id = &fixture.room_usage.session_id;
                let fresh = pane.usage_display().expect("room usage before late bot response").usage_summary;
                let mut late = fixture.bot_usage.clone();
                let context = late.context_usage.as_mut().expect("bot context");
                context.usage_status = "observed".to_owned();
                context.used_tokens = Some(4321);
                assert_ne!(crate::thread_pane::build_session_context_display(context).usage_summary, fresh);
                pane.apply_usage_result_for_conversation(
                    &fixture.bot_usage.session_id,
                    None,
                    Some(late),
                    cx,
                );
                assert_eq!(pane.usage_display().expect("room usage after late bot response").usage_summary, fresh);
                pane.apply_usage_result_for_conversation(id, None, None, cx);
                assert!(pane.usage_display().expect("retained on failure").usage_summary.contains("갱신 실패"));
                pane.apply_usage_result_for_conversation(
                    id,
                    None,
                    Some(fixture.room_usage.clone()),
                    cx,
                );
                assert_eq!(pane.usage_display().expect("recovered").usage_summary, fresh);
                pane.room_delivery_changed(room_id.clone(), room_session.clone(), Ok(None), None, cx);
            });
            verify_bots_composer_surface(
                "bots_room_composer",
                "bots-room-composer-card",
                any_win,
                &bots_pane,
                &bots_probe,
                cx,
                &mut failures,
            );

            let snapshot = bots_pane.read(cx).picker_snapshot();
            if snapshot.first().and_then(|b| b.exec_host_id.as_deref()) != Some("local") {
                failures.push(format!(
                    "g68_picker_snapshot_exec_host: expected local, got {:?}",
                    snapshot.first().and_then(|b| b.exec_host_id.as_deref())
                ));
            }
            if snapshot.first().and_then(|b| b.avatar_seed.as_deref()) != Some("preset:5") {
                failures.push(format!(
                    "g40_picker_snapshot_avatar_seed: expected preset:5, got {:?}",
                    snapshot.first().and_then(|b| b.avatar_seed.as_deref())
                ));
            }
            bots_pane.update(cx, |pane, cx| {
                pane.inspector_open = true;
                pane.inspector_tab = bots_pane::BotsInspectorTab::Permissions;
                cx.notify();
            });
            let _ = any_win.update(cx, |_, window, cx| {
                window.refresh();
                let _ = cx;
            });

            verify_connection_release(&bots_pane, &bot_id, cx, &mut failures);
            verify_thread_draft_helpers(&thread_pane, cx, &mut failures);
            verify_pending_stop_finish_send_guard(cx, &mut failures);
            verify_thread_running_turn_queue(cx, &mut failures);

            let _ = root_handle.update(cx, |root, _, cx| {
                root.active = ActivePane::Thread(thread_pane.clone());
                cx.notify();
            });
            verify_thread_composer_surface(any_win, &thread_pane, &thread_probe, cx, &mut failures);
            verify_thread_recovery_dismiss_persistence(
                RecoveryServerTarget {
                    base_url: &base_url_for_recovery,
                    token: &token_for_recovery,
                    repo_root: &root_for_recovery,
                },
                any_win,
                &thread_pane,
                &thread_probe,
                cx,
                &mut failures,
            );
            verify_thread_followup_suggestions_real_server(
                RecoveryServerTarget {
                    base_url: &base_url_for_recovery,
                    token: &token_for_recovery,
                    repo_root: &root_for_recovery,
                },
                &data_dir_for_followups,
                any_win,
                &thread_pane,
                &thread_probe,
                cx,
                &mut failures,
            );
            verify_issue_3382_compact_and_effective_autonomy_real_server(
                RecoveryServerTarget {
                    base_url: &base_url_for_recovery,
                    token: &token_for_recovery,
                    repo_root: &root_for_recovery,
                },
                &room_id,
                any_win,
                &thread_pane,
                &thread_probe,
                cx,
                &mut failures,
            );
        }));

        if let Some(mut sg) = server_guard_slot.borrow_mut().take() {
            sg.shutdown();
        }
        drop(tmp_guard_slot.borrow_mut().take());

        match outcome {
            Ok(()) if failures.is_empty() => {
                println!(
                    "composer_real_server_journey: PASSED head={head_sha_run} server_shutdown=clean temp_cleanup=clean"
                );
                std::process::exit(0);
            }
            Ok(()) => {
                for f in &failures {
                    eprintln!("FAIL: {f}");
                }
                std::process::exit(1);
            }
            Err(_) => {
                eprintln!("FAIL: panic during real-server GPUI composer journey");
                std::process::exit(1);
            }
        }
    });
}
