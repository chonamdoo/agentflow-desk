#![forbid(unsafe_code)]

#[path = "../src/main.rs"]
mod desk_app_bin;

pub(crate) use desk_app_bin::{
    CenterMode, ConfirmedSessionModelPatch, DeskApp, EmptyProjectSessionFallback,
    PendingDeleteConfirm, ProjectOverview, ProjectSelectionTarget, ProjectTaskItem,
    SessionModelMeta, add_account_modal, add_bot_modal, add_project_modal, agent_config_pane,
    apply_probed_account_recovery, apply_session_model_patch_confirmed,
    apply_session_model_patch_failed, apply_turn_failure_auth_expiry, automations_pane, backend,
    banners, bench, bot_avatars, bot_genui_skills_view, bot_import_views, bots_pane,
    build_delete_confirm_copy, build_sidebar_project_items, channels_ops_view,
    clear_recovered_provider_auth_expiry, cli, composer, connect_wizard_modal, connections_pane,
    diff_pane, evidence_decision_card, factory_incidents_pane, failover_toast, features,
    genui_view, global_search_modal, health_studio, home_start_fresh_button_label, icons, ime,
    inbox_pane, is_active_turn_status, mcp_install_modal, mcp_marketplace_pane, media_preview,
    mobile_pairing_view, model_picker, new_session_modal, next_session_for_project,
    normalize_session_provider_id, provider_accounts_view, remote_attach, reports_pane,
    resolve_active_session_selection, resolve_empty_project_session_fallback,
    resolve_project_selection_target, resolve_session_model_patch, routine_modal, schedule_pane,
    selectable_text, server_host, settings_pane, setup_view,
    should_enter_workspace_empty_on_project_remove, studios_think_pane, surface_state, task_pane,
    theme, thread_pane, ui_components, workbench_git_pane, working_card, workspace_empty_subtitle,
};

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::Parser;
use desk_app_bin::backend::{BackendController, BackendMsg, ConnectionMode, ThreadLoadedPayload};
use desk_app_bin::bench::BenchTracker;
use desk_app_bin::cli::Args;
use desk_protocol::{
    AccountAuthState, AccountQuotaSnapshot, ConnectionState, DeskClient, DeskConfig, DeskState,
    HostCompatibility, HostDeploymentKind, ProfileIsolation, ProviderAccount,
    ProviderAccountAuthMode, ProviderAccountStatus, ProviderAccountWithStatus,
    ProviderAccountsListResponse, ProviderDescriptorDto, ProviderRegistry, RealtimeClient,
    RealtimeNotice, SetupCheck, SetupCheckState, SetupStatusResponse, Snapshot,
    StartSessionOutcome, StartSessionRequest,
};
use gpui::{
    App, AppContext, Application, Bounds, Context, IntoElement, Render, Styled, Window,
    WindowBounds, WindowOptions, canvas, point, px, size,
};
use serde_json::json;

struct TempRealServer {
    child: Child,
    root: PathBuf,
    url: String,
    token: String,
}

impl Drop for TempRealServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn write_executable(path: &Path, body: &str) {
    std::fs::write(path, body).expect("write executable");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
}

