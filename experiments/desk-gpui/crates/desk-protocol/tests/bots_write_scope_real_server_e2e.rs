#![forbid(unsafe_code)]
#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_protocol::bots::{BotDirectWriteScope, BotEffectiveWriteScope, BotWriteScopeReason};
use desk_protocol::{
    BotPatchRequest, CreateBotRequest, DeskClient, DeskConfig, EffectiveWriteScopeView,
    RealtimeClient, RealtimeNotice,
};
use serde_json::Value;
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "bot-scope-real-server-token-0123456789abcdef0123456789abcdef0123";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct ChildServer {
    child: Child,
    port: u16,
    base_url: String,
}

impl Drop for ChildServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn temp_dir(label: &str) -> TempDirGuard {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-proto-bot-scope-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    TempDirGuard(dir)
}

fn find_repo_root() -> PathBuf {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    for ancestor in manifest_dir.ancestors() {
        if ancestor.join("server-rs/Cargo.toml").is_file()
            && ancestor
                .join("server-rs/crates/af-desk-db/migrations")
                .is_dir()
        {
            return ancestor.to_path_buf();
        }
    }
    panic!(
        "failed to locate repository root from {}",
        manifest_dir.display()
    );
}

fn resolve_server_and_migrations() -> (PathBuf, PathBuf) {
    static SERVER_BIN: OnceLock<PathBuf> = OnceLock::new();
    let repo_root = find_repo_root();
    let migrations_dir = repo_root.join("server-rs/crates/af-desk-db/migrations");
    assert!(migrations_dir.is_dir(), "missing migrations dir");

    let server_bin = SERVER_BIN
        .get_or_init(|| {
            for key in ["AF_DESK_SERVER_BIN", "AFDESK_SERVER_BIN"] {
                if let Ok(raw) = std::env::var(key) {
                    let trimmed = raw.trim();
                    if !trimmed.is_empty() {
                        let p = PathBuf::from(trimmed);
                        let abs = if p.is_absolute() {
                            p
                        } else {
                            repo_root.join(p)
                        };
                        assert!(abs.is_file(), "{key} does not exist: {}", abs.display());
                        return abs;
                    }
                }
            }

            let target_dir = std::env::var("CARGO_TARGET_DIR")
                .ok()
                .map(|v| v.trim().to_string())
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
                .expect("build af-desk-server binary");
            assert!(status.success(), "cargo build af-desk-server failed");

            let exe = format!("af-desk-server{}", std::env::consts::EXE_SUFFIX);
            let built = target_dir.join("debug").join(exe);
            assert!(
                built.is_file(),
                "built server binary missing at {}",
                built.display()
            );
            built
        })
        .clone();

    (server_bin, migrations_dir)
}

async fn spawn_isolated_server(
    root: &Path,
    data_dir: &Path,
    lock_dir: &Path,
    home_dir: &Path,
    state_root_env: Option<&str>,
) -> ChildServer {
    let (server_bin, migrations_dir) = resolve_server_and_migrations();
    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod token");

    let xdg_state = root.join("xdg-state");
    fs::create_dir_all(&xdg_state).expect("xdg state dir");

    let trap_bin = root.join("trap-bin");
    fs::create_dir_all(&trap_bin).expect("trap bin dir");
    for name in ["claude", "codex", "agy"] {
        let trap = trap_bin.join(name);
        fs::write(
            &trap,
            format!(
                "#!/bin/sh\n: > '{}'\nexit 1\n",
                root.join(format!("escape-{name}")).display()
            ),
        )
        .expect("write escape trap");
        fs::set_permissions(&trap, fs::Permissions::from_mode(0o755)).expect("chmod trap");
    }

    let mut cmd = Command::new(&server_bin);
    cmd.env("HOME", home_dir)
        .env("PATH", &trap_bin)
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("XDG_STATE_HOME", &xdg_state)
        .env_remove("AF_BIN")
        .env_remove("AFDESK_B_OFF")
        .env("AFDESK_MIGRATIONS_DIR", migrations_dir)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--token-file",
            token_path.to_str().expect("utf8 token"),
            "--lock-home",
            lock_dir.to_str().expect("utf8 lock"),
            "--data-dir",
            data_dir.to_str().expect("utf8 data"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    if let Some(state_root) = state_root_env {
        cmd.env("AGENT_FLOW_STATE_ROOT", state_root);
    } else {
        cmd.env_remove("AGENT_FLOW_STATE_ROOT");
    }

    let child = cmd.spawn().expect("spawn af-desk-server");
    let mut srv = ChildServer {
        child,
        port: 0,
        base_url: String::new(),
    };
    let stdout = srv.child.stdout.take().expect("stdout pipe");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "af-desk-server exited before ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready line");
    srv.port = ready["port"].as_u64().expect("ready port") as u16;
    srv.base_url = format!("http://127.0.0.1:{}", srv.port);

    let client = DeskClient::new(DeskConfig::new(&srv.base_url, TEST_TOKEN).unwrap()).unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if TcpStream::connect(("127.0.0.1", srv.port)).await.is_ok()
            && client.get_snapshot().await.is_ok()
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "server did not become healthy"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    srv
}

