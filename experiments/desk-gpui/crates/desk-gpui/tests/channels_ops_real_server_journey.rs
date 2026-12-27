use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    Capabilities, ConfirmChannelPairingBody, ConnectorTransportMode, DeskClient, DeskConfig,
    ExternalConnectorKind, RequestChannelPairingBody, UpsertConnectorRequest,
};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, AsyncApp, AvailableSpace, Bounds, Context,
    Entity, IntoElement, ParentElement, Pixels, Render, Styled, Window, WindowBounds,
    WindowOptions, canvas, div, point, px, size,
};
use ring::hmac;
use serde_json::{Value, json};

use crate::automations_pane::{AutomationsPane, AutomationsPaneCallbacks};
use crate::channels_ops_view::{ChannelsOpsTab, ChannelsOpsView, TicketsLoadState};
use crate::composer::decode_base64;
use crate::connect_wizard_modal::ConnectWizardState;
use crate::theme::{ThemeMode, ThemePalette, space};

const WIZARD_SECRET: &str = "synthetic-wizard-signing-value";
const WEBHOOK_SECRET: &str = "synthetic-webhook-signing-value";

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

fn resolve_desk_server_bin() -> PathBuf {
    if let Some(bin) = std::env::var_os("AF_DESK_SERVER_BIN").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(bin);
        assert!(
            path.is_file(),
            "AF_DESK_SERVER_BIN does not point to an existing file: {}",
            path.display()
        );
        return path;
    }

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let server_manifest = manifest_dir.join("../../../../server-rs/Cargo.toml");
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest_dir.join("../../../../server-rs/target"));
    let candidate = target_dir.join("debug/af-desk-server");
    if candidate.is_file() {
        return candidate;
    }

    let status = Command::new("cargo")
        .args(["build", "--locked", "--manifest-path"])
        .arg(&server_manifest)
        .args(["-p", "af-desk-server", "--bin", "af-desk-server"])
        .env("CARGO_TARGET_DIR", &target_dir)
        .status()
        .expect("invoke cargo build for af-desk-server");
    assert!(status.success(), "cargo build af-desk-server failed");
    assert!(
        candidate.is_file(),
        "af-desk-server binary missing after build: {}",
        candidate.display()
    );
    candidate
}

fn write_delegate_fake_af(bin_dir: &Path, data_dir: &Path, repo_dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(bin_dir).expect("create fake af bin_dir");
    let af_bin = bin_dir.join("af");
    let data_dir_str = data_dir.display().to_string();
    let repo_dir_str = repo_dir.display().to_string();
    let script = format!(
        r#"#!/bin/sh
if [ "$1" = "state-root" ]; then
  printf '{{"resolved":"{data_dir_str}"}}\n'
  exit 0
fi
if [ "$1" = "host" ] && [ "$2" = "id" ]; then
  printf '0190a1b2-c3d4-7e5f-8a9b-0000000000bb\n'
  exit 0
fi
if [ "$1" = "project" ] && [ "$2" = "add" ]; then
  sqlite3 "{data_dir_str}/projection.db" "CREATE TABLE IF NOT EXISTS projects (id TEXT PRIMARY KEY, path TEXT NOT NULL, kit_json TEXT); INSERT OR REPLACE INTO projects (id, path, kit_json) VALUES ('proj-del-e2e', '{repo_dir_str}', NULL);"
  printf '{{"project":{{"id":"proj-del-e2e","path":"{repo_dir_str}"}},"added":true,"kit":{{"action":"unchanged","version":"2.0.0","capabilities":[]}}}}\n'
  exit 0
fi
if [ "$1" = "start" ]; then
  printf '{{"requested":"req-del-e2e","origin":"desktop","run":"run-del-e2e"}}\n'
  exit 0
fi
if [ "$1" = "status" ]; then
  printf '{{"schema":"af-board/1","projects":[{{"id":"proj-del-e2e","path":"{repo_dir_str}","board":{{"cards":[],"runs":[],"requests":[]}}}}]}}\n'
  exit 0
fi
if [ "$1" = "board" ]; then
  printf '{{"projects":[]}}\n'
  exit 0
fi
exit 0
"#,
    );
    std::fs::write(&af_bin, script).expect("write fake af script");
    std::fs::set_permissions(&af_bin, std::fs::Permissions::from_mode(0o755)).expect("chmod af");
    std::fs::write(
        data_dir.join("tools.lock.json"),
        serde_json::json!({
            "schema": 1,
            "af": { "path": af_bin.display().to_string() }
        })
        .to_string(),
    )
    .expect("write tools.lock.json");
    af_bin
}

