use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    ConfirmSessionScheduleDraftRequest, CreateBotRequest, CreateRoomRequest,
    CreateSessionScheduleDraftRequest, DeskClient, DeskConfig, DeskError, HostMode,
    InstallOriginRecoveryErrorKind, RoomDetail, SessionScheduleActionRequest, SessionStatus,
    classify_install_origin_recovery_error,
};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, Bounds, Context, Entity, IntoElement,
    ParentElement, Pixels, Render, Styled, Window, WindowBounds, WindowOptions, div, point, px,
    size,
};

use super::composer_real_server_journey::http_post_json;
use crate::bots_pane::{
    BotListItemView, BotsPane, BotsPaneCallbacks, LayoutProbe, room_message_meta,
};
use crate::theme::ThemeMode;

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

const VIEWPORT_W: f32 = 900.0;
const VIEWPORT_H: f32 = 760.0;

struct RealServer {
    child: Child,
    root: PathBuf,
    url: String,
    token: String,
}

impl Drop for RealServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn write_fake_provider(path: &Path) {
    std::fs::write(
        path,
        "#!/bin/sh\n\
         if [ \"$1\" = \"--version\" ]; then echo '2.1.300 (Claude Code)'; exit 0; fi\n\
         if [ \"$1\" = \"auth\" ]; then echo '{\"loggedIn\":true}'; exit 0; fi\n\
         input=$(/bin/cat) || { echo '{\"type\":\"error\",\"error\":{\"code\":\"internal_error\",\"message\":\"stdin read failed\"}}'; exit 1; }\n\
         case \"$* $input\" in\n\
           *ROOM_META_FAIL*)\n\
             echo '{\"type\":\"error\",\"error\":{\"code\":\"internal_error\",\"message\":\"provider failed\"}}'\n\
             exit 1 ;;\n\
         esac\n\
         echo '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"ROOM_META_DONE\",\"session_id\":\"room-meta-1\"}'\n",
    )
    .expect("write fake provider");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .expect("chmod fake provider");
}

fn start_server() -> RealServer {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("af-gpui-room-meta-{}-{nanos}", std::process::id()));
    let (home, lock_dir, data_dir, bin_dir) = (
        root.join("home"),
        root.join("lock"),
        root.join("data"),
        root.join("fake-bin"),
    );
    for dir in [&home, &lock_dir, &data_dir, &bin_dir] {
        std::fs::create_dir_all(dir).expect("mkdir");
    }
    let provider = bin_dir.join("claude");
    write_fake_provider(&provider);
    let token = format!("gpui-room-meta-token-{nanos}");
    let mut child = Command::new(crate::test_server_bin::af_desk_server_bin())
        .env("HOME", &home)
        .env("AFDESK_HOME", &home)
        .env("AFDESK_TEST", "1")
        .env("AFDESK_ISOLATED_BIN_DIR", &bin_dir)
        .env("AFDESK_TEST_PROVIDER_BIN", &provider)
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_TOKEN", &token)
        .args(["--host", "127.0.0.1", "--port", "0"])
        .arg("--lock-home")
        .arg(&lock_dir)
        .arg("--data-dir")
        .arg(&data_dir)
        .arg("--migrations-dir")
        .arg(crate::test_server_bin::migrations_dir())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");
    let mut reader = BufReader::new(child.stdout.take().expect("server stdout"));
    let mut url = None;
    let mut line = String::new();
    for _ in 0..40 {
        line.clear();
        if reader.read_line(&mut line).expect("read ready line") == 0 {
            break;
        }
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(line.trim())
            && value["ready"] == true
            && let Some(found) = value["url"].as_str()
        {
            url = Some(found.to_string());
            break;
        }
    }
    RealServer {
        child,
        root,
        url: url.expect("af-desk-server ready JSON"),
        token,
    }
}

