#![forbid(unsafe_code)]

#[path = "../src/main.rs"]
mod desk_app_bin;

pub(crate) use desk_app_bin::{
    CenterMode, ConfirmedSessionModelPatch, DeskApp, EmptyProjectSessionFallback,
    PendingDeleteConfirm, ProjectOverview, ProjectSelectionTarget, ProjectTaskItem,
    SessionModelMeta, add_account_modal, add_bot_modal, add_project_modal, agent_config_pane,
    apply_session_model_patch_confirmed, apply_session_model_patch_failed,
    apply_turn_failure_auth_expiry, automations_pane, backend, banners, bench, bot_avatars,
    bot_genui_skills_view, bot_import_views, bot_mention_candidate, bots_pane,
    build_delete_confirm_copy, build_sidebar_project_items, channels_ops_view, cli, composer,
    connect_wizard_modal, connections_pane, diff_pane, evidence_decision_card,
    factory_incidents_pane, failover_toast, features, genui_view, global_search_modal,
    health_studio, home_start_fresh_button_label, icons, ime, inbox_pane, is_active_turn_status,
    mcp_install_modal, mcp_marketplace_pane, media_preview, mobile_pairing_view, model_picker,
    new_session_modal, next_session_for_project, normalize_session_provider_id,
    provider_accounts_view, remote_attach, reports_pane, resolve_active_session_selection,
    resolve_empty_project_session_fallback, resolve_project_selection_target,
    resolve_session_model_patch, routine_modal, schedule_pane, selectable_text, server_host,
    settings_pane, setup_view, should_enter_workspace_empty_on_project_remove, studios_think_pane,
    surface_state, task_pane, theme, thread_pane, ui_components, workbench_git_pane, working_card,
    workspace_empty_subtitle,
};

use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    AccountAuthState, AccountQuotaSnapshot, DeskClient, DeskConfig, HostCompatibility,
    ProfileIsolation, ProviderAccount, ProviderAccountAuthMode, ProviderAccountStatus,
    ProviderAccountWithStatus, RealtimeClient, RealtimeNotice, StartSessionOutcome,
    StartSessionRequest,
};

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