fn start_isolated_desk_server(
    root: &Path,
    data_dir: &Path,
    fake_host_home: &Path,
    af_bin: &Path,
    token: &str,
) -> (String, ChildGuard) {
    let bin = resolve_desk_server_bin();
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
        .env("AF_BIN", af_bin)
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

fn send_signed_webhook(base_url: &str, token: &str, secret: &str, text: &str) -> u16 {
    let body = serde_json::json!({ "text": text }).to_string();
    let sent_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let signature: String = hmac::sign(
        &hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes()),
        format!("{sent_at}.{body}").as_bytes(),
    )
    .as_ref()
    .iter()
    .map(|byte| format!("{byte:02x}"))
    .collect();
    let address = base_url.trim_start_matches("http://").trim_end_matches('/');
    let mut stream = TcpStream::connect(address).expect("connect to the isolated server");
    write!(
        stream,
        "POST /api/webhooks/telegram HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nx-agentflow-timestamp: {sent_at}\r\nx-agentflow-signature: sha256={signature}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .expect("send the webhook");
    let mut answer = String::new();
    stream
        .read_to_string(&mut answer)
        .expect("read the webhook answer");
    answer
        .split_whitespace()
        .nth(1)
        .and_then(|status| status.parse().ok())
        .expect("webhook status")
}

async fn save_from_the_wizard(client: &DeskClient, bot_token: &str, signing: &str) {
    let mut wizard = ConnectWizardState::default();
    wizard.reset_for_kind(ExternalConnectorKind::Telegram, false);
    wizard
        .primary_secret_composer
        .replace_text_in_range(None, bot_token);
    wizard
        .signing_secret_composer
        .replace_text_in_range(None, signing);
    let request = wizard.build_upsert_request().expect("wizard request");
    client
        .upsert_unified_connector(&request)
        .await
        .expect("save the connection from the wizard");
}

async fn check_wizard_signing_secret(client: &DeskClient, base_url: &str, token: &str) {
    let send = |secret, text| send_signed_webhook(base_url, token, secret, text);
    save_from_the_wizard(client, "synthetic-bot-value", WIZARD_SECRET).await;
    assert_eq!(send(WIZARD_SECRET, "right"), 200);
    assert_eq!(send("synthetic-wrong-value", "wrong"), 401);
    save_from_the_wizard(client, "synthetic-next-bot-value", "").await;
    assert_eq!(
        send(WIZARD_SECRET, "after a blank save"),
        200,
        "saving with a blank signing secret lost the saved one"
    );
    client
        .delete_unified_connector("telegram-primary")
        .await
        .expect("remove the wizard connection");
}

async fn check_delegate_af_real_server(client: &DeskClient, repo_dir: &Path) {
    let repo_str = repo_dir.to_str().expect("repo_dir utf8");
    client
        .add_project_by_path_detailed(repo_str)
        .await
        .expect("register project via /api/af/project-add");
    let project_id = "proj-del-e2e".to_string();

    let comps = client
        .list_af_compositions(&project_id)
        .await
        .expect("list_af_compositions should succeed");
    assert_eq!(comps.project, project_id);

    let bot_l0 = client
        .create_bot(&desk_protocol::CreateBotRequest {
            slug: "delegate-af-e2e-l0".to_string(),
            display_name: "Delegate AF L0 Bot".to_string(),
            kind: "worker".to_string(),
            role: "coding delegation check".to_string(),
            autonomy_level: 0,
            ..Default::default()
        })
        .await
        .expect("create l0 bot for delegate-af check");

    let l0_outcome = client
        .delegate_bot_af(
            &bot_l0.bot_id,
            &desk_protocol::BotDelegateAfRequest {
                task: "Should require approval".to_string(),
                project_id: project_id.clone(),
                composition: None,
                conversation_id: bot_l0.conversation_id.clone(),
            },
        )
        .await
        .expect("l0 delegate_bot_af should decode cleanly");
    assert!(
        matches!(
            l0_outcome,
            desk_protocol::DelegateAfOutcome::Refused {
                status: 409,
                code: Some(ref c),
                ..
            } if c == "approval_required"
        ),
        "expected 409 approval_required for L0 bot, got {l0_outcome:?}"
    );

    let bot_paused = client
        .create_bot(&desk_protocol::CreateBotRequest {
            slug: "delegate-af-e2e-paused".to_string(),
            display_name: "Delegate AF Paused Bot".to_string(),
            kind: "worker".to_string(),
            role: "coding delegation paused check".to_string(),
            autonomy_level: 3,
            ..Default::default()
        })
        .await
        .expect("create paused candidate bot");
    client
        .patch_bot(
            &bot_paused.bot_id,
            &desk_protocol::BotPatchRequest {
                state: Some("paused".to_string()),
                ..Default::default()
            },
        )
        .await
        .expect("pause bot");
    let paused_outcome = client
        .delegate_bot_af(
            &bot_paused.bot_id,
            &desk_protocol::BotDelegateAfRequest {
                task: "Should be blocked while paused".to_string(),
                project_id: project_id.clone(),
                composition: None,
                conversation_id: bot_paused.conversation_id.clone(),
            },
        )
        .await
        .expect("paused delegate_bot_af should decode cleanly");
    assert!(
        matches!(
            paused_outcome,
            desk_protocol::DelegateAfOutcome::Refused {
                status: 409,
                code: Some(ref c),
                ..
            } if c == "scope_paused"
        ),
        "expected 409 scope_paused for paused bot, got {paused_outcome:?}"
    );

    let bot_l3 = client
        .create_bot(&desk_protocol::CreateBotRequest {
            slug: "delegate-af-e2e-l3".to_string(),
            display_name: "Delegate AF L3 Bot".to_string(),
            kind: "worker".to_string(),
            role: "coding delegation l3 check".to_string(),
            autonomy_level: 3,
            ..Default::default()
        })
        .await
        .expect("create l3 bot for delegate-af check");

    let l3_outcome = client
        .delegate_bot_af(
            &bot_l3.bot_id,
            &desk_protocol::BotDelegateAfRequest {
                task: "Add delegate-af unit check".to_string(),
                project_id: project_id.clone(),
                composition: None,
                conversation_id: bot_l3.conversation_id.clone(),
            },
        )
        .await
        .expect("l3 delegate_bot_af should decode cleanly");
    assert!(
        matches!(
            l3_outcome,
            desk_protocol::DelegateAfOutcome::Delegated { .. }
                | desk_protocol::DelegateAfOutcome::NotDelegated { .. }
        ),
        "expected delegated or not-delegated outcome for L3 bot, got {l3_outcome:?}"
    );

    let room = client
        .create_room(&desk_protocol::CreateRoomRequest {
            room_id: None,
            name: "Delegate AF Room".to_string(),
            mode: "pipeline".to_string(),
            coordinator_bot_id: Some(bot_l3.bot_id.clone()),
            member_bot_ids: vec![bot_l3.bot_id.clone()],
            max_hops: Some(2),
            starter_prompt: None,
        })
        .await
        .expect("create room for delegate-af check");

    let room_outcome = client
        .delegate_room_af(
            &room.room_id,
            &desk_protocol::RoomDelegateAfRequest {
                task: "Add room delegate-af check".to_string(),
                project_id: project_id.clone(),
                composition: None,
                bot_id: Some(bot_l3.bot_id.clone()),
            },
        )
        .await
        .expect("delegate_room_af should decode cleanly");
    assert!(
        matches!(
            room_outcome,
            desk_protocol::DelegateAfOutcome::Delegated { .. }
                | desk_protocol::DelegateAfOutcome::NotDelegated { .. }
        ),
        "expected delegated or not-delegated outcome for active room, got {room_outcome:?}"
    );

    client
        .archive_room(&room.room_id)
        .await
        .expect("archive delegate-af room");
    let archived_outcome = client
        .delegate_room_af(
            &room.room_id,
            &desk_protocol::RoomDelegateAfRequest {
                task: "Should fail when archived".to_string(),
                project_id,
                composition: None,
                bot_id: Some(bot_l3.bot_id.clone()),
            },
        )
        .await
        .expect("archived room delegate_room_af should decode cleanly");
    assert!(
        matches!(
            archived_outcome,
            desk_protocol::DelegateAfOutcome::Refused {
                status: 409,
                code: Some(ref c),
                ..
            } if c == "room_archived"
        ),
        "expected room_archived refusal, got {archived_outcome:?}"
    );
}

struct SeededServerState {
    client: DeskClient,
    capabilities: Option<Capabilities>,
    confirmed_id: String,
    pending_id: String,
}

fn seed_real_pairings_and_verify_501(
    rt: &tokio::runtime::Runtime,
    base_url: &str,
    token: &str,
) -> SeededServerState {
    rt.block_on(async {
        let health = DeskClient::probe_health(base_url)
            .await
            .expect("probe_health");
        assert!(health.ok, "af-desk-server health not ok: {health:?}");

        let client = DeskClient::new(DeskConfig::new(base_url, token).expect("DeskConfig"))
            .expect("DeskClient");

        let patched_cap = client
            .patch_settings(&serde_json::json!({ "autonomy": { "unattendedCap": "supervised" } }))
            .await
            .expect("patch unattendedCap");
        assert_eq!(patched_cap["autonomy"]["unattendedCap"], "supervised");
        let role_packs = client
            .list_bot_role_packs(None)
            .await
            .expect("list role packs");
        assert!(!role_packs.is_empty());
        let bot_2878 = client
            .create_bot(&desk_protocol::CreateBotRequest {
                slug: "channels-2878-verify".to_string(),
                display_name: "Channels 2878 Verify".to_string(),
                kind: "worker".to_string(),
                role: "qa verification".to_string(),
                autonomy_level: 0,
                ..Default::default()
            })
            .await
            .expect("create bot for 2878 check");
        let mismatch_rel = client
            .install_bot_skill_release(
                &bot_2878.bot_id,
                &desk_protocol::InstallBotSkillReleaseRequest {
                    id: "qa-summary".to_string(),
                    version: "1.0.0".to_string(),
                    expected_tree_sha256: "0".repeat(64),
                },
            )
            .await;
        assert!(matches!(
            mismatch_rel,
            Err(desk_protocol::DeskError::HttpStatus { status: 409, .. })
        ));
        let promote_err = client
            .promote_session(
                "missing-everyday",
                &desk_protocol::PromoteSessionRequest::for_target(
                    desk_protocol::PromoteSessionTarget::Note,
                ),
            )
            .await;
        match promote_err {
            Err(desk_protocol::DeskError::HttpStatus { status, message }) => {
                assert_eq!(status, 404, "expected 404 for missing session: {message}");
                assert!(
                    message.contains("not_found") || message.contains("session"),
                    "unexpected promote error body: {message}"
                );
            }
            other => panic!("expected 404 promote error, got {other:?}"),
        }
        let revise_err = client
            .revise_swarm_batch(
                "nonexistent-proj",
                "missing-batch",
                &desk_protocol::SwarmBatchReviseRequest {
                    plan_sha: "abcdef0123456789".to_string(),
                    base_oid: None,
                    slices: vec![
                        desk_protocol::SwarmBatchReviseSliceRequest {
                            slice_ref: "s1".to_string(),
                            task: "Task one".to_string(),
                            owned_paths: vec!["a.rs".to_string()],
                            acceptance_command: "cargo test".to_string(),
                            provider: "provider-a".to_string(),
                            model: "model-x".to_string(),
                            effort: None,
                            composition: None,
                        },
                        desk_protocol::SwarmBatchReviseSliceRequest {
                            slice_ref: "s2".to_string(),
                            task: "Task two".to_string(),
                            owned_paths: vec!["b.rs".to_string()],
                            acceptance_command: "cargo test".to_string(),
                            provider: "provider-a".to_string(),
                            model: "model-x".to_string(),
                            effort: None,
                            composition: None,
                        },
                    ],
                },
            )
            .await;
        match revise_err {
            Err(desk_protocol::DeskError::HttpStatus { status, message }) => {
                assert!(
                    matches!(status, 400 | 404 | 409),
                    "unexpected revise status {status}: {message}"
                );
            }
            other => panic!("expected structured revise error, got {other:?}"),
        }
        let gc_err = client
            .post_af_gc("nonexistent-proj", "01900000-0000-7000-8000-000000000000")
            .await;
        match gc_err {
            Err(desk_protocol::DeskError::HttpStatus { status, message }) => {
                assert!(
                    matches!(status, 404 | 409 | 501 | 503),
                    "unexpected gc status {status}: {message}"
                );
                assert!(
                    message.contains("not_found")
                        || message.contains("capability_unavailable")
                        || message.contains("af.gc_run")
                        || message.contains("project"),
                    "unexpected gc error body: {message}"
                );
            }
            other => panic!("expected structured gc error, got {other:?}"),
        }
        let _ = client
            .patch_settings(&serde_json::json!({ "autonomy": { "unattendedCap": null } }))
            .await;

        let req_confirmed = client
            .request_channel_pairing(&RequestChannelPairingBody {
                provider: "telegram".to_string(),
                sender_id: "tg_journey_ops_1".to_string(),
                display_name: "Journey Ops Phone".to_string(),
                requested_scopes: vec!["board:read".to_string(), "action:approve".to_string()],
                allowed_projects: vec!["proj-journey".to_string()],
            })
            .await
            .expect("request confirmed pairing");
        let confirmed_id = req_confirmed
            .id
            .clone()
            .or_else(|| {
                req_confirmed
                    .pending
                    .as_ref()
                    .map(|p| p.effective_id().to_string())
            })
            .expect("confirmed pairing id");
        let code = req_confirmed
            .confirmation_code
            .clone()
            .expect("confirmation code");
        let confirm_resp = client
            .confirm_channel_pairing(&ConfirmChannelPairingBody {
                id: confirmed_id.clone(),
                pairing_id: confirmed_id.clone(),
                confirmation_code: code,
                confirmed_human: true,
            })
            .await
            .expect("confirm channel pairing");
        assert!(confirm_resp.ok, "confirm response not ok: {confirm_resp:?}");
        let confirmed_id = confirm_resp
            .record
            .as_ref()
            .map(|r| r.effective_id().to_string())
            .or_else(|| confirm_resp.id.clone())
            .unwrap_or(confirmed_id);

        let req_pending = client
            .request_channel_pairing(&RequestChannelPairingBody {
                provider: "slack".to_string(),
                sender_id: "U_JOURNEY_PEND".to_string(),
                display_name: "Journey Pending Reviewer".to_string(),
                requested_scopes: vec!["board:read".to_string()],
                allowed_projects: Vec::new(),
            })
            .await
            .expect("request pending pairing");
        let pending_id = req_pending
            .id
            .clone()
            .or_else(|| {
                req_pending
                    .pending
                    .as_ref()
                    .map(|p| p.effective_id().to_string())
            })
            .expect("pending pairing id");

        let created_ticket = client
            .create_channel_ticket(&desk_protocol::CreateChannelTicketRequest {
                record_id: confirmed_id.clone(),
                provider: "slack".to_string(),
                channel_id: "C_JOURNEY".to_string(),
                project: "proj-journey".to_string(),
                run: "run-journey".to_string(),
                action_key: "approve-deploy".to_string(),
                op: "approve".to_string(),
                choice_index: None,
            })
            .await
            .expect("real server should create channel action ticket");
        assert!(created_ticket.ok);
        let tickets_list = client
            .list_channel_tickets()
            .await
            .expect("real server should list channel action tickets");
        assert_eq!(tickets_list.tickets.len(), 1);
        check_wizard_signing_secret(&client, base_url, token).await;
        client
            .upsert_unified_connector(&UpsertConnectorRequest {
                id: "slack-primary".to_string(),
                kind: ExternalConnectorKind::Slack,
                label: "Journey Slack".to_string(),
                transport_mode: ConnectorTransportMode::Webhook,
                account_label: None,
                allowlist: None,
                secrets: Some(serde_json::json!({
                    "botToken": "synthetic-bot-value",
                    "signingSecret": WEBHOOK_SECRET,
                })),
            })
            .await
            .expect("register the webhook connector");
        client
            .upsert_unified_connector(&UpsertConnectorRequest {
                id: "telegram-primary".to_string(),
                kind: ExternalConnectorKind::Telegram,
                label: "Journey Telegram".to_string(),
                transport_mode: ConnectorTransportMode::Polling,
                account_label: None,
                allowlist: None,
                secrets: Some(serde_json::json!({ "botToken": "synthetic-bot-value" })),
            })
            .await
            .expect("register a connector the way the Mac wizard does");
        let ingress = client
            .get_channel_ingress()
            .await
            .expect("real server should return channel ingress");
        assert!(ingress.ok);
        let webhook = ingress.webhook_ingress.as_ref().expect("webhook ingress");
        assert_eq!(webhook["configured"], true);
        assert!(!webhook.to_string().contains(WEBHOOK_SECRET));
        assert!(!ingress.email_approval_enabled);
        let status = client
            .get_channel_status()
            .await
            .expect("real server should return channel status");
        assert!(status.ok);
        assert!(status.webhook_ingress.is_some());

        let capabilities = client.get_snapshot().await.expect("snapshot").capabilities;

        SeededServerState {
            client,
            capabilities,
            confirmed_id,
            pending_id,
        }
    })
}

fn measure_rendered_view(
    view: &Entity<ChannelsOpsView>,
    tab: ChannelsOpsTab,
    mode: ThemeMode,
    pane_w: f32,
    pane_h: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let palette = ThemePalette::for_mode(mode);
    let body = view.update(cx, |v, cx| {
        v.theme_mode = mode;
        v.set_active_tab(tab, cx);
        div()
            .w_full()
            .px(px(space::S6U))
            .py(px(space::legacy::PX22))
            .flex()
            .flex_col()
            .items_center()
            .child(v.render_tab_contents(palette, window, cx))
    });

    let outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let children_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
    let outer_cap = Rc::clone(&outer_slot);
    let children_cap = Rc::clone(&children_slot);

    let measured = div()
        .w(px(pane_w))
        .on_children_prepainted(move |children, _, _| {
            *children_cap.borrow_mut() = children.to_vec();
        })
        .child(body);
    let mut root = div()
        .w(px(pane_w))
        .h(px(pane_h))
        .overflow_hidden()
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *outer_cap.borrow_mut() = Some(first);
            }
        })
        .child(measured)
        .into_any_element();

    let available = size(
        AvailableSpace::Definite(px(pane_w)),
        AvailableSpace::Definite(px(pane_h)),
    );
    root.prepaint_as_root(point(px(0.0), px(0.0)), available, window, cx);

    let outer = outer_slot
        .borrow()
        .expect("expected outer bounds for prepainted ChannelsOpsView");
    let children = children_slot.borrow();
    assert!(
        f32::from(outer.size.width) > 0.0 && f32::from(outer.size.height) > 0.0,
        "collapsed bounds for {tab:?}/{mode:?}: {outer:?}"
    );
    assert!(
        !children.is_empty(),
        "expected rendered children for {tab:?}/{mode:?}"
    );
    assert!(
        f32::from(outer.right()) <= pane_w + 1.5,
        "horizontal overflow for {tab:?}/{mode:?}: right={} > {pane_w}",
        f32::from(outer.right())
    );
}