fn known(direct: BotDirectWriteScope) -> Option<EffectiveWriteScopeView> {
    Some(EffectiveWriteScopeView::Known(BotEffectiveWriteScope {
        direct,
    }))
}

fn create_request(slug: &str, harness: &str, write_mode: &str) -> CreateBotRequest {
    CreateBotRequest {
        slug: slug.to_string(),
        display_name: slug.to_string(),
        kind: "worker".to_string(),
        role: "engineer".to_string(),
        autonomy_level: 1,
        write_mode: Some(write_mode.to_string()),
        agent_harness: Some(harness.to_string()),
        ..Default::default()
    }
}

#[tokio::test]
async fn real_server_desk_client_reads_effective_write_scope() {
    let root_guard = temp_dir("scope");
    let root = &root_guard.0;
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("user-home");
    for dir in [&data_dir, &lock_dir, &home_dir] {
        fs::create_dir_all(dir).expect("mkdir");
    }

    let srv = spawn_isolated_server(root, &data_dir, &lock_dir, &home_dir, None).await;
    let client = DeskClient::new(DeskConfig::new(&srv.base_url, TEST_TOKEN).unwrap()).unwrap();

    let claude_ww = client
        .create_bot(&create_request(
            "scope-claude-ww",
            "claude",
            "workspace_write",
        ))
        .await
        .expect("create claude ww");
    assert_eq!(
        claude_ww.effective_write_scope,
        known(BotDirectWriteScope::WorkspaceWrite)
    );
    let agy_ro = client
        .create_bot(&create_request("scope-agy-ro", "agy", "read_only"))
        .await
        .expect("create agy ro");
    let agy_unavailable = known(BotDirectWriteScope::unavailable(
        BotWriteScopeReason::AsConfigured,
        af_protocol::capabilities::CapabilityId::ProvidersAgyReadOnly,
    ));
    assert_eq!(agy_ro.effective_write_scope, agy_unavailable);
    let claude_ro = client
        .create_bot(&create_request("scope-claude-ro", "claude", "read_only"))
        .await
        .expect("create claude ro");
    assert_eq!(
        claude_ro.effective_write_scope,
        known(BotDirectWriteScope::ReadOnly {
            reason: BotWriteScopeReason::AsConfigured
        })
    );

    let listed = client.list_bots().await.expect("list bots");
    let scope_of = |bot_id: &str| {
        listed
            .iter()
            .find(|b| b.bot_id == bot_id)
            .unwrap_or_else(|| panic!("{bot_id} missing"))
            .effective_write_scope
            .clone()
    };
    assert_eq!(
        scope_of(&claude_ww.bot_id),
        known(BotDirectWriteScope::WorkspaceWrite)
    );
    assert_eq!(scope_of(&agy_ro.bot_id), agy_unavailable);

    let detail = client
        .get_bot_detail(&agy_ro.bot_id)
        .await
        .expect("agy ro detail");
    assert_eq!(detail.bot.effective_write_scope, agy_unavailable);
    assert_eq!(detail.effective_write_scope, agy_unavailable);

    let patched = client
        .patch_bot(
            &agy_ro.bot_id,
            &BotPatchRequest {
                write_mode: Some("workspace_write".to_string()),
                ..Default::default()
            },
        )
        .await
        .expect("patch agy to workspace_write");
    assert_eq!(
        patched.effective_write_scope,
        known(BotDirectWriteScope::WorkspaceWrite)
    );

    for name in ["claude", "codex", "agy"] {
        assert!(
            !root.join(format!("escape-{name}")).exists(),
            "{name} was executed from the isolated PATH"
        );
    }
}