fn spawn_real_server_with_unauthorized_claude() -> TempRealServer {
    let bin = desk_app_bin::test_server_bin::af_desk_server_bin();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-gpui-a4-e2e-{}-{nanos}", std::process::id()));
    let home = root.join("home");
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let bin_dir = root.join("fake-bin");
    for dir in [&home, &lock_dir, &data_dir, &bin_dir] {
        std::fs::create_dir_all(dir).expect("mkdir");
    }

    let fake_claude = bin_dir.join("claude");
    write_executable(
        &fake_claude,
        "#!/bin/sh\n\
         if [ \"$1\" = \"--version\" ]; then\n\
           echo '2.1.300 (Claude Code)'\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"auth\" ]; then\n\
           echo '{\"loggedIn\":false}'\n\
           exit 0\n\
         fi\n\
         echo '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":true,\"result\":\"unauthorized\",\"session_id\":\"cl-gpui-a4-1\",\"api_error_status\":401}'\n\
         exit 1\n",
    );

    let migrations_dir = desk_app_bin::test_server_bin::migrations_dir();
    assert!(
        migrations_dir.is_dir(),
        "migrations_dir missing: {}",
        migrations_dir.display()
    );
    let token = format!("gpui-a4-token-{nanos}");
    let mut child = Command::new(&bin)
        .env("HOME", &home)
        .env("AFDESK_HOME", &home)
        .env("AFDESK_TEST", "1")
        .env("AFDESK_ISOLATED_BIN_DIR", &bin_dir)
        .env("AFDESK_TEST_PROVIDER_BIN", &fake_claude)
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_TOKEN", &token)
        .arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg("0")
        .arg("--lock-home")
        .arg(&lock_dir)
        .arg("--data-dir")
        .arg(&data_dir)
        .arg("--migrations-dir")
        .arg(&migrations_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");

    let stdout = child.stdout.take().expect("server stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let mut bound_url = None;
    for _ in 0..40 {
        line.clear();
        let n = reader.read_line(&mut line).expect("read server ready line");
        if n == 0 {
            break;
        }
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(line.trim())
            && val.get("ready").and_then(serde_json::Value::as_bool) == Some(true)
            && let Some(u) = val.get("url").and_then(serde_json::Value::as_str)
        {
            bound_url = Some(u.to_string());
            break;
        }
    }
    let url = bound_url.expect("af-desk-server did not emit ready JSON");
    TempRealServer {
        child,
        root,
        url,
        token,
    }
}

fn ready_account(id: &str, provider: &str, label: &str) -> ProviderAccountWithStatus {
    ProviderAccountWithStatus {
        account: ProviderAccount {
            id: id.to_string(),
            provider_kind: provider.to_string(),
            label: label.to_string(),
            auth_mode: ProviderAccountAuthMode::SubscriptionCli,
            profile_isolation: ProfileIsolation::IsolatedDir,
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
            account_id: id.to_string(),
            auth_state: AccountAuthState::Ready,
            account_email: Some(format!("{provider}@example.com")),
            login_expires_at: None,
            quota_snapshot: AccountQuotaSnapshot {
                windows: Vec::new(),
                worst_remaining_percent: Some(80.0),
                status: "ok".to_string(),
                resets_at: None,
            },
            cooldown_until: None,
            last_checked_at: None,
            host_compatibility: HostCompatibility::LocalOnly,
            error_message: None,
        },
    }
}

struct CapturedServerFailure {
    session_id: String,
    provider: String,
    notice: RealtimeNotice,
    thread_items: Vec<thread_pane::ThreadItemView>,
    seq: u64,
}

fn capture_real_server_auth_required_failure() -> Result<CapturedServerFailure, String> {
    let srv = spawn_real_server_with_unauthorized_claude();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("tokio runtime: {e}"))?;

    rt.block_on(async {
        let cfg = DeskConfig::new(srv.url.clone(), srv.token.clone())
            .map_err(|e| format!("desk config: {e}"))?;
        let client = DeskClient::new(cfg).map_err(|e| format!("desk client: {e}"))?;

        let realtime = RealtimeClient::new(client.clone())
            .start()
            .await
            .map_err(|e| format!("start realtime: {e}"))?;
        let mut notices = realtime.subscribe_notices();

        let snap = client
            .get_snapshot()
            .await
            .map_err(|e| format!("initial snapshot: {e}"))?;

        let start = client
            .start_session(&StartSessionRequest {
                project_id: None,
                provider: Some("claude".to_string()),
                purpose: Some("A4 GPUI auth_required journey".to_string()),
                text: Some("trigger unauthorized 401".to_string()),
                ..Default::default()
            })
            .await
            .map_err(|e| format!("start session: {e}"))?;
        let session_id = match start {
            StartSessionOutcome::Started { session_id, .. }
            | StartSessionOutcome::Queued { session_id, .. }
            | StartSessionOutcome::Joined { session_id } => session_id,
            other => {
                return Err(format!("unexpected start outcome: {other:?}"));
            }
        };

        let deadline = Instant::now() + Duration::from_secs(12);
        let mut received_notice: Option<RealtimeNotice> = None;
        while Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match tokio::time::timeout(remaining, notices.recv()).await {
                Ok(Ok(notice)) => {
                    if matches!(
                        &notice,
                        RealtimeNotice::SessionTurnFailed {
                            session_id: sid,
                            error_code: Some(code),
                            ..
                        } if sid == &session_id && code == "auth_required"
                    ) {
                        received_notice = Some(notice);
                        break;
                    }
                }
                Ok(Err(_)) | Err(_) => break,
            }
        }
        let notice = received_notice.ok_or_else(|| {
            format!("did not receive SessionTurnFailed(auth_required) over /ws for {session_id}")
        })?;

        let session_snap = client
            .get_session_snapshot(&session_id, None)
            .await
            .map_err(|e| format!("get session snapshot: {e}"))?;
        let thread_items = backend::build_thread_items(&session_snap);

        let setup_after = client
            .get_setup_status(false)
            .await
            .map_err(|e| format!("get setup status: {e}"))?;
        let claude_check = setup_after
            .checks
            .iter()
            .find(|c| c.id == "claude")
            .ok_or_else(|| "claude setup check missing".to_string())?;
        if claude_check.logged_in != Some(false) {
            return Err(format!(
                "expected claude logged_in=false after 401 auth_required, got {:?} (initial seq={})",
                claude_check.logged_in, snap.seq
            ));
        }

        realtime.shutdown().await;
        Ok(CapturedServerFailure {
            session_id,
            provider: session_snap.session.provider,
            notice,
            thread_items,
            seq: session_snap.seq,
        })
    })
}

