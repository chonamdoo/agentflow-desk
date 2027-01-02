use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    CAPABILITIES_SCHEMA, Capabilities, ConfirmSessionScheduleDraftRequest, CreateBotRequest,
    CreateProviderAccountRequest, CreateRoomRequest, CreateSessionScheduleDraftRequest, DeskClient,
    DeskConfig, DeskError, HostMode, InstallOriginRecoveryErrorKind, Item, ProviderAccountAuthMode,
    RealtimeClient, RealtimeNotice, RoomDetail, SESSIONS_AGENTS_CAPABILITY_ID, SessionAgentItem,
    SessionAgentTarget, SessionAgentsCounts, SessionAgentsObservation, SessionAgentsResponse,
    SessionAgentsScope, SessionContextHandoffNoticeData, SessionContextHandoffRequest,
    SessionScheduleActionRequest, SessionStatus, UpdateProviderAccountRequest,
    classify_install_origin_recovery_error, format_context_handoff_error_ko,
    is_session_agents_available, is_session_handoff_available, parse_context_handoff_notice,
};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, Bounds, Context, Entity, FontWeight,
    IntoElement, ParentElement, Pixels, Render, Styled, Window, WindowBounds, WindowOptions, div,
    point, px, rgb, size,
};

use super::composer_real_server_journey::http_post_json;
use crate::bots_pane::{
    BotListItemView, BotsPane, BotsPaneCallbacks, LayoutProbe, room_message_meta,
};
use crate::theme::{ThemeMode, ThemePalette, radius, space, type_scale};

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
         case \"$*\" in *--input-format*) IFS= read -r input || true ;; *) input=$(/bin/cat) || true ;; esac\n\
         case \"$* $input\" in\n\
           *ROOM_META_FAIL*)\n\
             echo '{\"type\":\"error\",\"error\":{\"code\":\"internal_error\",\"message\":\"provider failed\"}}'\n\
             exit 1 ;;\n\
           *AGENTS_TEAM_CHECK*)\n\
             echo '{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"agents-team-1\",\"model\":\"claude-opus-5-6\"}'\n\
             echo '{\"type\":\"assistant\",\"message\":{\"id\":\"msg_team_1\",\"model\":\"claude-opus-5-6\",\"role\":\"assistant\",\"content\":[{\"type\":\"tool_use\",\"id\":\"toolu_team_red\",\"name\":\"Agent\",\"input\":{\"description\":\"red\",\"subagent_type\":\"general-purpose\"}}]},\"parent_tool_use_id\":null,\"session_id\":\"agents-team-1\"}'\n\
             echo '{\"type\":\"system\",\"subtype\":\"task_started\",\"task_id\":\"mate_red_1\",\"tool_use_id\":\"toolu_team_red\",\"description\":\"red\",\"task_type\":\"local_agent\",\"session_id\":\"agents-team-1\"}'\n\
             sleep 0.2\n\
             echo '{\"type\":\"system\",\"subtype\":\"task_notification\",\"task_id\":\"mate_red_1\",\"tool_use_id\":\"toolu_team_red\",\"description\":\"red\",\"status\":\"completed\",\"summary\":\"red finished\",\"session_id\":\"agents-team-1\"}'\n\
             echo '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"AGENTS_TEAM_DONE\",\"session_id\":\"agents-team-1\"}'\n\
             exit 0 ;;\n\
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

        let live_snapshot = client.get_snapshot().await.expect("get_snapshot");
        assert!(
            is_session_agents_available(live_snapshot.capabilities.as_ref()),
            "live af-desk-server must expose sessions.agents capability"
        );
        assert!(
            is_session_handoff_available(live_snapshot.capabilities.as_ref()),
            "live af-desk-server must expose sessions.handoff capability"
        );
        assert!(!is_session_agents_available(None));
        let empty_caps: Capabilities = serde_json::from_value(serde_json::json!({
            "schema": CAPABILITIES_SCHEMA,
            "os": "macos",
            "arch": "aarch64",
            "items": {}
        }))
        .expect("decode empty Capabilities");
        assert!(!is_session_agents_available(Some(&empty_caps)));
        let unavailable_caps: Capabilities = serde_json::from_value(serde_json::json!({
            "schema": CAPABILITIES_SCHEMA,
            "os": "macos",
            "arch": "aarch64",
            "items": {
                SESSIONS_AGENTS_CAPABILITY_ID: { "state": "unavailable", "reason": "disabled" }
            }
        }))
        .expect("decode unavailable Capabilities");
        assert!(!is_session_agents_available(Some(&unavailable_caps)));

        let rt_handle = RealtimeClient::new(client.clone())
            .start()
            .await
            .expect("connect real /ws RealtimeClient");
        let mut rt_notices = rt_handle.subscribe_notices();
        let ws_ready_deadline = Instant::now() + Duration::from_secs(10);
        let mut state_rx = rt_handle.state();
        loop {
            if matches!(
                state_rx.borrow().connection,
                desk_protocol::ConnectionState::Open
            ) {
                break;
            }
            assert!(
                Instant::now() < ws_ready_deadline,
                "realtime /ws never connected"
            );
            let _ = tokio::time::timeout(Duration::from_millis(200), state_rx.changed()).await;
        }

        let team_session = http_post_json(
            &server.url,
            &server.token,
            "/api/sessions",
            &serde_json::json!({
                "projectId": project_id,
                "role": "worker",
                "provider": "claude",
                "cwd": server.root.display().to_string(),
                "text": "AGENTS_TEAM_CHECK spawn teammate red"
            }),
        );
        let team_sid = team_session["session"]["id"]
            .as_str()
            .expect("team session id")
            .to_string();

        let ws_agents_deadline = Instant::now() + Duration::from_secs(20);
        let mut received_ws_agents = None;
        while Instant::now() < ws_agents_deadline {
            match tokio::time::timeout(Duration::from_millis(250), rt_notices.recv()).await {
                Ok(Ok(RealtimeNotice::SessionAgentsUpdated(ev))) if ev.session_id == team_sid => {
                    received_ws_agents = Some(ev);
                    break;
                }
                Ok(Ok(_)) => {}
                Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {}
                Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => break,
                Err(_) => {}
            }
        }
        let ws_agents_ev = received_ws_agents.expect(
            "real af-desk-server must emit top-level WS session_agents frame and RealtimeClient must deliver RealtimeNotice::SessionAgentsUpdated",
        );
        assert_eq!(ws_agents_ev.action, "updated");
        assert!(!ws_agents_ev.revision.is_empty());
        let mapped_backend_msg = crate::backend::map_realtime_notice_to_backend_msg(
            RealtimeNotice::SessionAgentsUpdated(ws_agents_ev.clone()),
            1,
        );
        assert!(matches!(
            mapped_backend_msg,
            Some(crate::backend::BackendMsg::SessionAgentsRealtime(ref ev))
                if ev.session_id == team_sid && ev.revision == ws_agents_ev.revision
        ));

        let team_idle_deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let snap = client
                .get_session_snapshot(&team_sid, Some(2))
                .await
                .expect("get team session snapshot");
            if snap.session.status == SessionStatus::Idle {
                break;
            }
            assert!(
                Instant::now() < team_idle_deadline,
                "team session never became idle: {:?}",
                snap.session.status
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let past_agents = client
            .list_session_agents(&team_sid, SessionAgentsScope::Past, Some(50), None)
            .await
            .expect("GET /api/sessions/:id/agents?scope=past on real af-desk-server");
        assert_eq!(past_agents.session_id, team_sid);
        assert_eq!(past_agents.observation, SessionAgentsObservation::Observed);
        assert!(
            past_agents.counts.as_ref().is_some_and(|c| c.past >= 1),
            "expected at least 1 past teammate: {past_agents:?}"
        );
        assert!(
            past_agents
                .items
                .iter()
                .any(|item| item.display_title(false).contains("red")),
            "expected teammate 'red' in real server response: {:?}",
            past_agents.items
        );
        let mut overview_data = crate::overview_rail::OverviewSessionData::default();
        let _ = overview_data.reset_for_session(Some(team_sid.clone()));
        assert!(overview_data.record_agents_ws_revision(&team_sid, &past_agents.revision));
        assert!(overview_data.has_unapplied_agents_revision());
        let page_seq = overview_data.agents_page_seq;
        let accept_outcome = overview_data.accept_agents_page(
            &team_sid,
            page_seq,
            false,
            None,
            past_agents.clone(),
        );
        assert_eq!(
            accept_outcome,
            crate::overview_rail::AgentsPageAcceptOutcome::Accepted
        );
        assert!(!overview_data.has_unapplied_agents_revision());
        assert_eq!(
            overview_data.agents.as_ref().map(|r| r.revision.as_str()),
            Some(past_agents.revision.as_str())
        );
        assert!(!overview_data.record_agents_ws_revision(&team_sid, &past_agents.revision));
        let mut stale_preview = past_agents.items[0].clone();
        stale_preview.detail = Some("old-detail".to_string());
        overview_data.selected_agent_preview = Some(stale_preview);
        assert!(overview_data.record_agents_ws_revision(&team_sid, "rev-after-collapse"));
        overview_data.agents_loading = true;
        overview_data.invalidate_agents_requests();
        assert!(overview_data.has_unapplied_agents_revision());
        let synced_page_seq = overview_data.agents_page_seq;
        let mut refreshed_agents = past_agents.clone();
        refreshed_agents.revision = "rev-after-collapse".to_string();
        refreshed_agents.items[0].detail = Some("updated-detail".to_string());
        assert_eq!(
            overview_data.accept_agents_page(
                &team_sid,
                synced_page_seq,
                false,
                None,
                refreshed_agents,
            ),
            crate::overview_rail::AgentsPageAcceptOutcome::Accepted
        );
        assert!(!overview_data.has_unapplied_agents_revision());
        assert_eq!(
            overview_data
                .selected_agent_preview
                .as_ref()
                .and_then(|p| p.detail.as_deref()),
            Some("updated-detail")
        );
        overview_data.apply_agents_hard_stop(false, "auth-expired".to_string());
        assert!(overview_data.agents_hard_stopped);
        assert!(!overview_data.agents_hide_row);
        assert_eq!(overview_data.agents_error.as_deref(), Some("auth-expired"));
        overview_data.apply_agents_hard_stop(true, String::new());
        assert!(overview_data.agents_hard_stopped);
        assert!(overview_data.agents_hide_row);
        assert!(overview_data.agents_error.is_none());
        overview_data.invalidate_agents_for_unavailable();
        assert!(overview_data.agents.is_none());
        assert_ne!(overview_data.agents_page_seq, page_seq);
        rt_handle.shutdown().await;

        let handoff_created = http_post_json(
            &server.url,
            &server.token,
            "/api/sessions",
            &serde_json::json!({
                "projectId": project_id,
                "role": "worker",
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "cwd": server.root.display().to_string(),
                "purpose": "Batch 5 multi-hop context handoff journey"
            }),
        );
        let handoff_sid = handoff_created["session"]["id"]
            .as_str()
            .expect("handoff session id")
            .to_string();

        let hop1 = client
            .context_handoff_session(
                &handoff_sid,
                &SessionContextHandoffRequest {
                    provider: Some("codex".to_string()),
                    model: Some("gpt-5.4".to_string()),
                    account_id: None,
                    effort: None,
                    note: None,
                },
            )
            .await
            .expect("context handoff hop 1 (A -> B)");
        assert_eq!(hop1.context_handoff.seq_index, 1);
        assert_eq!(hop1.context_handoff.sources.len(), 1);
        assert_eq!(hop1.context_handoff.target.provider, "codex");

        let hop2 = client
            .context_handoff_session(
                &handoff_sid,
                &SessionContextHandoffRequest {
                    provider: Some("grok".to_string()),
                    model: None,
                    account_id: None,
                    effort: None,
                    note: None,
                },
            )
            .await
            .expect("context handoff hop 2 (A, B -> C)");
        assert_eq!(hop2.context_handoff.seq_index, 2);
        assert_eq!(hop2.context_handoff.sources.len(), 2);
        assert_eq!(hop2.context_handoff.target.provider, "grok");

        let hop3 = client
            .context_handoff_session(
                &handoff_sid,
                &SessionContextHandoffRequest {
                    provider: Some("claude".to_string()),
                    model: Some("claude-opus-4-6".to_string()),
                    account_id: None,
                    effort: None,
                    note: Some("다음 단계로 테스트 정리 이어서 진행".to_string()),
                },
            )
            .await
            .expect("context handoff hop 3 (A, B, C -> D)");
        assert_eq!(hop3.context_handoff.seq_index, 3);
        assert_eq!(hop3.context_handoff.sources.len(), 3);
        assert_eq!(hop3.context_handoff.target.provider, "claude");
        assert_eq!(
            hop3.context_handoff.target.model.as_deref(),
            Some("claude-opus-4-6")
        );

        let handoff_snap = client
            .get_session_snapshot(&handoff_sid, Some(10))
            .await
            .expect("get_session_snapshot after 3 hops");
        let snap_ch = handoff_snap
            .session
            .context_handoff
            .as_ref()
            .expect("snapshot session must persist contextHandoff");
        assert_eq!(snap_ch.seq_index, 3);
        assert_eq!(snap_ch.sources.len(), 3);
        let parsed_notice_data = handoff_snap
            .items
            .iter()
            .filter_map(|rec| match &rec.item {
                Item::Notice(n) => parse_context_handoff_notice(n),
                _ => None,
            })
            .find(|n| n.seq_index == 3)
            .expect("snapshot transcript must contain code=context_handoff notice for seqIndex 3");
        assert_eq!(parsed_notice_data.sources.len(), 3);
        assert_eq!(parsed_notice_data.target.provider, "claude");

        let created_acct = client
            .create_provider_account(&CreateProviderAccountRequest {
                provider_kind: "claude".to_string(),
                label: Some("업무 키".to_string()),
                display_alias: Some("업무".to_string()),
                auth_mode: ProviderAccountAuthMode::ApiKey,
                profile_isolation: None,
                api_key: Some("sk-ant-api03-testaccountkey012345678901234567890".to_string()),
                endpoint_url: None,
                default_model: None,
                default_effort: None,
            })
            .await
            .expect("create_provider_account on real server");
        let reg_acct_id = created_acct.account.id.clone();
        let hop_to_acct = client
            .context_handoff_session(
                &handoff_sid,
                &SessionContextHandoffRequest {
                    provider: Some("claude".to_string()),
                    model: Some("claude-opus-4-6".to_string()),
                    account_id: SessionContextHandoffRequest::resolve_account_id_field(
                        true,
                        None,
                        Some(Some(reg_acct_id.as_str())),
                    ),
                    effort: None,
                    note: None,
                },
            )
            .await
            .expect("handoff to registered account");
        assert_eq!(
            hop_to_acct.session.account_id.as_deref(),
            Some(reg_acct_id.as_str())
        );
        let stale_handoff_msg = crate::backend::BackendMsg::SessionContextHandedOff {
            connection: 1,
            session_id: handoff_sid.clone(),
            patch_gen: 1,
            session: Box::new(hop_to_acct.session.clone()),
            context_handoff: hop_to_acct.context_handoff.clone(),
        };
        assert!(stale_handoff_msg.is_from_previous_quota_connection(2));
        assert!(!stale_handoff_msg.is_from_previous_quota_connection(1));
        assert!(!desk_protocol::can_revert_session_to_host_default(
            true,
            1,
            hop_to_acct.session.account_id.as_deref(),
        ));
        let _ = client
            .update_provider_account(
                &reg_acct_id,
                &UpdateProviderAccountRequest {
                    enabled: Some(false),
                    ..Default::default()
                },
            )
            .await
            .expect("disable registered account");
        assert!(desk_protocol::can_revert_session_to_host_default(
            true,
            0,
            hop_to_acct.session.account_id.as_deref(),
        ));
        let revert_req = SessionContextHandoffRequest {
            provider: Some("claude".to_string()),
            model: Some("claude-opus-4-6".to_string()),
            account_id: SessionContextHandoffRequest::resolve_account_id_field(
                true,
                Some(reg_acct_id.as_str()),
                Some(Some("host:claude")),
            ),
            effort: None,
            note: None,
        };
        assert_eq!(revert_req.account_id, Some(None));
        let hop_back_host = client
            .context_handoff_session(&handoff_sid, &revert_req)
            .await
            .expect("explicit accountId: null must revert registered account back to host default");
        assert!(
            hop_back_host.session.account_id.is_none(),
            "expected host default (None) after explicit accountId: null, got {:?}",
            hop_back_host.session.account_id
        );

        let secret_err = client
            .context_handoff_session(
                &handoff_sid,
                &SessionContextHandoffRequest {
                    provider: Some("codex".to_string()),
                    model: Some("gpt-5.4".to_string()),
                    account_id: None,
                    effort: None,
                    note: Some("token sk-ant-api03-1234567890abcdefghijklmnop".to_string()),
                },
            )
            .await
            .expect_err("secret note must fail with 400 secret_detected");
        assert!(matches!(secret_err, DeskError::HttpStatus { status: 400, .. }));
        assert_eq!(secret_err.api_error_code().as_deref(), Some("secret_detected"));
        assert!(format_context_handoff_error_ko(&secret_err).contains("비밀 값"));

        let bad_auth_client = DeskClient::new(
            DeskConfig::new(server.url.clone(), "invalid-token-batch5".to_string())
                .expect("bad auth DeskConfig"),
        )
        .expect("bad auth DeskClient");
        let unauth_err = bad_auth_client
            .context_handoff_session(
                &handoff_sid,
                &SessionContextHandoffRequest {
                    provider: Some("codex".to_string()),
                    ..Default::default()
                },
            )
            .await
            .expect_err("invalid token must fail with 401");
        assert!(unauth_err.is_unauthorized());
        let unauth_agents_err = bad_auth_client
            .list_session_agents(&team_sid, SessionAgentsScope::Active, Some(50), None)
            .await
            .expect_err("invalid token must fail agents list with 401");
        assert!(unauth_agents_err.is_unauthorized());

        let ro_pair = http_post_json(
            &server.url,
            &server.token,
            "/api/network/mobile-pair",
            &serde_json::json!({ "scope": "mobile:readonly", "allowLoopback": true }),
        );
        let ex_resp = http_post_json(
            &server.url,
            "",
            "/api/auth/pair/exchange",
            &serde_json::json!({
                "code": ro_pair["code"],
                "deviceName": "gpui-ro-test",
                "platform": "ios",
                "scope": "mobile:readonly",
                "env": ro_pair["environmentId"]
            }),
        );
        let ro_token = ex_resp["sessionToken"]
            .as_str()
            .unwrap_or_else(|| panic!("no view-only token in {ex_resp}"));
        let ro_client = DeskClient::new(
            DeskConfig::new(server.url.clone(), ro_token.to_string()).expect("ro DeskConfig"),
        )
        .expect("ro DeskClient");
        let ro_err = ro_client
            .context_handoff_session(
                &handoff_sid,
                &SessionContextHandoffRequest {
                    provider: Some("codex".to_string()),
                    ..Default::default()
                },
            )
            .await
            .expect_err("mobile:readonly must fail with 403");
        assert!(ro_err.is_forbidden());
        assert!(format_context_handoff_error_ko(&ro_err).contains("권한"));

        let side_chat_created = http_post_json(
            &server.url,
            &server.token,
            &format!("/api/sessions/{session_id}/side-chat"),
            &serde_json::json!({ "question": "읽기 전용 테스트" }),
        );
        let side_sid = side_chat_created["session"]["id"]
            .as_str()
            .expect("side_chat session id");
        let side_idle_deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let snap = client
                .get_session_snapshot(side_sid, Some(1))
                .await
                .expect("side_chat snapshot");
            if snap.session.status == SessionStatus::Idle {
                break;
            }
            assert!(
                Instant::now() < side_idle_deadline,
                "side_chat session never became idle: {:?}",
                snap.session.status
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let side_err = client
            .context_handoff_session(
                side_sid,
                &SessionContextHandoffRequest {
                    provider: Some("codex".to_string()),
                    ..Default::default()
                },
            )
            .await
            .expect_err("side_chat read-only session must fail with 409");
        assert!(matches!(side_err, DeskError::HttpStatus { status: 409, .. }));
        assert_eq!(side_err.api_error_code().as_deref(), Some("session_read_only"));

        let fork_repo = server.root.join("fork-repo");
        std::fs::create_dir_all(&fork_repo).expect("create fork repo dir");
        for args in [
            vec!["init", "-b", "main"],
            vec!["config", "user.name", "AF Test"],
            vec!["config", "user.email", "af-test@example.com"],
            vec!["commit", "--allow-empty", "-m", "init"],
        ] {
            let st = Command::new("git")
                .current_dir(&fork_repo)
                .args(&args)
                .status()
                .expect("run git for fork repo");
            assert!(st.success(), "git {args:?} failed");
        }
        let fork_project = http_post_json(
            &server.url,
            &server.token,
            "/api/projects",
            &serde_json::json!({ "source": { "type": "local", "path": fork_repo.display().to_string() } }),
        );
        let fork_project_id = fork_project["project"]["id"]
            .as_str()
            .expect("fork project id");
        let fork_source = http_post_json(
            &server.url,
            &server.token,
            "/api/sessions",
            &serde_json::json!({
                "projectId": fork_project_id,
                "role": "agent",
                "provider": "claude",
                "cwd": fork_repo.display().to_string(),
                "text": "ROOM_META_OK 기존 포크 호환 확인 원본"
            }),
        );
        let fork_source_sid = fork_source["session"]["id"]
            .as_str()
            .expect("fork source session id");
        let fork_idle_deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let snap = client
                .get_session_snapshot(fork_source_sid, Some(1))
                .await
                .expect("fork source snapshot");
            if snap.session.status == SessionStatus::Idle {
                break;
            }
            assert!(
                Instant::now() < fork_idle_deadline,
                "fork source session never became idle: {:?}",
                snap.session.status
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let fork_created = http_post_json(
            &server.url,
            &server.token,
            &format!("/api/sessions/{fork_source_sid}/handoff"),
            &serde_json::json!({ "provider": "claude", "note": "기존 포크 호환 확인" }),
        );
        assert!(
            fork_created["sessionId"]
                .as_str()
                .or_else(|| fork_created["session"]["id"].as_str())
                .is_some_and(|s| !s.is_empty()),
            "legacy fork handoff endpoint must stay compatible: {fork_created}"
        );
        println!(
            "BATCH5_REAL_SERVER_OK|ws_rev={}|past_agents={}|handoff_seq={}|reverted_host={}",
            ws_agents_ev.revision,
            past_agents.items.len(),
            hop3.context_handoff.seq_index,
            hop_back_host.session.account_id.is_none()
        );
        (bot, done, failed, progress)
    });
    println!("REAL_SERVER_READY|url={}|bot_id={}", server.url, bot.bot_id);
    let server_slot = std::cell::RefCell::new(Some(server));

    Application::new()
        .with_assets(crate::icons::DeskAssets)
        .run(move |cx: &mut App| {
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
            capture_batch5_screenshots(cx);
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

#[derive(Clone, Copy)]
enum Batch5CaptureScene {
    AgentsActive,
    AgentsPastUnobserved,
    HandoffChainAndError,
    P1ClosedSlotsAndApproval,
    U21LiveAgentDetail,
    Batch6WorkflowReplayAndTrial,
    S1RemoteAttachEditDest,
}

struct Batch5ShowcaseView {
    scene: Batch5CaptureScene,
    theme: ThemeMode,
    width: f32,
    height: f32,
}

fn sample_batch5_active_agents() -> SessionAgentsResponse {
    let mut items = vec![
        SessionAgentItem {
            key: "task:sess-b5:slice-1:1".to_string(),
            parent_key: None,
            kind: "task".to_string(),
            status: "running".to_string(),
            title: Some("백엔드 계약 및 DB 마이그레이션 점검".to_string()),
            role: Some("worker".to_string()),
            provider: Some("claude".to_string()),
            model: Some("claude-opus-4-6".to_string()),
            reason: None,
            detail: Some("session_context_handoffs 누적 체인 검증 중".to_string()),
            attempt: Some(1),
            started_at: Some("2027-01-02T05:00:00.000Z".to_string()),
            ended_at: None,
            unobserved: Vec::new(),
            target: Some(SessionAgentTarget {
                target_type: "task".to_string(),
                session_id: Some("sess-b5".to_string()),
                task_id: Some("slice-1".to_string()),
                ..Default::default()
            }),
            account_label: Some("업무".to_string()),
        },
        SessionAgentItem {
            key: "thread:sess-b5:mate-review".to_string(),
            parent_key: Some("task:sess-b5:slice-1:1".to_string()),
            kind: "teammate".to_string(),
            status: "waiting".to_string(),
            title: None,
            role: Some("보안 검토자".to_string()),
            provider: Some("codex".to_string()),
            model: Some("gpt-5.4".to_string()),
            reason: Some("approval".to_string()),
            detail: Some("읽기 전용 권한 경계 확인 대기 중".to_string()),
            attempt: None,
            started_at: Some("2027-01-02T05:02:00.000Z".to_string()),
            ended_at: None,
            unobserved: Vec::new(),
            target: Some(SessionAgentTarget {
                target_type: "teammate".to_string(),
                session_id: Some("sess-b5".to_string()),
                thread_id: Some("mate-review".to_string()),
                ..Default::default()
            }),
            account_label: None,
        },
        SessionAgentItem {
            key: "thread:sess-b5:mate-fallback".to_string(),
            parent_key: Some("task:sess-b5:slice-1:1".to_string()),
            kind: "teammate".to_string(),
            status: "blocked".to_string(),
            title: None,
            role: None,
            provider: Some("grok".to_string()),
            model: Some("grok-4".to_string()),
            reason: Some("usage_limit".to_string()),
            detail: Some("주간 사용량 한도 도달".to_string()),
            attempt: None,
            started_at: Some("2027-01-02T05:03:00.000Z".to_string()),
            ended_at: None,
            unobserved: Vec::new(),
            target: Some(SessionAgentTarget {
                target_type: "run".to_string(),
                run_id: Some("run-blocked-1".to_string()),
                ..Default::default()
            }),
            account_label: None,
        },
    ];
    for ix in 3..50 {
        items.push(SessionAgentItem {
            key: format!("thread:sess-b5:extra-{ix}"),
            parent_key: None,
            kind: "teammate".to_string(),
            status: "running".to_string(),
            title: Some(format!("하위 검증 작업 #{ix}")),
            role: None,
            provider: Some("claude".to_string()),
            model: Some("claude-sonnet-4-6".to_string()),
            started_at: Some("2027-01-02T05:04:00.000Z".to_string()),
            ..Default::default()
        });
    }
    SessionAgentsResponse {
        schema: desk_protocol::SESSION_AGENTS_SCHEMA.to_string(),
        session_id: "sess-b5".to_string(),
        project_id: Some("proj-b5".to_string()),
        scope: SessionAgentsScope::Active,
        revision: "rev-b5-active-50".to_string(),
        observation: SessionAgentsObservation::Observed,
        unobserved: Vec::new(),
        counts: Some(SessionAgentsCounts {
            running: 54,
            waiting: 1,
            blocked: 1,
            done: 4,
            failed: 1,
            cancelled: 1,
            unconfirmed: 0,
            active: 56,
            past: 6,
            total: 62,
        }),
        task_counts: Some(SessionAgentsCounts {
            running: 1,
            waiting: 0,
            blocked: 0,
            done: 3,
            failed: 1,
            cancelled: 0,
            unconfirmed: 0,
            active: 1,
            past: 4,
            total: 5,
        }),
        items,
        next_cursor: Some("cur-page-2".to_string()),
    }
}

fn sample_batch5_past_unobserved_agents() -> SessionAgentsResponse {
    SessionAgentsResponse {
        schema: desk_protocol::SESSION_AGENTS_SCHEMA.to_string(),
        session_id: "sess-b5".to_string(),
        project_id: Some("proj-b5".to_string()),
        scope: SessionAgentsScope::Past,
        revision: "rev-b5-past-1".to_string(),
        observation: SessionAgentsObservation::Unsupported,
        unobserved: vec!["children".to_string()],
        counts: None,
        task_counts: Some(SessionAgentsCounts {
            running: 0,
            waiting: 0,
            blocked: 0,
            done: 2,
            failed: 1,
            cancelled: 1,
            unconfirmed: 0,
            active: 0,
            past: 4,
            total: 4,
        }),
        items: vec![
            SessionAgentItem {
                key: "task:sess-b5:slice-prev:1".to_string(),
                parent_key: None,
                kind: "task".to_string(),
                status: "failed".to_string(),
                title: Some("이전 배포 검증 시도".to_string()),
                role: Some("verifier".to_string()),
                provider: Some("claude".to_string()),
                model: Some("claude-sonnet-4-6".to_string()),
                reason: Some("turn_failed".to_string()),
                detail: Some("통합 검사 중 시간 초과로 실패했어요.".to_string()),
                attempt: Some(1),
                started_at: Some("2027-01-02T04:10:00.000Z".to_string()),
                ended_at: Some("2027-01-02T04:18:00.000Z".to_string()),
                unobserved: vec!["children".to_string()],
                target: Some(SessionAgentTarget {
                    target_type: "task".to_string(),
                    session_id: Some("sess-b5".to_string()),
                    task_id: Some("slice-prev".to_string()),
                    ..Default::default()
                }),
                account_label: None,
            },
            SessionAgentItem {
                key: "task:sess-b5:slice-prev:0".to_string(),
                parent_key: None,
                kind: "task".to_string(),
                status: "cancelled".to_string(),
                title: Some("초기 스키마 분석".to_string()),
                role: None,
                provider: Some("codex".to_string()),
                model: Some("gpt-5.4".to_string()),
                reason: Some("superseded".to_string()),
                detail: None,
                attempt: Some(1),
                started_at: Some("2027-01-02T03:50:00.000Z".to_string()),
                ended_at: Some("2027-01-02T03:58:00.000Z".to_string()),
                unobserved: Vec::new(),
                target: None,
                account_label: None,
            },
        ],
        next_cursor: Some("cur-past-2".to_string()),
    }
}

fn sample_batch5_handoff_notice(include_owner_alias: bool) -> SessionContextHandoffNoticeData {
    SessionContextHandoffNoticeData {
        seq_index: 3,
        sources: vec![
            desk_protocol::ContextHandoffHop {
                provider: "claude".to_string(),
                model: Some("claude-sonnet-4-6".to_string()),
                account_id: Some("acct-secret-owner-1".to_string()),
                account_display_name: include_owner_alias.then(|| "업무".to_string()),
                switched_at: "2027-01-02T05:00:00Z".to_string(),
            },
            desk_protocol::ContextHandoffHop {
                provider: "codex".to_string(),
                model: Some("gpt-5.4".to_string()),
                account_id: Some("acct-secret-owner-2".to_string()),
                account_display_name: None,
                switched_at: "2027-01-02T05:05:00Z".to_string(),
            },
            desk_protocol::ContextHandoffHop {
                provider: "grok".to_string(),
                model: Some("grok-4".to_string()),
                account_id: None,
                account_display_name: None,
                switched_at: "2027-01-02T05:10:00Z".to_string(),
            },
        ],
        target: desk_protocol::ContextHandoffHop {
            provider: "claude".to_string(),
            model: Some("claude-opus-4-6".to_string()),
            account_id: None,
            account_display_name: None,
            switched_at: "2027-01-02T05:15:00Z".to_string(),
        },
        note: Some("다음 차례에서 회귀 시험과 캡처 점검을 이어서 마무리해 주세요.".to_string()),
    }
}

impl Render for Batch5ShowcaseView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme);
        let lang = crate::ui_components::nara::NaraDisplayLang::Ko;
        let mut root = div()
            .w(px(self.width))
            .h(px(self.height))
            .bg(rgb(palette.bg))
            .p(px(space::S3U))
            .flex()
            .flex_col()
            .gap(px(space::S2_5U))
            .overflow_hidden();

        match self.scene {
            Batch5CaptureScene::AgentsActive => {
                let resp = sample_batch5_active_agents();
                let summary_badge = resp.format_summary_badge(false);
                root = root
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .text_size(px(type_scale::UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child("작업 중인 에이전트"),
                            )
                            .child(
                                div()
                                    .px(px(space::S2U))
                                    .py(px(space::S0_5U))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s2))
                                    .text_size(px(type_scale::XS3))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.running))
                                    .child(summary_badge),
                            ),
                    )
                    .child(crate::overview_rail::render_session_agents_panel_body(
                        crate::overview_rail::SessionAgentsPanelView {
                            scope: SessionAgentsScope::Active,
                            response: Some(&resp),
                            loading: false,
                            loading_more: false,
                            error: None,
                            notice: Some("목록이 바뀌어 처음부터 다시 불러왔어요."),
                            selected_preview: None,
                            lang,
                            palette,
                        },
                        crate::overview_rail::SessionAgentsPanelActions {
                            on_refresh: Some(Arc::new(|_, _| {})),
                            on_load_more: Some(Arc::new(|_, _, _| {})),
                            ..Default::default()
                        },
                    ));
            }
            Batch5CaptureScene::AgentsPastUnobserved => {
                let resp = sample_batch5_past_unobserved_agents();
                let summary_badge = resp.format_summary_badge(false);
                let preview = resp.items[0].clone();
                root = root
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .text_size(px(type_scale::UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child("이전 실행 · 관측 제한"),
                            )
                            .child(
                                div()
                                    .px(px(space::S2U))
                                    .py(px(space::S0_5U))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s2))
                                    .text_size(px(type_scale::XS3))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.needs))
                                    .child(summary_badge),
                            ),
                    )
                    .child(crate::overview_rail::render_session_agents_panel_body(
                        crate::overview_rail::SessionAgentsPanelView {
                            scope: SessionAgentsScope::Past,
                            response: Some(&resp),
                            loading: false,
                            loading_more: false,
                            error: None,
                            notice: None,
                            selected_preview: Some(&preview),
                            lang,
                            palette,
                        },
                        crate::overview_rail::SessionAgentsPanelActions {
                            on_refresh: Some(Arc::new(|_, _| {})),
                            on_load_more: Some(Arc::new(|_, _, _| {})),
                            ..Default::default()
                        },
                    ));
            }
            Batch5CaptureScene::HandoffChainAndError => {
                let owner_notice = sample_batch5_handoff_notice(true);
                let non_owner_notice = sample_batch5_handoff_notice(false);
                let secret_err = DeskError::HttpStatus {
                    status: 400,
                    message: r#"{"error":{"code":"secret_detected","message":"secret"}}"#
                        .to_string(),
                };
                let actions = div()
                    .flex()
                    .items_center()
                    .gap(px(space::S3U))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg2))
                            .child("변경 취소"),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.running))
                            .child("다시 시도"),
                    )
                    .into_any_element();
                root = root
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("소유자 누적 컨텍스트 인계 (A, B, C → D)"),
                    )
                    .child(crate::thread_pane::render_context_handoff_notice_row(
                        0,
                        &owner_notice,
                        lang,
                        palette,
                    ))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("비소유자 안전 폴백 (원시 accountId 비노출)"),
                    )
                    .child(crate::thread_pane::render_context_handoff_notice_row(
                        1,
                        &non_owner_notice,
                        lang,
                        palette,
                    ))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("컨텍스트 인계 오류 복구 카드 (400 secret_detected)"),
                    )
                    .child(crate::ui_components::nara::nara_context_handoff(
                        crate::ui_components::nara::NaraContextHandoffState::Failed {
                            target_label: "gpt-5.4".to_string(),
                            detail: Some(format_context_handoff_error_ko(&secret_err)),
                        },
                        lang,
                        palette,
                        Some(actions),
                    ));
            }
            Batch5CaptureScene::P1ClosedSlotsAndApproval => {
                use crate::ui_components::nara::{
                    ApprovalWarningKind, ApprovalWarningReason, ApprovalWarningSpec,
                    AttentionToastSpec, AttentionToastTone, ConfirmDangerDialogSpec, PmTaskRowSpec,
                    PmTaskStatusTone, ThreadScheduleRowSpec, render_approval_warning,
                    render_attention_toast_slot, render_confirm_danger_dialog, render_pm_task_row,
                    render_thread_schedule_row,
                };
                let warning = render_approval_warning(
                    ApprovalWarningSpec {
                        request_id: "cap-req-1".to_string(),
                        reasons: vec![
                            ApprovalWarningReason::new(
                                ApprovalWarningKind::SecurityWarning,
                                "외부 명령 실행 전 보안 검토가 필요합니다 (curl https://example.com)",
                            ),
                            ApprovalWarningReason::new(
                                ApprovalWarningKind::HiddenChars,
                                "숨은 방향 제어 문자(<U+202E>)가 포함돼 있어 원문을 확인해야 합니다.",
                            ),
                        ],
                        raw_expanded: true,
                        lang,
                        review_action_label: Some("원문 검토".to_string()),
                        on_toggle_raw: None,
                        on_review: None,
                    },
                    palette,
                );
                let pm_row = render_pm_task_row(
                    PmTaskRowSpec {
                        task_id: "cap-pm-1".to_string(),
                        title: "인증 미들웨어 회귀 점검".to_string(),
                        status_label: "진행 중".to_string(),
                        status_tone: PmTaskStatusTone::Running,
                        summary: "세션 만료 시 401 응답과 재로그인 유도 경로 확인".to_string(),
                        selected: false,
                        interactive: true,
                        on_open_detail: None,
                    },
                    palette,
                );
                let schedule_row = render_thread_schedule_row(
                    ThreadScheduleRowSpec {
                        schedule_id: "cap-sched-1".to_string(),
                        name: "매일 아침 회귀 점검".to_string(),
                        status_summary: "활성 · 매일 09:00".to_string(),
                        next_run_summary: Some("다음 실행: 내일 09:00".to_string()),
                        enabled: true,
                        locked: false,
                        can_edit: true,
                        can_run_now: true,
                        can_toggle: true,
                        lang,
                        on_edit: None,
                        on_run_now: None,
                        on_toggle: None,
                    },
                    palette,
                );
                let toast = render_attention_toast_slot(
                    AttentionToastSpec {
                        target_id: "cap-toast-1".to_string(),
                        summary: "보안 확인 필요: 외부 명령 승인 대기 1건".to_string(),
                        short_hint: Some("확인 화면에서 세부 내용을 검토하세요.".to_string()),
                        tone: AttentionToastTone::Needs,
                        open_label: "확인 열기".to_string(),
                        dismiss_label: "닫기".to_string(),
                        on_open: None,
                        on_dismiss: None,
                        on_hover: None,
                    },
                    palette,
                );
                let confirm = render_confirm_danger_dialog(
                    ConfirmDangerDialogSpec {
                        dialog_id: "cap-confirm-1".to_string(),
                        title: "대화를 영구 삭제할까요?".to_string(),
                        body_lines: vec![
                            "대화 기록이 영구 삭제되며 되돌릴 수 없습니다.".to_string(),
                            "작업 폴더의 파일은 디스크에 그대로 남습니다.".to_string(),
                        ],
                        confirm_label: "영구 삭제".to_string(),
                        cancel_label: "취소".to_string(),
                        destructive: true,
                        confirm_enabled: true,
                        on_confirm: None,
                        on_cancel: None,
                    },
                    palette,
                );
                root = root
                    .child(toast)
                    .children(warning)
                    .child(pm_row)
                    .child(schedule_row)
                    .child(confirm);
            }
            Batch5CaptureScene::U21LiveAgentDetail => {
                let resp = sample_batch5_active_agents();
                let preview = resp.items[0].clone();
                let logs = vec![
                    "schema_check · 마이그레이션 제약 검증 통과".to_string(),
                    "cargo_test · session_agents 12/12 통과".to_string(),
                ];
                let sent = vec!["회귀 케이스 2건도 함께 확인해 줘".to_string()];
                root = root.child(crate::overview_rail::render_session_agents_panel_body_live(
                    crate::overview_rail::SessionAgentsPanelView {
                        scope: SessionAgentsScope::Active,
                        response: Some(&resp),
                        loading: false,
                        loading_more: false,
                        error: None,
                        notice: None,
                        selected_preview: Some(&preview),
                        lang,
                        palette,
                    },
                    crate::overview_rail::SessionAgentLiveDetail {
                        controllable: true,
                        stop_child_thread_id: Some("child-thread-1"),
                        read_only: false,
                        expanded: false,
                        live_logs: &logs,
                        sent_commands: &sent,
                    },
                    crate::overview_rail::SessionAgentsPanelActions {
                        on_close_preview: Some(Arc::new(|_, _| {})),
                        ..Default::default()
                    },
                    crate::overview_rail::SessionAgentLiveDetailActions {
                        on_stop: Some(Arc::new(|_, _, _| {})),
                        on_toggle_expand: Some(Arc::new(|_, _| {})),
                        on_close_panel: Some(Arc::new(|_, _| {})),
                        on_send_steer: Some(Arc::new(|_, _, _, _| {})),
                    },
                ));
            }
            Batch5CaptureScene::Batch6WorkflowReplayAndTrial => {
                let trace = desk_protocol::WorkflowRunStepsResponse {
                    workflow_run: desk_protocol::WorkflowRunRecord {
                        workflow_run_id: "wfrun-20270103".to_string(),
                        workflow_id: "wf-links".to_string(),
                        run_number: Some(3),
                        definition_version: 2,
                        definition_sha256: Some("abc123def456".to_string()),
                        bot_id: "bot-1".to_string(),
                        status: "succeeded".to_string(),
                        step_count: 2,
                        completed_steps: 2,
                        current_step_index: 2,
                        created_at: 0,
                        updated_at: 0,
                    },
                    snapshot: Some(desk_protocol::WorkflowRunSnapshot {
                        version: 2,
                        definition_sha256: "abc123def456".to_string(),
                        behavior_sha256: "beh789".to_string(),
                        nodes: vec![
                            desk_protocol::WorkflowRunSnapshotNode {
                                node_id: "n-1".to_string(),
                                step_index: 0,
                                step_name: "링크 점검 (links.check)".to_string(),
                                kind: "code".to_string(),
                                display_state: "succeeded".to_string(),
                                ..Default::default()
                            },
                            desk_protocol::WorkflowRunSnapshotNode {
                                node_id: "n-2".to_string(),
                                step_index: 1,
                                step_name: "요약 보고 작성".to_string(),
                                kind: "llm".to_string(),
                                display_state: "succeeded".to_string(),
                                ..Default::default()
                            },
                        ],
                    }),
                    steps: Vec::new(),
                    handoffs: Vec::new(),
                };
                let trial = desk_protocol::WorkflowTrialRecord {
                    trial_id: "trial-901".to_string(),
                    bot_id: "bot-1".to_string(),
                    status: "completed".to_string(),
                    revision: 4,
                    verified_trial_receipt: Some(desk_protocol::WorkflowTrialReceipt {
                        status: "valid".to_string(),
                        ..Default::default()
                    }),
                    effects: vec![desk_protocol::WorkflowTrialEffect {
                        effect_kind: "outbound.message".to_string(),
                        target_label: "#ops-alerts".to_string(),
                        disposition: "virtual_only".to_string(),
                        dispatchable: false,
                        ..Default::default()
                    }],
                    ..Default::default()
                };
                root = root
                    .child(
                        crate::bots_pane::bot_workflows_view::render_workflow_trace_box(
                            "bot-1",
                            "wfrun-20",
                            &trace,
                            false,
                            palette,
                            Arc::new(|_, _, _, _| {}),
                        ),
                    )
                    .child(
                        crate::bots_pane::bot_workflows_view::render_workflow_trial_panel(
                            0,
                            Some(&trial),
                            None,
                            true,
                            false,
                            palette,
                            crate::bots_pane::bot_workflows_view::WorkflowTrialActions {
                                on_primary: Arc::new(|| {}),
                                on_toggle_more: std::rc::Rc::new(|_| {}),
                                on_load_tools: Arc::new(|| {}),
                                on_cancel_trial: Arc::new(|| {}),
                                on_delete_trial: Arc::new(|| {}),
                            },
                        ),
                    );
            }
            Batch5CaptureScene::S1RemoteAttachEditDest => {
                let progress = crate::remote_attach::RemoteAttachProgress {
                    destination: "dev@100.64.0.42".to_string(),
                    remote_port: Some(4327),
                    local_port: Some(51432),
                    step_destination: crate::remote_attach::RemoteAttachStepState::Done,
                    step_issue_code: crate::remote_attach::RemoteAttachStepState::Done,
                    step_forward: crate::remote_attach::RemoteAttachStepState::Failed(
                        "3단계(SSH 포워드 및 헬스 확인) 실패: IO error: Connection refused (os error 61)"
                            .to_string(),
                    ),
                    step_verify_exchange: crate::remote_attach::RemoteAttachStepState::Pending,
                    fallback_prevented_notice: Some(
                        "로컬 서버를 대신 띄우지 않았습니다. 원격 주소를 수정하거나 다시 시도해 주세요."
                            .to_string(),
                    ),
                };
                root = root.child(crate::banners::render_remote_attach_card_with_actions(
                    &progress,
                    palette,
                    || {},
                    Some(Box::new(|| {})),
                    Some(Box::new(|| {})),
                ));
            }
        }
        root
    }
}