async fn finished_room(
    server: &RealServer,
    client: &DeskClient,
    bot_id: &str,
    name: &str,
    prompt: &str,
) -> RoomDetail {
    let room = client
        .create_room(&CreateRoomRequest {
            room_id: None,
            name: name.to_string(),
            mode: "pipeline".to_string(),
            coordinator_bot_id: Some(bot_id.to_string()),
            member_bot_ids: vec![bot_id.to_string()],
            max_hops: Some(1),
            starter_prompt: None,
        })
        .await
        .expect("create_room");
    http_post_json(
        &server.url,
        &server.token,
        &format!("/api/rooms/{}/messages", room.room_id),
        &serde_json::json!({ "content": prompt, "replyTarget":{"mode":"all"} }),
    );
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let detail = client.get_room(&room.room_id).await.expect("get_room");
        let settled = detail
            .messages
            .iter()
            .any(|m| !m.is_user_sender() && matches!(m.status.as_deref(), Some("done" | "failed")));
        if settled && !matches!(detail.room.state.as_str(), "TURN_ACTIVE" | "ROUTING") {
            return detail;
        }
        assert!(
            Instant::now() < deadline,
            "room {name} never settled: {detail:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

struct JourneyRoot(Entity<BotsPane>);

impl Render for JourneyRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(VIEWPORT_W))
            .h(px(VIEWPORT_H))
            .flex()
            .flex_col()
            .child(self.0.clone())
    }
}

fn draw_room(
    win: AnyWindowHandle,
    pane: &Entity<BotsPane>,
    probe: &LayoutProbe,
    detail: &RoomDetail,
    cx: &mut App,
) -> BTreeMap<&'static str, Bounds<Pixels>> {
    probe.lock().expect("clear probe").clear();
    pane.update(cx, |pane, cx| {
        pane.set_rooms(vec![detail.room.clone()], cx);
        pane.set_room_detail(detail.clone(), cx);
        pane.select_room(Some(detail.room.room_id.clone()), cx);
    });
    let _ = win.update(cx, |_, window, cx| {
        window.draw(cx).clear();
    });
    probe.lock().expect("read probe").clone()
}

fn verify_room(
    tag: &str,
    detail: &RoomDetail,
    expected: (&str, Option<&str>),
    drawn: &BTreeMap<&'static str, Bounds<Pixels>>,
    failures: &mut Vec<String>,
) {
    let Some(reply) = detail.messages.iter().find(|m| !m.is_user_sender()) else {
        failures.push(format!("{tag}: server returned no bot message"));
        return;
    };
    if reply.status.as_deref() != Some(expected.0) {
        failures.push(format!(
            "{tag}: server status {:?}, expected {}",
            reply.status, expected.0
        ));
    }
    let (duration, outcome) = room_message_meta(reply);
    let ends_in_elapsed = duration.as_deref().is_some_and(|d| d.ends_with("소요"));
    if !ends_in_elapsed || reply.duration_ms.is_none() {
        failures.push(format!(
            "{tag}: elapsed label {duration:?} from server durationMs {:?}",
            reply.duration_ms
        ));
    }
    if outcome.map(|b| b.label) != expected.1 {
        failures.push(format!(
            "{tag}: outcome {:?}, expected {:?}",
            outcome.map(|b| b.label),
            expected.1
        ));
    }
    if !drawn.contains_key("bots-room-msg-duration") {
        failures.push(format!("{tag}: elapsed chip not rendered"));
    }
    if drawn.contains_key("bots-room-msg-outcome") != expected.1.is_some() {
        failures.push(format!(
            "{tag}: outcome badge rendered={}",
            drawn.contains_key("bots-room-msg-outcome")
        ));
    }
    println!(
        "ROOM_META|{tag}|status={:?}|durationMs={:?}|label={duration:?}|outcome={:?}|rendered_outcome={}",
        reply.status,
        reply.duration_ms,
        outcome.map(|b| b.label),
        drawn.contains_key("bots-room-msg-outcome"),
    );
}