fn verify_desk_app_auth_required_wiring(
    window: &mut Window,
    cx: &mut App,
    captured: CapturedServerFailure,
) -> Result<(), String> {
    let rt = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("tokio runtime: {e}"))?,
    );
    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend_ctrl = Arc::new(BackendController::new(rt, ui_tx));
    let bench = Arc::new(Mutex::new(BenchTracker::new(None, None)));
    let args = Args::parse_from(["desk-gpui"]);
    let app = cx.new(|cx| {
        DeskApp::new(
            window,
            cx,
            &args,
            backend_ctrl.clone(),
            bench,
            ui_rx,
            None,
            ConnectionMode::Local {
                is_standalone: false,
                identity: None,
            },
            None,
            None,
        )
    });
    let session_slot = Arc::new(Mutex::new(None::<String>));
    let gen0 = backend_ctrl.connection_generation();

    let snap: Snapshot = serde_json::from_value(json!({
        "seq": 1,
        "serverVersion": "0.9.1",
        "generatedAt": "2026-12-11T00:00:00Z",
        "settings": {},
        "projects": [],
        "sessions": [
            {
                "id": captured.session_id,
                "role": "orchestrator",
                "provider": captured.provider,
                "purpose": "A4 GPUI auth_required journey",
                "cwd": "/tmp",
                "status": "idle",
                "createdAt": "2026-12-11T00:00:00Z",
                "updatedAt": "2026-12-11T00:00:00Z"
            },
            {
                "id": "sess-codex-healthy",
                "role": "orchestrator",
                "provider": "codex",
                "purpose": "Healthy codex session",
                "cwd": "/tmp",
                "status": "idle",
                "createdAt": "2026-12-11T00:00:00Z",
                "updatedAt": "2026-12-11T00:00:00Z"
            }
        ],
        "inbox": [],
        "runner": { "state": "connected", "providers": [] }
    }))
    .map_err(|e| format!("snapshot json: {e}"))?;
    let desk_state = DeskState {
        snapshot: Some(snap),
        inbox: Vec::new(),
        last_seq: 1,
        connection: ConnectionState::Open,
        resync_count: 0,
        last_error: None,
    };

    let two_accounts = vec![
        ready_account("acct-claude", "claude", "Claude Primary"),
        ready_account("acct-codex", "codex", "Codex Primary"),
    ];
    let accounts_response = ProviderAccountsListResponse {
        accounts: two_accounts.clone(),
        host_kind: HostDeploymentKind::LocalMac,
        is_b_off: false,
    };

    app.update(cx, |a, cx| {
        a.handle_backend_msg(
            BackendMsg::ConnectionSnapshotUpdated(gen0, Box::new(desk_state)),
            &session_slot,
            cx,
        );
        a.provider_accounts_state.registry = ProviderRegistry::new(vec![
            ProviderDescriptorDto {
                id: "claude".to_string(),
                display_name: "Claude Code".to_string(),
                ..Default::default()
            },
            ProviderDescriptorDto {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                ..Default::default()
            },
        ]);
        a.handle_backend_msg(
            BackendMsg::ProviderAccountsLoaded(gen0, 0, Ok(accounts_response.clone())),
            &session_slot,
            cx,
        );
    });

    let needs_login_of = |cx: &App, provider_id: &str| -> Result<bool, String> {
        let a = app.read(cx);
        let row = a
            .provider_accounts_state
            .provider_toggle_rows()
            .into_iter()
            .find(|r| r.id == provider_id)
            .ok_or_else(|| format!("provider row missing: {provider_id}"))?;
        Ok(row.needs_login)
    };

    if needs_login_of(cx, "claude")? || needs_login_of(cx, "codex")? {
        return Err("expected both claude and codex healthy initially".to_string());
    }

    let stale_msg = BackendMsg::SessionTurnFailed {
        connection: gen0 + 99,
        session_id: "sess-codex-healthy".to_string(),
        error_code: Some("auth_required".to_string()),
    };
    app.update(cx, |a, cx| {
        a.handle_backend_msg(stale_msg, &session_slot, cx);
    });
    if needs_login_of(cx, "codex")? {
        return Err("stale-connection SessionTurnFailed must be ignored".to_string());
    }

    let mapped = backend::map_realtime_notice_to_backend_msg(captured.notice, gen0)
        .ok_or_else(|| "map_realtime_notice_to_backend_msg returned None".to_string())?;
    app.update(cx, |a, cx| {
        a.handle_backend_msg(mapped, &session_slot, cx);
    });
    if !needs_login_of(cx, "claude")? {
        return Err(
            "DeskApp::handle_backend_msg(SessionTurnFailed) did not mark claude needs_login"
                .to_string(),
        );
    }
    if needs_login_of(cx, "codex")? {
        return Err("codex must remain unaffected when only claude failed".to_string());
    }

    let now = Instant::now();
    let card = thread_pane::build_thread_working_card_data(
        &captured.session_id,
        "idle",
        false,
        &captured.thread_items,
        None,
        Some(now),
        Some(now),
        Some(1200),
        false,
        false,
        now + Duration::from_secs(2),
    )
    .ok_or_else(|| "failed real-server turn did not build working card".to_string())?;
    let note = card
        .note
        .ok_or_else(|| "working card note missing".to_string())?;
    if note.lead.as_deref() != Some("프로바이더 로그인이 만료되었습니다.") {
        return Err(format!(
            "unexpected working card lead: {:?} (body={})",
            note.lead, note.body
        ));
    }

    app.update(cx, |a, cx| {
        a.provider_accounts_state
            .mark_provider_auth_expired("codex");
        a.handle_backend_msg(
            BackendMsg::ProviderAccountProbeStarted(gen0, 0, "acct-claude".to_string()),
            &session_slot,
            cx,
        );
        a.handle_backend_msg(
            BackendMsg::ProviderAccountActionResult(gen0, 0, Ok(())),
            &session_slot,
            cx,
        );
        a.handle_backend_msg(
            BackendMsg::ProviderAccountsLoaded(gen0, 0, Ok(accounts_response.clone())),
            &session_slot,
            cx,
        );
    });
    if needs_login_of(cx, "claude")? {
        return Err(
            "successful ProbeAccount + ProviderAccountsLoaded(Ready) must clear claude needs_login"
                .to_string(),
        );
    }
    if !needs_login_of(cx, "codex")? {
        return Err(
            "probing acct-claude must not clear the unprobed codex expiry even though codex is Ready"
                .to_string(),
        );
    }
    app.update(cx, |a, _| {
        a.provider_accounts_state
            .clear_provider_auth_expired("codex");
    });

    let thread_gen = app.read(cx).thread_gen.load(Ordering::Relaxed);
    app.update(cx, |a, cx| {
        a.active_session_id = Some(captured.session_id.clone());
        a.handle_backend_msg(
            BackendMsg::ThreadLoaded {
                session_id: captured.session_id.clone(),
                generation: thread_gen,
                result: Ok(ThreadLoadedPayload {
                    title: "Historical Auth Failure".to_string(),
                    status: "idle".to_string(),
                    provider: captured.provider.clone(),
                    items: captured.thread_items.clone(),
                    item_thread_ids: HashMap::new(),
                    raw_item_count: captured.thread_items.len(),
                    work_items: Vec::new(),
                    seq: captured.seq,
                    archived: false,
                    project_archived: false,
                    project_id: None,
                    last_user_prompt: None,
                }),
            },
            &session_slot,
            cx,
        );
    });
    if needs_login_of(cx, "claude")? {
        return Err(
            "re-opening historical ThreadLoaded with past auth_required must not re-mark claude"
                .to_string(),
        );
    }

    let auto_sid = "sess-auto-provider-race".to_string();
    app.update(cx, |a, cx| {
        a.sessions_meta.insert(
            auto_sid.clone(),
            SessionModelMeta {
                role: "orchestrator".to_string(),
                provider: String::new(),
                model: None,
                effort: None,
                account_id: None,
                project_id: None,
                cwd: "/tmp".to_string(),
                branch: None,
                worktree_path: None,
                status: "starting".to_string(),
            },
        );
        a.handle_backend_msg(
            BackendMsg::SessionTurnFailed {
                connection: gen0,
                session_id: auto_sid.clone(),
                error_code: Some("auth_required".to_string()),
            },
            &session_slot,
            cx,
        );
    });
    if needs_login_of(cx, "claude")? {
        return Err("unknown-provider auto session must wait for provider resolution".to_string());
    }

    app.update(cx, |a, cx| {
        a.active_session_id = Some(auto_sid.clone());
        a.handle_backend_msg(
            BackendMsg::ThreadLoaded {
                session_id: auto_sid.clone(),
                generation: thread_gen,
                result: Ok(ThreadLoadedPayload {
                    title: "Auto Session".to_string(),
                    status: "idle".to_string(),
                    provider: "claude".to_string(),
                    items: Vec::new(),
                    item_thread_ids: HashMap::new(),
                    raw_item_count: 0,
                    work_items: Vec::new(),
                    seq: 2,
                    archived: false,
                    project_archived: false,
                    project_id: None,
                    last_user_prompt: None,
                }),
            },
            &session_slot,
            cx,
        );
    });
    if !needs_login_of(cx, "claude")? {
        return Err(
            "pending live SessionTurnFailed for auto session must mark claude once ThreadLoaded resolves provider"
                .to_string(),
        );
    }

    let setup_ok = SetupStatusResponse {
        setup_completed: true,
        ready: true,
        checks: vec![SetupCheck {
            id: "claude".to_string(),
            label: "Claude Code".to_string(),
            state: SetupCheckState::Ok,
            installed: true,
            version: Some("2.1.300".to_string()),
            executable_path: None,
            logged_in: Some(true),
            auth_method: Some("oauth".to_string()),
            account: Some("claude@example.com".to_string()),
            login_expires_at: None,
            login_deferred_to_session: false,
            message: "로그인됨".to_string(),
            detail: None,
            fix: None,
            broken: Vec::new(),
            duration_ms: 1,
        }],
        ..Default::default()
    };
    app.update(cx, |a, cx| {
        a.handle_backend_msg(
            BackendMsg::SetupStatusLoaded(gen0, 0, Ok(setup_ok.clone())),
            &session_slot,
            cx,
        );
    });
    if needs_login_of(cx, "claude")? {
        return Err(
            "SetupStatusLoaded(Ok, logged_in=true) must clear claude needs_login".to_string(),
        );
    }

    let recovered_sid = "sess-auto-before-recovery".to_string();
    app.update(cx, |a, cx| {
        a.sessions_meta.insert(
            recovered_sid.clone(),
            SessionModelMeta {
                role: "orchestrator".to_string(),
                provider: String::new(),
                model: None,
                effort: None,
                account_id: None,
                project_id: None,
                cwd: "/tmp".to_string(),
                branch: None,
                worktree_path: None,
                status: "starting".to_string(),
            },
        );
        a.handle_backend_msg(
            BackendMsg::SessionTurnFailed {
                connection: gen0,
                session_id: recovered_sid.clone(),
                error_code: Some("auth_required".to_string()),
            },
            &session_slot,
            cx,
        );
        a.handle_backend_msg(
            BackendMsg::ProviderAccountProbeStarted(gen0, 0, "acct-claude".to_string()),
            &session_slot,
            cx,
        );
        a.handle_backend_msg(
            BackendMsg::ProviderAccountActionResult(gen0, 0, Ok(())),
            &session_slot,
            cx,
        );
        a.handle_backend_msg(
            BackendMsg::ProviderAccountsLoaded(gen0, 0, Ok(accounts_response.clone())),
            &session_slot,
            cx,
        );
        a.active_session_id = Some(recovered_sid.clone());
        a.handle_backend_msg(
            BackendMsg::ThreadLoaded {
                session_id: recovered_sid.clone(),
                generation: thread_gen,
                result: Ok(ThreadLoadedPayload {
                    title: "Recovered Auto Session".to_string(),
                    status: "idle".to_string(),
                    provider: "claude".to_string(),
                    items: Vec::new(),
                    item_thread_ids: HashMap::new(),
                    raw_item_count: 0,
                    work_items: Vec::new(),
                    seq: 3,
                    archived: false,
                    project_archived: false,
                    project_id: None,
                    last_user_prompt: None,
                }),
            },
            &session_slot,
            cx,
        );
    });
    if needs_login_of(cx, "claude")? {
        return Err(
            "pending unresolved auth_required from before a successful probe recovery must not re-mark claude"
                .to_string(),
        );
    }

    let codex_sid = "sess-auto-codex-across-claude-recovery".to_string();
    app.update(cx, |a, cx| {
        a.sessions_meta
            .insert(codex_sid.clone(), unresolved_session_meta());
        a.handle_backend_msg(
            BackendMsg::SessionTurnFailed {
                connection: gen0,
                session_id: codex_sid.clone(),
                error_code: Some("auth_required".to_string()),
            },
            &session_slot,
            cx,
        );
        a.handle_backend_msg(
            BackendMsg::ProviderAccountProbeStarted(gen0, 0, "acct-claude".to_string()),
            &session_slot,
            cx,
        );
        a.handle_backend_msg(
            BackendMsg::ProviderAccountActionResult(gen0, 0, Ok(())),
            &session_slot,
            cx,
        );
        a.handle_backend_msg(
            BackendMsg::ProviderAccountsLoaded(gen0, 0, Ok(accounts_response.clone())),
            &session_slot,
            cx,
        );
        a.active_session_id = Some(codex_sid.clone());
        a.handle_backend_msg(
            resolved_thread_loaded(&codex_sid, thread_gen, "codex", 4),
            &session_slot,
            cx,
        );
    });
    if !needs_login_of(cx, "codex")? {
        return Err(
            "claude probe recovery must not erase an unresolved pending auth_required that later resolves to codex"
                .to_string(),
        );
    }
    if needs_login_of(cx, "claude")? {
        return Err("codex pending resolution must not mark claude".to_string());
    }
    app.update(cx, |a, _| {
        a.provider_accounts_state
            .clear_provider_auth_expired("codex");
    });

    let setup_claude_sid = "sess-auto-claude-before-setup-recovery".to_string();
    let setup_codex_sid = "sess-auto-codex-before-setup-recovery".to_string();
    app.update(cx, |a, cx| {
        for sid in [&setup_claude_sid, &setup_codex_sid] {
            a.sessions_meta
                .insert(sid.clone(), unresolved_session_meta());
            a.handle_backend_msg(
                BackendMsg::SessionTurnFailed {
                    connection: gen0,
                    session_id: sid.clone(),
                    error_code: Some("auth_required".to_string()),
                },
                &session_slot,
                cx,
            );
        }
        a.handle_backend_msg(
            BackendMsg::SetupStatusLoaded(gen0, 0, Ok(setup_ok.clone())),
            &session_slot,
            cx,
        );
        a.active_session_id = Some(setup_claude_sid.clone());
        a.handle_backend_msg(
            resolved_thread_loaded(&setup_claude_sid, thread_gen, "claude", 5),
            &session_slot,
            cx,
        );
    });
    if needs_login_of(cx, "claude")? {
        return Err(
            "pending auth_required resolved to claude after SetupStatusLoaded claude recovery must not re-mark claude"
                .to_string(),
        );
    }
    app.update(cx, |a, cx| {
        a.active_session_id = Some(setup_codex_sid.clone());
        a.handle_backend_msg(
            resolved_thread_loaded(&setup_codex_sid, thread_gen, "codex", 6),
            &session_slot,
            cx,
        );
    });
    if !needs_login_of(cx, "codex")? {
        return Err(
            "SetupStatusLoaded claude recovery must not erase pending auth_required that resolves to codex"
                .to_string(),
        );
    }
    if needs_login_of(cx, "claude")? {
        return Err(
            "codex pending resolution after setup recovery must not mark claude".to_string(),
        );
    }

    println!(
        "auth_required_real_server_journey: PASSED (real /ws auth_required -> DeskApp claude needs_login=true codex=false, stale epoch ignored, ProbeAccount+ProviderAccountsLoaded recovery, historical ThreadLoaded non-replay, auto-session deferred resolution, SetupStatusLoaded recovery, probe recovery scoped to probed provider, pending recovery scoped per provider for probe and SetupStatusLoaded)"
    );
    Ok(())
}