#[tokio::test]
async fn stored_slides_round_trip_in_order_only_for_the_selected_bot() {
    use desk_protocol::bot_pages::PageView;
    let root_guard = temp_dir("stored-slides");
    let root = &root_guard.0;
    let dirs = [root.join("data"), root.join("lock"), root.join("user-home")];
    for dir in &dirs {
        fs::create_dir_all(dir).expect("mkdir");
    }
    let srv = spawn_isolated_server(root, &dirs[0], &dirs[1], &dirs[2], None).await;
    let client = DeskClient::new(DeskConfig::new(&srv.base_url, TEST_TOKEN).unwrap()).unwrap();
    let bot = client
        .create_bot(&create_request("slides-view", "claude", "read_only"))
        .await
        .unwrap();
    let other = client
        .create_bot(&create_request("other-view", "claude", "read_only"))
        .await
        .unwrap();
    let page = "release-deck";
    let body = serde_json::json!({"pageId":page,"title":"배포","sourceKind":"page_blocks_v1","blocks":[{"kind":"SlideDeck","title":"변경","slides":[{"id":"first","heading":"검토","body":"첫 번째"},{"id":"second","heading":"승인","body":"두 번째"}]}]});
    reqwest::Client::builder()
        .gzip(false)
        .build()
        .unwrap()
        .post(format!("{}/api/bots/{}/pages", srv.base_url, bot.bot_id))
        .bearer_auth(TEST_TOKEN)
        .json(&body)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let PageView::Library(items) = client.read_bot_pages(&bot.bot_id, None).await else {
        panic!("missing library")
    };
    assert_eq!(items, [(page.to_owned(), "배포".to_owned())]);
    let PageView::Preview(preview) = client.read_bot_pages(&bot.bot_id, Some(page)).await else {
        panic!("missing page")
    };
    assert_eq!(preview.cards.len(), 1);
    assert_eq!(preview.cards[0].kind, "SlideDeck");
    assert_eq!(
        preview.cards[0]
            .rows
            .iter()
            .map(|row| row[0].as_str())
            .collect::<Vec<_>>(),
        ["검토", "승인"]
    );
    assert!(matches!(
        client.read_bot_pages(&other.bot_id, Some(page)).await,
        PageView::Failed(Some(404))
    ));
    let columns = serde_json::json!([{"key":"state","label":"상태","dataType":"string"}]);
    let mut dashboard = body;
    dashboard["title"] = serde_json::json!("배포 대시보드");
    dashboard["blocks"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "kind":"DataTable","title":"변경 결과","columns":columns
        }));
    dashboard["dataSnapshot"] = serde_json::json!({"columns":columns,"rows":[{"state":"통과"}]});
    reqwest::Client::builder()
        .gzip(false)
        .build()
        .unwrap()
        .post(format!("{}/api/bots/{}/pages", srv.base_url, bot.bot_id))
        .bearer_auth(TEST_TOKEN)
        .json(&dashboard)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let PageView::Preview(updated) = client.read_bot_pages(&bot.bot_id, Some(page)).await else {
        panic!("missing updated dashboard")
    };
    assert!(updated.version > preview.version);
    assert_eq!(updated.title, "배포 대시보드");
    assert_eq!(updated.cards[1].title, "변경 결과");
    assert_eq!(updated.cards.len(), 2);
    assert_eq!(updated.cards[0].rows, preview.cards[0].rows);
    assert_eq!(updated.cards[1].kind, "DataTable");
    assert_eq!(updated.cards[1].rows, [["상태"], ["통과"]]);

    for name in ["claude", "agy", "codex"] {
        assert!(!root.join(format!("escape-{name}")).exists());
    }
}