fn capture_batch5_screenshots(cx: &mut App) {
    let cases = [
        (
            "b5-agents-active-light",
            Batch5CaptureScene::AgentsActive,
            ThemeMode::Light,
            960.0,
            700.0,
        ),
        (
            "b5-agents-active-dark",
            Batch5CaptureScene::AgentsActive,
            ThemeMode::Dark,
            960.0,
            700.0,
        ),
        (
            "b5-agents-past-unobserved-light",
            Batch5CaptureScene::AgentsPastUnobserved,
            ThemeMode::Light,
            960.0,
            700.0,
        ),
        (
            "b5-agents-past-unobserved-dark",
            Batch5CaptureScene::AgentsPastUnobserved,
            ThemeMode::Dark,
            960.0,
            700.0,
        ),
        (
            "b5-agents-narrow-400x640-light",
            Batch5CaptureScene::AgentsActive,
            ThemeMode::Light,
            400.0,
            640.0,
        ),
        (
            "b5-agents-narrow-400x640-dark",
            Batch5CaptureScene::AgentsActive,
            ThemeMode::Dark,
            400.0,
            640.0,
        ),
        (
            "b5-handoff-chain-error-light",
            Batch5CaptureScene::HandoffChainAndError,
            ThemeMode::Light,
            960.0,
            700.0,
        ),
        (
            "b5-handoff-chain-error-dark",
            Batch5CaptureScene::HandoffChainAndError,
            ThemeMode::Dark,
            960.0,
            700.0,
        ),
        (
            "b5-handoff-narrow-400x640-light",
            Batch5CaptureScene::HandoffChainAndError,
            ThemeMode::Light,
            400.0,
            640.0,
        ),
        (
            "b5-handoff-narrow-400x640-dark",
            Batch5CaptureScene::HandoffChainAndError,
            ThemeMode::Dark,
            400.0,
            640.0,
        ),
    ];

    for (name, scene, theme, w, h) in cases {
        let win_handle: AnyWindowHandle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.0), px(0.0)),
                        size(px(w), px(h)),
                    ))),
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                move |_, cx| {
                    cx.new(|_| Batch5ShowcaseView {
                        scene,
                        theme,
                        width: w,
                        height: h,
                    })
                },
            )
            .expect("open Batch 5 showcase window")
            .into();
        let _ = win_handle.update(cx, |_, window, cx| {
            window.draw(cx).clear();
            let _ = name;
            #[cfg(feature = "gallery-observe")]
            if let Some(folder) = std::env::var_os("AF_GPUI_CAPTURE_DIR").map(PathBuf::from) {
                std::fs::create_dir_all(&folder).expect("create AF_GPUI_CAPTURE_DIR");
                std::thread::sleep(Duration::from_millis(60));
                window.draw(cx).clear();
                window.observe_begin();
                window.draw(cx).clear();
                let nodes = window.observe_take();
                assert!(!nodes.is_empty(), "capture {name}: observed 0 layout nodes");
                let (rw, rh, mut bytes) = window
                    .observe_render_image()
                    .expect("observe_render_image Metal frame");
                for px_bgra in bytes.chunks_exact_mut(4) {
                    px_bgra.swap(0, 2);
                }
                let out_path = folder.join(format!("{name}.png"));
                image::save_buffer(&out_path, &bytes, rw, rh, image::ColorType::Rgba8)
                    .expect("save Batch 5 PNG");
                println!("BATCH5_CAPTURE_SAVED|name={name}|size={rw}x{rh}");
            }
        });
    }

    if let Some(mac_b6_folder) = std::env::var_os("AF_MAC_B6_CAPTURE_DIR").map(PathBuf::from) {
        let mac_b6_cases = [
            (
                "01-p1-closed-slots-1280x800-light",
                Batch5CaptureScene::P1ClosedSlotsAndApproval,
                ThemeMode::Light,
                1280.0,
                800.0,
            ),
            (
                "02-p1-closed-slots-1280x800-dark",
                Batch5CaptureScene::P1ClosedSlotsAndApproval,
                ThemeMode::Dark,
                1280.0,
                800.0,
            ),
            (
                "03-p1-closed-slots-400x640-light",
                Batch5CaptureScene::P1ClosedSlotsAndApproval,
                ThemeMode::Light,
                400.0,
                640.0,
            ),
            (
                "04-p1-closed-slots-400x640-dark",
                Batch5CaptureScene::P1ClosedSlotsAndApproval,
                ThemeMode::Dark,
                400.0,
                640.0,
            ),
            (
                "05-u21-live-agent-1280x800-light",
                Batch5CaptureScene::U21LiveAgentDetail,
                ThemeMode::Light,
                1280.0,
                800.0,
            ),
            (
                "06-u21-live-agent-1280x800-dark",
                Batch5CaptureScene::U21LiveAgentDetail,
                ThemeMode::Dark,
                1280.0,
                800.0,
            ),
            (
                "07-u21-live-agent-400x640-light",
                Batch5CaptureScene::U21LiveAgentDetail,
                ThemeMode::Light,
                400.0,
                640.0,
            ),
            (
                "08-u21-live-agent-400x640-dark",
                Batch5CaptureScene::U21LiveAgentDetail,
                ThemeMode::Dark,
                400.0,
                640.0,
            ),
            (
                "09-b6-workflow-replay-trial-1280x800-light",
                Batch5CaptureScene::Batch6WorkflowReplayAndTrial,
                ThemeMode::Light,
                1280.0,
                800.0,
            ),
            (
                "10-b6-workflow-replay-trial-1280x800-dark",
                Batch5CaptureScene::Batch6WorkflowReplayAndTrial,
                ThemeMode::Dark,
                1280.0,
                800.0,
            ),
            (
                "11-b6-workflow-replay-trial-400x640-light",
                Batch5CaptureScene::Batch6WorkflowReplayAndTrial,
                ThemeMode::Light,
                400.0,
                640.0,
            ),
            (
                "12-b6-workflow-replay-trial-400x640-dark",
                Batch5CaptureScene::Batch6WorkflowReplayAndTrial,
                ThemeMode::Dark,
                400.0,
                640.0,
            ),
            (
                "13-s1-remote-attach-1280x800-light",
                Batch5CaptureScene::S1RemoteAttachEditDest,
                ThemeMode::Light,
                1280.0,
                800.0,
            ),
            (
                "14-s1-remote-attach-1280x800-dark",
                Batch5CaptureScene::S1RemoteAttachEditDest,
                ThemeMode::Dark,
                1280.0,
                800.0,
            ),
            (
                "15-s1-remote-attach-400x640-light",
                Batch5CaptureScene::S1RemoteAttachEditDest,
                ThemeMode::Light,
                400.0,
                640.0,
            ),
            (
                "16-s1-remote-attach-400x640-dark",
                Batch5CaptureScene::S1RemoteAttachEditDest,
                ThemeMode::Dark,
                400.0,
                640.0,
            ),
        ];
        std::fs::create_dir_all(&mac_b6_folder).expect("create AF_MAC_B6_CAPTURE_DIR");
        for (name, scene, theme, w, h) in mac_b6_cases {
            let win_handle: AnyWindowHandle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            point(px(0.0), px(0.0)),
                            size(px(w), px(h)),
                        ))),
                        show: false,
                        focus: false,
                        ..Default::default()
                    },
                    move |_, cx| {
                        cx.new(|_| Batch5ShowcaseView {
                            scene,
                            theme,
                            width: w,
                            height: h,
                        })
                    },
                )
                .expect("open Mac B6 P1 showcase window")
                .into();
            let _ = win_handle.update(cx, |_, window, cx| {
                window.draw(cx).clear();
                let _ = (&name, &mac_b6_folder);
                #[cfg(feature = "gallery-observe")]
                {
                    std::thread::sleep(Duration::from_millis(60));
                    window.draw(cx).clear();
                    window.observe_begin();
                    window.draw(cx).clear();
                    let nodes = window.observe_take();
                    assert!(!nodes.is_empty(), "capture {name}: observed 0 layout nodes");
                    let (rw, rh, mut bytes) = window
                        .observe_render_image()
                        .expect("observe_render_image Metal frame");
                    for px_bgra in bytes.chunks_exact_mut(4) {
                        px_bgra.swap(0, 2);
                    }
                    let out_path = mac_b6_folder.join(format!("{name}.png"));
                    image::save_buffer(&out_path, &bytes, rw, rh, image::ColorType::Rgba8)
                        .expect("save Mac B6 P1 PNG");
                    println!(
                        "MAC_B6_P1_CAPTURE_SAVED|name={name}|size={rw}x{rh}|nodes={}",
                        nodes.len()
                    );
                }
            });
        }
    }
}