pub fn run() {
    let server = start_server();
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let (bot, done, failed, progress) = rt.block_on(async {
        let client = DeskClient::new(
            DeskConfig::new(server.url.clone(), server.token.clone()).expect("DeskConfig"),
        )
        .expect("DeskClient");
        let bot = client
            .create_bot(&CreateBotRequest {
                slug: "room-meta-bot".to_string(),
                display_name: "Room Meta Bot".to_string(),
                kind: "specialist".to_string(),
                role: "review".to_string(),
                autonomy_level: 1,
                agent_harness: Some("claude".to_string()),
                ..Default::default()
            })
            .await
            .expect("create_bot");
        let done = finished_room(
            &server,
            &client,
            &bot.bot_id,
            "소요 시간 성공 방",
            "ROOM_META_OK 정리해 주세요",
        )
        .await;
        let failed = finished_room(
            &server,
            &client,
            &bot.bot_id,
            "소요 시간 실패 방",
            "ROOM_META_FAIL 정리해 주세요",
        )
        .await;
        let (_, progress) = client
            .get_room_with_progress(&done.room.room_id)
            .await
            .expect("read progress");
        let progress = progress.expect("the server must confirm the reply");
        let pair = &progress.pairs[0];
        assert_eq!((progress.confirmed(), progress.pairs.len()), (1, 1));
        assert_eq!(pair.recipient_id, bot.bot_id);
        assert!(
            done.messages
                .iter()
                .any(|m| m.message_id == pair.origin_message_id && m.is_user_sender())
        );
        assert!(
            done.messages
                .iter()
                .any(|m| Some(&m.message_id) == pair.reply_message_id.as_ref()
                    && !m.is_user_sender())
        );
        let project = http_post_json(
            &server.url,
            &server.token,
            "/api/projects",
            &serde_json::json!({ "source": { "type": "local", "path": server.root.display().to_string() } }),
        );
        let project_id = project["project"]["id"]
            .as_str()
            .expect("project id")
            .to_string();
        let created_session = http_post_json(
            &server.url,
            &server.token,
            "/api/sessions",
            &serde_json::json!({
                "projectId": project_id,
                "role": "worker",
                "provider": "claude",
                "cwd": server.root.display().to_string(),
                "text": "ROOM_META_OK schedule check"
            }),
        );
        let session_id = created_session["session"]["id"]
            .as_str()
            .expect("session id")
            .to_string();
        let settle_deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let snap = client
                .get_session_snapshot(&session_id, Some(1))
                .await
                .expect("get_session_snapshot");
            if snap.session.status == SessionStatus::Idle {
                break;
            }
            assert!(
                Instant::now() < settle_deadline,
                "initial schedule session never became idle: {:?}",
                snap.session.status
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let sched_list = client
            .list_session_schedules(&session_id)
            .await
            .expect("list_session_schedules on real af-desk-server");
        assert_eq!(sched_list.session_id, session_id);
        assert!(sched_list.access.can_manage);
        assert!(sched_list.schedules.is_empty());
        assert!(sched_list.drafts.is_empty());

        let draft_resp = client
            .create_session_schedule_draft(
                &session_id,
                &CreateSessionScheduleDraftRequest {
                    request_id: format!("gpui-journey-draft-{session_id}"),
                    title: Some("매일 아침 점검".to_string()),
                    prompt_md: "ROOM_META_OK 매일 점검을 실행하세요".to_string(),
                    schedule_text: Some("매일 오전 9시".to_string()),
                    timezone: Some("Asia/Seoul".to_string()),
                },
            )
            .await
            .expect("create_session_schedule_draft on real af-desk-server");
        let draft = draft_resp.draft.expect("created draft");
        assert_eq!(draft.state, "ready");
        assert_eq!(draft.next_runs_ms.len(), 3);
        assert_eq!(draft.prompt_md, "ROOM_META_OK 매일 점검을 실행하세요");
        let draft_autonomy = draft
            .autonomy
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .expect("draft autonomy must be present")
            .to_string();

        let confirmed_resp = client
            .confirm_session_schedule_draft(
                &session_id,
                &draft.id,
                &ConfirmSessionScheduleDraftRequest {
                    request_id: format!("gpui-journey-confirm-{session_id}"),
                    expected_revision: draft.revision.clone(),
                    confirmed_next_runs_ms: draft.next_runs_ms.clone(),
                    confirmed_autonomy: draft_autonomy.clone(),
                },
            )
            .await
            .expect("confirm_session_schedule_draft on real af-desk-server");
        let schedule = confirmed_resp.schedule.expect("confirmed schedule");
        assert!(schedule.is_active());
        assert_eq!(schedule.autonomy, draft_autonomy);
        assert_eq!(schedule.next_runs_ms.len(), 3);

        let run_resp = client
            .run_session_schedule_now(
                &session_id,
                &schedule.id,
                &SessionScheduleActionRequest {
                    request_id: format!("gpui-journey-run-{session_id}"),
                    expected_revision: schedule.revision.clone(),
                },
            )
            .await
            .expect("run_session_schedule_now on real af-desk-server");
        let run = run_resp.run.expect("run response must carry run outcome");
        assert!(
            matches!(
                run.decision.as_str(),
                "started" | "rejected" | "held" | "skipped"
            ),
            "unexpected run decision: {run:?}"
        );
        if run.decision == "started" {
            assert!(run.turn_id.is_some(), "started run must carry turn_id");
        } else {
            assert!(
                run.reason.as_deref().is_some_and(|r| !r.is_empty()),
                "non-started run must carry reason: {run:?}"
            );
        }

        let paused_resp = client
            .pause_session_schedule(
                &session_id,
                &schedule.id,
                &SessionScheduleActionRequest {
                    request_id: format!("gpui-journey-pause-{session_id}"),
                    expected_revision: schedule.revision.clone(),
                },
            )
            .await
            .expect("pause_session_schedule on real af-desk-server");
        let paused_schedule = paused_resp.schedule.expect("paused schedule");
        assert_ne!(paused_schedule.revision, schedule.revision);
        assert_eq!(paused_schedule.pause_reason.as_deref(), Some("user"));

        let stale_err = client
            .resume_session_schedule(
                &session_id,
                &schedule.id,
                &SessionScheduleActionRequest {
                    request_id: format!("gpui-journey-stale-{session_id}"),
                    expected_revision: schedule.revision.clone(),
                },
            )
            .await
            .expect_err("stale revision must fail with 409");
        assert!(
            matches!(stale_err, DeskError::HttpStatus { status: 409, .. }),
            "expected 409 conflict for stale revision, got: {stale_err:?}"
        );
        assert_eq!(
            stale_err.api_error_code().as_deref(),
            Some("schedule_revision_conflict")
        );

        let refreshed_list = client
            .list_session_schedules(&session_id)
            .await
            .expect("re-list schedules after 409");
        let refreshed_item = refreshed_list
            .schedules
            .iter()
            .find(|item| item.id == schedule.id)
            .expect("refreshed schedule item");
        assert_eq!(refreshed_item.revision, paused_schedule.revision);
        assert!(refreshed_item.last_run.is_some() || refreshed_item.active_run.is_some());

        let recovery = client
            .inspect_install_origin_recovery()
            .await
            .expect("inspect_install_origin_recovery on real af-desk-server");
        assert!(!recovery.origin.is_empty());
        assert!(!recovery.marker_state.is_empty());
        assert!(recovery.settings_readable);
        if recovery.blocked_code.as_deref() == Some("install_origin_already_confirmed") {
            let confirm_err = client
                .confirm_install_origin_recovery(Some(recovery.settings_generation))
                .await
                .expect_err("already confirmed origin must reject confirm");
            assert_eq!(
                classify_install_origin_recovery_error(&confirm_err),
                InstallOriginRecoveryErrorKind::AlreadyConfirmed
            );
        }
        (bot, done, failed, progress)
    });
    println!("REAL_SERVER_READY|url={}|bot_id={}", server.url, bot.bot_id);
    let server_slot = std::cell::RefCell::new(Some(server));

    Application::new().run(move |cx: &mut App| {
        let probe: LayoutProbe = Arc::new(Mutex::new(BTreeMap::new()));
        let pane = cx.new(|cx| {
            let mut pane = BotsPane::new(cx, noop_callbacks());
            pane.set_theme(ThemeMode::Dark, cx);
            pane.set_cloud_context(None, HostMode::Normal, true, cx);
            pane.layout_probe = Some(Arc::clone(&probe));
            pane.set_bots(vec![BotListItemView::from_summary(bot.clone())], None, cx);
            pane
        });
        let pane_for_window = pane.clone();
        let window = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.0), px(0.0)),
                    size(px(VIEWPORT_W), px(VIEWPORT_H)),
                ))),
                show: false,
                focus: false,
                ..Default::default()
            },
            move |_, cx| cx.new(|_| JourneyRoot(pane_for_window)),
        );
        let mut failures = Vec::new();
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let win: AnyWindowHandle = window.expect("open GPUI window").into();
            draw_room(win, &pane, &probe, &done, cx);
            let revision = pane.update(cx, |pane, cx| {
                let stale = pane.invalidate_reply_progress();
                let revision = pane.invalidate_reply_progress();
                assert!(!pane.accept_reply_progress(
                    &done.room.room_id,
                    stale,
                    Some(progress.clone())
                ));
                assert!(pane.accept_reply_progress(
                    &done.room.room_id,
                    revision,
                    Some(progress.clone())
                ));
                cx.notify();
                revision
            });
            win.update(cx, |_, window, cx| window.draw(cx).clear())
                .expect("draw progress");
            let drawn = probe.lock().expect("read progress probe").clone();
            let badge = drawn.get("bots-room-replies").expect("reply count badge");
            assert!(badge.size.width > px(0.) && badge.size.height > px(0.));
            let room_badges = drawn.get("bots-room-badges").expect("room header badges");
            let room_controls = drawn
                .get("bots-room-controls")
                .expect("room header controls");
            let badges_w = f32::from(room_badges.size.width);
            let badges_h = f32::from(room_badges.size.height);
            let controls_w = f32::from(room_controls.size.width);
            let controls_h = f32::from(room_controls.size.height);
            assert!(
                badges_w >= 24.0 && badges_h > 0.0 && badges_h <= 80.0,
                "room header badges crushed or collapsed: w={badges_w:.1} h={badges_h:.1}"
            );
            assert!(
                controls_w >= 24.0 && controls_h > 0.0 && controls_h <= 80.0,
                "room header controls crushed or collapsed: w={controls_w:.1} h={controls_h:.1}"
            );
            let overlap_x = room_badges
                .left()
                .max(room_controls.left())
                < room_badges.right().min(room_controls.right());
            let overlap_y = room_badges
                .top()
                .max(room_controls.top())
                < room_badges.bottom().min(room_controls.bottom());
            assert!(
                !(overlap_x && overlap_y),
                "room header badges and controls overlap: badges={room_badges:?} controls={room_controls:?}"
            );
            assert!(
                f32::from(room_badges.right()) <= VIEWPORT_W + 1.0
                    && f32::from(room_controls.right()) <= VIEWPORT_W + 1.0,
                "room header clipped past viewport: badges={room_badges:?} controls={room_controls:?}"
            );
            println!(
                "REPLY_PROGRESS_MEASURE|confirmed={}|total={}|badge={:?}",
                progress.confirmed(),
                progress.pairs.len(),
                badge
            );
            verify_room("done", &done, ("done", None), &drawn, &mut failures);
            let drawn = draw_room(win, &pane, &probe, &failed, cx);
            assert!(!drawn.contains_key("bots-room-replies"));
            pane.update(cx, |pane, _| {
                assert!(!pane.accept_reply_progress(
                    &done.room.room_id,
                    revision,
                    Some(progress.clone())
                ));
            });
            verify_room(
                "failed",
                &failed,
                ("failed", Some("실행 실패")),
                &drawn,
                &mut failures,
            );
        }));
        drop(server_slot.borrow_mut().take());
        match outcome {
            Ok(()) if failures.is_empty() => {
                println!("room_status_meta_real_server_journey: PASSED");
                std::process::exit(0);
            }
            Ok(()) => {
                for failure in &failures {
                    eprintln!("FAIL: {failure}");
                }
                std::process::exit(1);
            }
            Err(_) => {
                eprintln!("FAIL: panic during real-server GPUI room status journey");
                std::process::exit(1);
            }
        }
    });
}