#[tokio::test]
async fn real_server_mac_approval_lets_the_bot_tool_run_once() {
    const UDID: &str = "8010C576-41B5-4C64-BA6C-8D3CE304109B";
    let root_guard = temp_dir("tool-approval");
    let root = &root_guard.0;
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("user-home");
    for dir in [&data_dir, &lock_dir, &home_dir] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    let srv = spawn_isolated_server(root, &data_dir, &lock_dir, &home_dir, None).await;
    let boot_log = root.join("xcrun.log");
    let xcrun = root.join("trap-bin/xcrun");
    fs::write(
        &xcrun,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\n",
            boot_log.display()
        ),
    )
    .expect("write fake xcrun");
    fs::set_permissions(&xcrun, fs::Permissions::from_mode(0o755)).expect("chmod fake xcrun");

    let client = DeskClient::new(DeskConfig::new(&srv.base_url, TEST_TOKEN).unwrap()).unwrap();
    let bot = client
        .create_bot(&create_request("device-bot", "claude", "read_only"))
        .await
        .expect("create bot");
    let boot = async |approval_id: Option<&str>| -> Value {
        let mut arguments =
            serde_json::json!({ "platform": "ios", "id": UDID, "botId": bot.bot_id });
        if let Some(id) = approval_id {
            arguments["approvalId"] = Value::from(id);
        }
        let reply: Value = reqwest::Client::builder()
            .gzip(false)
            .build()
            .unwrap()
            .post(format!("{}/mcp", srv.base_url))
            .bearer_auth(TEST_TOKEN)
            .json(&serde_json::json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "qa_mobile_boot", "arguments": arguments }
            }))
            .send()
            .await
            .expect("send mcp call")
            .json()
            .await
            .expect("decode mcp reply");
        reply["result"]["structuredContent"].clone()
    };

    let asked = boot(None).await;
    assert_eq!(asked["status"], "approval_required", "{asked}");
    let approval_id = asked["approvalId"].as_str().expect("approvalId");
    let cards = client.list_bot_approvals().await.expect("list approvals");
    let card = cards
        .iter()
        .find(|card| card.approval_id == approval_id)
        .expect("approval card");
    client
        .execute_bot_approval(
            &card.bot_id,
            &card.approval_id,
            Some(&card.payload_sha256),
            Some(card.policy_epoch),
        )
        .await
        .expect("approve from mac client");
    let remaining = client.list_bot_approvals().await.expect("list approvals");
    assert!(remaining.iter().all(|c| c.approval_id != approval_id));

    let retry = boot(Some(approval_id)).await;
    assert_eq!(retry["status"], "executed", "{retry}");
    let second = boot(Some(approval_id)).await;
    assert_eq!(second["status"], "denied", "{second}");
    let boots = fs::read_to_string(&boot_log).expect("boot log");
    assert_eq!(
        boots
            .lines()
            .filter(|line| *line == format!("simctl boot {UDID}"))
            .count(),
        1,
        "{boots}"
    );
}

async fn recv_matching_notice<F>(
    notices: &mut tokio::sync::broadcast::Receiver<RealtimeNotice>,
    label: &str,
    mut predicate: F,
) -> RealtimeNotice
where
    F: FnMut(&RealtimeNotice) -> bool,
{
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match notices.recv().await {
                Ok(notice) if predicate(&notice) => return notice,
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    panic!("realtime notices channel closed while waiting for {label}");
                }
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for realtime notice: {label}"))
}

#[tokio::test]
async fn real_server_emits_bot_memory_realtime_notices() {
    let root_guard = temp_dir("realtime-memory-notices");
    let root = &root_guard.0;
    let dirs = [root.join("data"), root.join("lock"), root.join("user-home")];
    for dir in &dirs {
        fs::create_dir_all(dir).expect("mkdir");
    }
    let srv = spawn_isolated_server(root, &dirs[0], &dirs[1], &dirs[2], None).await;
    let client = DeskClient::new(DeskConfig::new(&srv.base_url, TEST_TOKEN).unwrap()).unwrap();
    let handle = RealtimeClient::new(client.clone()).start().await.unwrap();
    let mut notices = handle.subscribe_notices();

    let bot = client
        .create_bot(&create_request(
            "rt-mem-bot",
            "unknown-provider",
            "read_only",
        ))
        .await
        .unwrap();
    let created_note = client
        .create_bot_memory(
            &bot.bot_id,
            &serde_json::json!({
                "title": "기억 제목",
                "body": "기억 내용",
                "pinned": false,
                "priority": 0
            }),
        )
        .await
        .unwrap();
    recv_matching_notice(&mut notices, "bot.memory.changed", |notice| {
        matches!(
            notice,
            RealtimeNotice::BotMemoryUpdated { bot_id, event_type }
                if bot_id == &bot.bot_id && event_type == "bot.memory.changed"
        )
    })
    .await;

    client
        .forget_bot_memory(
            &bot.bot_id,
            &created_note.note.note_id,
            created_note.note.rev,
        )
        .await
        .unwrap();
    recv_matching_notice(&mut notices, "bot.memory.forgotten", |notice| {
        matches!(
            notice,
            RealtimeNotice::BotMemoryUpdated { bot_id, event_type }
                if bot_id == &bot.bot_id && event_type == "bot.memory.forgotten"
        )
    })
    .await;

    handle.shutdown().await;
}