fn find_server_bin() -> PathBuf {
    if let Ok(p) = std::env::var("AF_DESK_SERVER_BIN") {
        return PathBuf::from(p);
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for profile in ["release", "debug"] {
        let candidate = manifest
            .join("..")
            .join("..")
            .join("..")
            .join("..")
            .join("server-rs")
            .join("target")
            .join(profile)
            .join("af-desk-server");
        if candidate.is_file() {
            return candidate;
        }
    }
    manifest
        .join("..")
        .join("..")
        .join("..")
        .join("..")
        .join("server-rs")
        .join("target")
        .join("debug")
        .join("af-desk-server")
}

fn write_executable(path: &Path, body: &str) {
    std::fs::write(path, body).expect("write executable");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
}

fn spawn_real_server_with_unauthorized_claude() -> TempRealServer {
    let bin = find_server_bin();
    assert!(
        bin.is_file(),
        "af-desk-server binary missing at {}",
        bin.display()
    );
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

    let migrations_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../server-rs/crates/af-desk-db/migrations");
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

#[test]
fn real_server_auth_required_turn_updates_gpui_working_card_and_provider_reauth_state() {
    let srv = spawn_real_server_with_unauthorized_claude();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");

    rt.block_on(async {
        let cfg = DeskConfig::new(srv.url.clone(), srv.token.clone()).expect("desk config");
        let client = DeskClient::new(cfg).expect("desk client");

        let realtime = RealtimeClient::new(client.clone())
            .start()
            .await
            .expect("start realtime");
        let mut notices = realtime.subscribe_notices();

        let snap = client.get_snapshot().await.expect("initial snapshot");

        let start = client
            .start_session(&StartSessionRequest {
                project_id: None,
                provider: Some("claude".to_string()),
                purpose: Some("GPUI A4 auth_required verification".to_string()),
                text: Some("hello".to_string()),
                ..Default::default()
            })
            .await
            .expect("start session");
        let session_id = match start {
            StartSessionOutcome::Started { session_id, .. }
            | StartSessionOutcome::Queued { session_id, .. }
            | StartSessionOutcome::Joined { session_id } => session_id,
            other => panic!("unexpected start outcome: {other:?}"),
        };

        let mut ws_error_code: Option<String> = None;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout(Duration::from_millis(500), notices.recv()).await {
                Ok(Ok(RealtimeNotice::SessionTurnFailed {
                    session_id: ev_sid,
                    error_code,
                    ..
                })) if ev_sid == session_id => {
                    ws_error_code = error_code;
                    break;
                }
                Ok(Ok(_)) | Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {}
                Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => {
                    panic!("realtime notice channel closed before SessionTurnFailed");
                }
                Err(_) => {}
            }
        }
        assert_eq!(
            ws_error_code.as_deref(),
            Some("auth_required"),
            "real /ws must emit SessionTurnFailed with code=auth_required"
        );

        let mapped = backend::map_realtime_notice_to_backend_msg(
            RealtimeNotice::SessionTurnFailed {
                session_id: session_id.clone(),
                turn_id: None,
                error_code: ws_error_code.clone(),
                error_message: Some("unauthorized".to_string()),
            },
            1,
        );
        assert!(matches!(
            mapped,
            Some(backend::BackendMsg::SessionTurnFailed {
                session_id: ref sid,
                error_code: Some(ref code),
            }) if sid == &session_id && code == "auth_required"
        ));

        let session_snap = client
            .get_session_snapshot(&session_id, None)
            .await
            .expect("session snapshot");
        assert_eq!(
            backend::latest_session_turn_error_code(&session_snap).as_deref(),
            Some("auth_required")
        );

        let thread_items = backend::build_thread_items(&session_snap);
        let now = Instant::now();
        let card = thread_pane::build_thread_working_card_data(
            &session_id,
            "idle",
            false,
            &thread_items,
            None,
            Some(now),
            Some(now),
            Some(1_000),
            false,
            false,
            now + Duration::from_secs(2),
        )
        .expect("working card for failed turn");
        assert_eq!(card.visual_state, working_card::WorkingVisualState::Failed);
        let note = card.note.expect("working card failure note");
        assert_eq!(
            note.lead.as_deref(),
            Some("프로바이더 로그인이 만료되었습니다.")
        );
        assert!(note.body.contains("다시 로그인"));

        let mut accounts_state = provider_accounts_view::ProviderAccountsViewState::default();
        accounts_state.sync_from_snapshot(&snap);
        accounts_state.accounts = vec![ProviderAccountWithStatus {
            account: ProviderAccount {
                id: "acct-claude-default".to_string(),
                provider_kind: "claude".to_string(),
                label: "Claude".to_string(),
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
                account_id: "acct-claude-default".to_string(),
                auth_state: AccountAuthState::Ready,
                account_email: Some("dev@example.com".to_string()),
                login_expires_at: None,
                quota_snapshot: AccountQuotaSnapshot {
                    windows: Vec::new(),
                    worst_remaining_percent: Some(50.0),
                    status: "ok".to_string(),
                    resets_at: None,
                },
                cooldown_until: None,
                last_checked_at: None,
                host_compatibility: HostCompatibility::LocalOnly,
                error_message: None,
            },
        }];
        assert!(
            !accounts_state
                .provider_toggle_rows()
                .iter()
                .find(|row| row.id == "claude")
                .expect("claude toggle row")
                .needs_login
        );

        assert!(apply_turn_failure_auth_expiry(
            &mut accounts_state,
            &session_snap.session.provider,
            ws_error_code.as_deref(),
        ));
        let claude_row = accounts_state
            .provider_toggle_rows()
            .into_iter()
            .find(|row| row.id == "claude")
            .expect("claude toggle row after auth_required");
        assert!(claude_row.needs_login);

        let setup_after = client.get_setup_status(false).await.expect("setup status");
        let claude_check = setup_after
            .checks
            .iter()
            .find(|c| c.id == "claude")
            .expect("claude setup check");
        assert_eq!(claude_check.logged_in, Some(false));

        realtime.shutdown().await;
    });
}