struct JourneyRoot {
    ops_view: Entity<ChannelsOpsView>,
    measure_requested: Arc<AtomicBool>,
    measure_done: Arc<AtomicBool>,
}

impl Render for JourneyRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let ops_view = self.ops_view.clone();
        let req = Arc::clone(&self.measure_requested);
        let done = Arc::clone(&self.measure_done);
        canvas(
            move |_bounds, window, cx| {
                if req.load(Ordering::Acquire) && !done.load(Ordering::Acquire) {
                    for (w, h) in [(900.0_f32, 640.0_f32), (1280.0_f32, 800.0_f32)] {
                        for mode in [ThemeMode::Dark, ThemeMode::Light] {
                            measure_rendered_view(
                                &ops_view,
                                ChannelsOpsTab::Pairings,
                                mode,
                                w,
                                h,
                                window,
                                cx,
                            );
                            measure_rendered_view(
                                &ops_view,
                                ChannelsOpsTab::Tickets,
                                mode,
                                w,
                                h,
                                window,
                                cx,
                            );
                            measure_rendered_view(
                                &ops_view,
                                ChannelsOpsTab::Inbound,
                                mode,
                                w,
                                h,
                                window,
                                cx,
                            );
                        }
                    }
                    done.store(true, Ordering::Release);
                }
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

async fn check_automation_export(
    cx: &mut AsyncApp,
    runtime: Arc<tokio::runtime::Runtime>,
    client: DeskClient,
    export_root: &Path,
) {
    let names = ["아침 요약", "주간 정리"];
    let too_big = "너무 큰 자동화";
    for (name, provider, prompt) in [
        (names[0], "provider-alpha", "아침 요약을 써 줘".to_string()),
        (names[1], "a-new-provider", "주간 정리를 써 줘".to_string()),
        (too_big, "provider-alpha", "가".repeat(50_000)),
    ] {
        let request = serde_json::from_value(json!({
            "name": name, "enabled": true, "trigger": {"type": "manual"},
            "action": {"type": "session", "provider": provider, "prompt": prompt},
            "target": {"type": "all_projects"}, "guards": {}
        }))
        .expect("automation request");
        runtime
            .block_on(client.create_automation(&request))
            .expect("create an automation on the real server");
    }
    let pane = cx
        .new(|cx| {
            let callbacks = AutomationsPaneCallbacks {
                on_open_schedule: Arc::new(|| {}),
                on_open_session: Arc::new(|_| {}),
            };
            let mut pane = AutomationsPane::new(cx, Arc::clone(&runtime), callbacks);
            pane.set_context(Some(client.clone()), None, None, cx);
            pane
        })
        .expect("automations pane");
    let folder = export_root.join("automation-export");
    let _folder_guard = TempDirGuard(folder.clone());
    std::fs::create_dir_all(&folder).expect("export folder");
    let target = folder.clone();
    pane.update(cx, |pane, cx| {
        pane.set_export_folder(target);
        pane.save_export(cx);
        pane.save_export(cx);
    })
    .expect("press export");
    wait_for_pane(cx, &pane).await;
    let path = pane
        .read_with(cx, |pane, _| {
            assert_eq!(
                pane.notices(),
                (Some("자동화 2개를 저장했고 1개는 빠졌어요."), None)
            );
            let saved = pane.exported()?;
            assert_eq!(
                saved
                    .lines(crate::ui_components::nara::NaraDisplayLang::Ko)
                    .last()
                    .map(String::as_str),
                Some("빠진 자동화: 너무 큰 자동화 · 내용이 올바르지 않거나 128KB보다 커요")
            );
            saved.path.clone()
        })
        .expect("read the export")
        .expect("a saved file");
    assert_eq!(
        std::fs::read_dir(&folder)
            .expect("read export folder")
            .count(),
        1,
        "double-triggering save_export must only save one file"
    );
    let sent = runtime
        .block_on(client.export_automations())
        .expect("export again");
    assert_eq!(
        std::fs::read(&path).expect("saved file"),
        decode_base64(&sent.zip_base64).expect("server file"),
        "the saved file must be the server's file"
    );

    let saved = path.display().to_string();
    pane.update(cx, |pane, cx| {
        pane.set_import_text(&saved);
        pane.execute_import_json(cx);
    })
    .expect("import the saved file");
    wait_for_pane(cx, &pane).await;
    let listed = runtime
        .block_on(client.list_all_automations(None))
        .expect("list automations");
    for name in names {
        let same: Vec<_> = listed.iter().filter(|item| item.name == name).collect();
        assert_eq!(same.len(), 2, "{name} must come back from the file");
        assert_eq!(same[0].trigger, same[1].trigger, "{name}");
        for part in ["prompt", "provider"] {
            assert_eq!(same[0].action[part], same[1].action[part], "{name} {part}");
        }
    }

    pane.update(cx, |pane, cx| {
        pane.set_export_folder(folder.join("missing"));
        pane.save_export(cx);
    })
    .expect("export into a missing folder");
    wait_for_pane(cx, &pane).await;
    pane.read_with(cx, |pane, _| {
        assert!(
            matches!(pane.notices(), (None, Some(_))),
            "{:?}",
            pane.notices()
        );
        assert!(pane.exported().is_none());
    })
    .expect("read the refusal");

    let done_rx = pane
        .update(cx, |pane, cx| {
            pane.set_export_folder(folder.clone());
            let done_rx = pane.save_export_observed(cx);
            pane.set_context(None, None, None, cx);
            assert!(!pane.is_busy(), "disconnect must clear busy");
            assert!(pane.exported().is_none(), "disconnect must clear exported");
            assert!(
                pane.notices().0.is_none(),
                "disconnect must clear status_message"
            );
            done_rx
        })
        .expect("disconnect during export");
    let _ = done_rx.recv().await;
    pane.read_with(cx, |pane, _| {
        assert!(
            pane.exported().is_none(),
            "stale export response after disconnect must be dropped"
        );
        assert!(!pane.is_busy(), "busy must remain cleared after disconnect");
    })
    .expect("verify stale export dropped");
    assert_eq!(
        std::fs::read_dir(&folder)
            .expect("read export folder")
            .count(),
        1,
        "stale export response after disconnect must not write a new file"
    );

    pane.update(cx, |pane, cx| {
        pane.set_context(Some(client.clone()), None, None, cx);
    })
    .expect("reconnect before server switch check");
    let switched_client = DeskClient::new(
        DeskConfig::new(
            client.config().base_url(),
            "switched-export-token-0123456789abcdef".to_string(),
        )
        .expect("switched DeskConfig"),
    )
    .expect("switched DeskClient");
    let switch_done_rx = pane
        .update(cx, |pane, cx| {
            let done_rx = pane.save_export_observed(cx);
            pane.set_context(Some(switched_client), None, None, cx);
            assert!(!pane.is_busy(), "server switch must clear busy");
            assert!(
                pane.exported().is_none(),
                "server switch must clear exported"
            );
            done_rx
        })
        .expect("switch server during export");
    let _ = switch_done_rx.recv().await;
    pane.read_with(cx, |pane, _| {
        assert!(
            pane.exported().is_none(),
            "stale export response after server switch must be dropped"
        );
        assert!(
            !pane.is_busy(),
            "busy must remain cleared after server switch"
        );
    })
    .expect("verify stale export after server switch dropped");
    assert_eq!(
        std::fs::read_dir(&folder)
            .expect("read export folder")
            .count(),
        1,
        "stale export response after server switch must not write a new file"
    );

    pane.update(cx, |pane, cx| {
        pane.set_context(None, None, None, cx);
        pane.save_export(cx);
    })
    .expect("export while disconnected");
    pane.read_with(cx, |pane, _| {
        assert_eq!(
            pane.notices(),
            (None, Some("Nara 서버에 연결되지 않았습니다."))
        );
        assert!(!pane.is_busy());
    })
    .expect("verify disconnected notice");

    drop(_folder_guard);
    println!("channels_ops_real_server_journey: automation export PASSED");
}

async fn wait_for_pane(cx: &mut AsyncApp, pane: &Entity<AutomationsPane>) {
    let started = Instant::now();
    while pane
        .read_with(cx, |pane, _| pane.is_busy())
        .expect("read the automations pane")
    {
        assert!(started.elapsed() < Duration::from_secs(10), "never settled");
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
}

pub fn run() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "af-channels-ops-journey-{}-{nanos}",
        std::process::id()
    ));
    let data_dir = root.join("data");
    let fake_host_home = root.join("fake-host-home");
    let repo_dir = root.join("delegate-af-repo");
    let bin_dir = root.join("bin");
    std::fs::create_dir_all(&data_dir).expect("create data_dir");
    std::fs::create_dir_all(&fake_host_home).expect("create fake_host_home");
    std::fs::create_dir_all(&repo_dir).expect("create delegate repo dir");
    let git_init = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo_dir)
        .status()
        .expect("git init");
    assert!(git_init.success(), "git init failed");
    let af_bin = write_delegate_fake_af(&bin_dir, &data_dir, &repo_dir);

    let tmp_guard = Arc::new(Mutex::new(Some(TempDirGuard(root.clone()))));
    let token = "channels-ops-real-server-token-0123456789abcdef";
    let (base_url, server_guard) =
        start_isolated_desk_server(&root, &data_dir, &fake_host_home, &af_bin, token);
    let server_guard = Arc::new(Mutex::new(Some(server_guard)));
    let panic_server_guard = Arc::clone(&server_guard);
    let panic_tmp_guard = Arc::clone(&tmp_guard);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Ok(mut guard) = panic_server_guard.lock() {
            drop(guard.take());
        }
        if let Ok(mut guard) = panic_tmp_guard.lock() {
            drop(guard.take());
        }
        default_hook(info);
        std::process::exit(1);
    }));

    let runtime = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));
    let seeded = seed_real_pairings_and_verify_501(&runtime, &base_url, token);
    let client_for_revoke = seeded.client.clone();
    let client_for_export = seeded.client.clone();
    let client_for_perf = seeded.client.clone();
    let client_slot = Arc::new(Mutex::new(Some(seeded.client)));
    let slot_for_switch = Arc::clone(&client_slot);
    let export_root = root.clone();
    let delegate_repo_dir = repo_dir.clone();
    let base_url_for_switch = base_url.clone();
    let confirmed_id = seeded.confirmed_id;
    let pending_id = seeded.pending_id;
    let capabilities = seeded.capabilities;
    let webhook_url = format!("{}/api/webhooks/slack", base_url.trim_end_matches('/'));

    Application::new().run(move |cx: &mut App| {
        let ops_view = cx.new(ChannelsOpsView::new);
        let measure_requested = Arc::new(AtomicBool::new(false));
        let measure_done = Arc::new(AtomicBool::new(false));
        let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
        let win_ops_view = ops_view.clone();
        let win_req = Arc::clone(&measure_requested);
        let win_done = Arc::clone(&measure_done);
        let win = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                |_, cx| {
                    cx.new(|_| JourneyRoot {
                        ops_view: win_ops_view,
                        measure_requested: win_req,
                        measure_done: win_done,
                    })
                },
            )
            .expect("open hidden window");

        let rt_for_view = Arc::clone(&runtime);
        let slot_for_view = Arc::clone(&client_slot);
        ops_view.update(cx, |view, cx| {
            view.set_capabilities(capabilities, cx);
            view.set_backend_context(slot_for_view, rt_for_view, cx);
        });

        let server_guard_exit = Arc::clone(&server_guard);
        let tmp_guard_exit = Arc::clone(&tmp_guard);
        let runtime_revoke = Arc::clone(&runtime);

        cx.spawn(async move |cx| {
            let started = Instant::now();
            loop {
                let done = ops_view
                    .read_with(cx, |view, _| !view.loading)
                    .expect("read ops_view loading");
                if done {
                    break;
                }
                assert!(
                    started.elapsed() < Duration::from_secs(10),
                    "ChannelsOpsView::reload_all did not settle within 10s"
                );
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }

            ops_view
                .read_with(cx, |view, _| {
                    assert!(
                        view.error_message().is_none(),
                        "unexpected error_message on 501 tickets reload: {:?}",
                        view.error_message()
                    );
                    assert_eq!(view.pairings().len(), 1, "expected 1 confirmed pairing");
                    assert_eq!(view.pairings()[0].effective_id(), confirmed_id);
                    assert_eq!(view.pending_pairings().len(), 1, "expected 1 pending pairing");
                    assert_eq!(view.pending_pairings()[0].effective_id(), pending_id);
                    assert_eq!(view.ticket_record_id_text(), confirmed_id);
                    let addresses = view.webhook_addresses();
                    let shown = |provider: &str| {
                        addresses
                            .iter()
                            .find(|address| address.provider == provider)
                            .map(|address| address.url.as_deref())
                    };
                    assert_eq!(addresses.len(), 2, "{addresses:?}");
                    assert_eq!(shown("slack"), Some(Some(webhook_url.as_str())));
                    assert_eq!(shown("telegram"), Some(None));
                    assert_eq!(view.tickets().len(), 1, "expected 1 created ticket");
                    assert!(
                        matches!(view.tickets_load_state(), TicketsLoadState::Loaded),
                        "expected TicketsLoadState::Loaded, got {:?}",
                        view.tickets_load_state()
                    );
                })
                .expect("assert initial reload_all state");

            let any_win: AnyWindowHandle = win.into();
            measure_requested.store(true, Ordering::Release);
            any_win
                .update(cx, |_, window, cx| {
                    window.draw(cx).clear();
                })
                .expect("trigger draw pass for Pairings + Tickets + Inbound tabs");

            assert!(
                measure_done.load(Ordering::Acquire),
                "JourneyRoot prepaint measurement did not run during window.draw"
            );

            runtime_revoke.block_on(async {
                let revoked = client_for_revoke
                    .delete_channel_pairing(&confirmed_id)
                    .await
                    .expect("revoke confirmed pairing");
                assert!(revoked.ok, "delete_channel_pairing not ok: {revoked:?}");
            });

            ops_view
                .update(cx, |view, cx| {
                    view.reload_all(cx);
                })
                .expect("trigger second reload_all");

            let started_second = Instant::now();
            loop {
                let done = ops_view
                    .read_with(cx, |view, _| !view.loading)
                    .expect("read ops_view loading");
                if done {
                    break;
                }
                assert!(
                    started_second.elapsed() < Duration::from_secs(10),
                    "second ChannelsOpsView::reload_all did not settle within 10s"
                );
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }

            ops_view
                .read_with(cx, |view, _| {
                    assert!(
                        view.error_message().is_none(),
                        "unexpected error_message after second reload: {:?}",
                        view.error_message()
                    );
                    assert_eq!(view.pairings().len(), 1, "revoked pairing remains listed as revoked");
                    assert!(view.pairings()[0].is_revoked(), "expected pairing to be marked revoked");
                    assert_eq!(view.pending_pairings().len(), 1);
                    assert!(matches!(
                        view.tickets_load_state(),
                        TicketsLoadState::Loaded
                    ));
                })
                .expect("assert second reload_all state");

            ops_view
                .update(cx, |view, cx| {
                    view.reload_if_stale(cx);
                    assert!(
                        !view.loading,
                        "fresh ChannelsOpsView cache should skip duplicate reload on tab switch"
                    );
                    assert_eq!(view.pairings().len(), 1);
                })
                .expect("assert reload_if_stale skips fresh cache");

            check_automation_export(
                cx,
                Arc::clone(&runtime_revoke),
                client_for_export,
                &export_root,
            )
            .await;

            runtime_revoke.block_on(async {
                let doc = client_for_perf
                    .get_settings_document()
                    .await
                    .expect("GET /api/settings document round-trip");
                assert!(!doc.self_improvement.proposal_mode.is_empty() || !doc.self_improvement.enabled);

                let (network_res, _tailscale_res, _probe_res) = tokio::join!(
                    client_for_perf.get_network_status(),
                    client_for_perf.get_tailscale_status(),
                    client_for_perf.probe_tailscale_vpn(),
                );
                assert!(
                    network_res.is_ok(),
                    "network status must succeed independently of tailscale/probe: {network_res:?}"
                );
                check_delegate_af_real_server(&client_for_perf, &delegate_repo_dir).await;
            });

            let replacement_client = DeskClient::new(
                DeskConfig::new(
                    base_url_for_switch,
                    "replaced-connection-token-0123456789abcdef".to_string(),
                )
                .expect("replacement DeskConfig"),
            )
            .expect("replacement DeskClient");
            *slot_for_switch.lock().expect("lock client slot") = Some(replacement_client);
            ops_view
                .update(cx, |view, cx| {
                    view.reload_if_stale(cx);
                    assert!(
                        view.pairings().is_empty(),
                        "switching DeskConfig must immediately clear prior pairings"
                    );
                    assert!(
                        view.pending_pairings().is_empty(),
                        "switching DeskConfig must immediately clear prior pending pairings"
                    );
                })
                .expect("assert config switch clears stale cache");

            if let Ok(mut guard) = server_guard_exit.lock() {
                drop(guard.take());
            }
            if let Ok(mut guard) = tmp_guard_exit.lock() {
                drop(guard.take());
            }
            println!(
                "channels_ops_real_server_journey: PASSED confirmed={confirmed_id} pending={pending_id}"
            );
            std::process::exit(0);
        })
        .detach();
    });
}