fn unresolved_session_meta() -> SessionModelMeta {
    SessionModelMeta {
        role: "orchestrator".to_string(),
        provider: String::new(),
        model: None,
        effort: None,
        account_id: None,
        project_id: None,
        cwd: "/tmp".to_string(),
        branch: None,
        worktree_path: None,
        status: "starting".to_string(),
    }
}

fn resolved_thread_loaded(
    session_id: &str,
    generation: u64,
    provider: &str,
    seq: u64,
) -> BackendMsg {
    BackendMsg::ThreadLoaded {
        session_id: session_id.to_string(),
        generation,
        result: Ok(ThreadLoadedPayload {
            title: "Resolved Auto Session".to_string(),
            status: "idle".to_string(),
            provider: provider.to_string(),
            items: Vec::new(),
            item_thread_ids: HashMap::new(),
            raw_item_count: 0,
            work_items: Vec::new(),
            seq,
            archived: false,
            project_archived: false,
            project_id: None,
            last_user_prompt: None,
        }),
    }
}

struct JourneyProbeRoot {
    captured: Mutex<Option<CapturedServerFailure>>,
}

impl Render for JourneyProbeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let captured = self
            .captured
            .lock()
            .expect("captured")
            .take()
            .expect("captured failure");
        let cell = Mutex::new(Some(captured));
        canvas(
            move |_, window, cx| {
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    let data = cell
                        .lock()
                        .expect("cell")
                        .take()
                        .expect("captured failure once");
                    verify_desk_app_auth_required_wiring(window, cx, data)
                }));
                match outcome {
                    Ok(Ok(())) => std::process::exit(0),
                    Ok(Err(err)) => {
                        eprintln!("FAIL: {err}");
                        std::process::exit(1);
                    }
                    Err(_) => {
                        eprintln!(
                            "FAIL: unexpected panic during auth_required_real_server_journey"
                        );
                        std::process::exit(1);
                    }
                }
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

fn main() {
    let captured = match capture_real_server_auth_required_failure() {
        Ok(c) => c,
        Err(err) => {
            eprintln!("FAIL: {err}");
            std::process::exit(1);
        }
    };
    Application::new().run(move |cx: &mut App| {
        let bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
        if let Err(err) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            move |_, cx| {
                cx.new(|_| JourneyProbeRoot {
                    captured: Mutex::new(Some(captured)),
                })
            },
        ) {
            eprintln!("FAIL: failed to open hidden DeskApp window: {err}");
            std::process::exit(1);
        }
    });
}