#[tokio::test]
async fn real_server_create_options_hosts_and_lsp_status_round_trip() {
    let root_guard = temp_dir("create-options-lsp");
    let root = &root_guard.0;
    let dirs = [root.join("data"), root.join("lock"), root.join("user-home")];
    for dir in &dirs {
        fs::create_dir_all(dir).expect("mkdir");
    }
    fs::write(
        dirs[0].join("settings.json"),
        serde_json::json!({"lsp":{"enabled":true}}).to_string(),
    )
    .expect("write settings");
    let srv = spawn_isolated_server(root, &dirs[0], &dirs[1], &dirs[2], None).await;
    let client = DeskClient::new(DeskConfig::new(&srv.base_url, TEST_TOKEN).unwrap()).unwrap();

    let http = reqwest::Client::builder().gzip(false).build().unwrap();
    let add_host = http
        .post(format!("{}/api/bots/hosts", srv.base_url))
        .bearer_auth(TEST_TOKEN)
        .json(&serde_json::json!({
            "hostId": "mini-office",
            "kind": "ssh",
            "label": "사무실 Mac mini",
            "address": "100.64.0.9",
            "state": "ready"
        }))
        .send()
        .await
        .expect("register remote host");
    assert_eq!(add_host.status().as_u16(), 201);

    let options = client
        .get_bot_create_options()
        .await
        .expect("get create options");
    let local = options
        .hosts
        .iter()
        .find(|h| h.host_id == "local")
        .expect("local host present");
    assert!(local.selectable);
    let remote = options
        .hosts
        .iter()
        .find(|h| h.host_id == "mini-office")
        .expect("remote host present");
    assert_eq!(remote.state, "server_required");
    assert!(!remote.selectable);
    assert!(
        options
            .import_candidates
            .iter()
            .any(|c| c.source_id == "local_markdown")
    );

    let repo = root.join("repo");
    fs::create_dir_all(&repo).expect("mkdir repo");
    let repo_str = repo.to_string_lossy().to_string();
    let (enabled, status) = client
        .lsp_status_for_root(&repo_str, "src/lib.rs")
        .await
        .expect("lsp status");
    assert!(enabled);
    assert_eq!(status.language, "rust");
    assert!(status.manual_guide.is_some());
    assert!(status.availability().platform_supported);

    let (re_enabled, re_status) = client
        .rediscover_lsp(&repo_str, "src/lib.rs")
        .await
        .expect("lsp rediscover");
    assert!(re_enabled);
    assert_eq!(re_status.language, "rust");
    assert!(re_status.display_name().contains("rust-analyzer"));

    let preview_resp = http
        .post(format!("{}/api/lsp/install/preview", srv.base_url))
        .bearer_auth(TEST_TOKEN)
        .json(&desk_protocol::lsp::InstallPreviewInput {
            language: "rust".to_owned(),
            version: "2026-03-01".to_owned(),
            source: desk_protocol::lsp::InstallSourceSpec {
                official_provider: "rust-lang/rust-analyzer".to_owned(),
                https_url: "https://github.com/rust-lang/rust-analyzer/releases/download/2026-03-01/rust-analyzer".to_owned(),
                sha256: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned(),
                size_bytes: 40,
            },
        })
        .send()
        .await
        .expect("preview lsp install request");
    assert_eq!(preview_resp.status().as_u16(), 200);
    let preview: desk_protocol::lsp::InstallPreviewResponse = preview_resp
        .json()
        .await
        .expect("preview lsp install response");
    let (_, with_pending) = client
        .lsp_status_for_root(&repo_str, "src/lib.rs")
        .await
        .expect("lsp status with pending proposal");
    assert_eq!(
        with_pending
            .pending_proposal
            .as_ref()
            .map(|p| p.proposal.approval_id.as_str()),
        Some(preview.proposal.approval_id.as_str())
    );
    assert_eq!(
        with_pending
            .pending_proposal
            .as_ref()
            .map(|p| p.proposal_card.surface_id.as_str()),
        Some(preview.proposal_card.surface_id.as_str())
    );
    let cancelled = client
        .perform_lsp_install_action(&desk_protocol::lsp::InstallActionRequest {
            action: desk_protocol::lsp::LSP_ACTION_CANCEL.to_owned(),
            surface_id: preview.proposal_card.surface_id.clone(),
            approval_id: Some(preview.proposal.approval_id.clone()),
            intent_hash: None,
            language: Some("rust".to_owned()),
            origin: None,
        })
        .await
        .expect("cancel lsp install");
    assert_eq!(cancelled.cancelled, Some(true));
    let (_, after_cancel) = client
        .lsp_status_for_root(&repo_str, "src/lib.rs")
        .await
        .expect("lsp status after cancel");
    assert!(after_cancel.pending_proposal.is_none());
}
