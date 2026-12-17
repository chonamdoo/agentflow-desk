use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    DeskClient, DeskConfig, DeskError, ItemStatus, LiveStreamSupport, StartSessionOutcome,
    StartSessionRequest, SubagentAutonomyLevel, SubagentControlCoordinator, SubagentStopContext,
    SubagentStopDenial,
};
use serde_json::{Value, json};

struct TempDirGuard(PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Option<Child>);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn resolve_server_bin() -> PathBuf {
    for key in ["AF_DESK_SERVER_BIN", "AFDESK_SERVER_BIN"] {
        if let Some(explicit) = std::env::var_os(key)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            && explicit.is_file()
        {
            return explicit;
        }
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .ancestors()
        .find(|a| {
            a.join("server-rs/Cargo.toml").is_file()
                && a.join("server-rs/crates/af-desk-db/migrations").is_dir()
        })
        .expect("locate repo root")
        .to_path_buf();
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_root.join("server-rs/target"));
    let status = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string()))
        .current_dir(&repo_root)
        .args([
            "build",
            "--locked",
            "--quiet",
            "--manifest-path",
            &repo_root.join("server-rs/Cargo.toml").display().to_string(),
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
    target_dir.join(format!(
        "debug/af-desk-server{}",
        std::env::consts::EXE_SUFFIX
    ))
}

fn spawn_guarded_server(
    server_bin: &Path,
    root: &Path,
    token_file: &Path,
    migrations_dir: &Path,
    port: u16,
) -> (String, ChildGuard) {
    let port_str = port.to_string();
    let mut cmd = Command::new(server_bin);
    cmd.current_dir(root.join("project"))
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            &port_str,
            "--version",
            "0.1.0-c22-e2e",
        ])
        .arg("--token-file")
        .arg(token_file)
        .arg("--lock-home")
        .arg(root.join("lock"))
        .arg("--data-dir")
        .arg(root.join("data"))
        .arg("--migrations-dir")
        .arg(migrations_dir)
        .env("HOME", root.join("home"))
        .env("AFDESK_HOME", root.join("afdesk-home"))
        .env("AFDESK_DATA_DIR", root.join("data"))
        .env("AFDESK_LOCK_HOME", root.join("lock"))
        .env("AFDESK_TEST", "1")
        .env("AFDESK_ISOLATED_BIN_DIR", root.join("bin"))
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
        .env("AFDESK_DISABLE_STORAGE_MAINTENANCE", "1")
        .env_remove("AGY_HOME")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("server stdout");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => {
                    let _ = tx.send(Err("server exited before ready".to_string()));
                    break;
                }
                Ok(_) => {
                    if let Ok(v) = serde_json::from_str::<Value>(line.trim())
                        && v["ready"] == true
                        && let Some(u) = v["url"].as_str()
                    {
                        let _ = tx.send(Ok(u.to_string()));
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(format!("read ready line: {e}")));
                    break;
                }
            }
        }
    });
    match rx.recv_timeout(Duration::from_secs(15)) {
        Ok(Ok(url)) => (url, ChildGuard(Some(child))),
        other => {
            let _ = child.kill();
            let _ = child.wait();
            panic!("af-desk-server ready failed: {other:?}");
        }
    }
}

fn http_json(method: &str, base_url: &str, token: &str, path: &str, body: Option<&Value>) -> Value {
    let host_port = base_url
        .strip_prefix("http://")
        .unwrap_or(base_url)
        .trim_end_matches('/');
    let mut stream = TcpStream::connect(host_port).expect("connect server");
    let body_bytes = body
        .map(|b| serde_json::to_vec(b).expect("serialize body"))
        .unwrap_or_default();
    let auth_header = if token.is_empty() {
        String::new()
    } else {
        format!("Authorization: Bearer {token}\r\n")
    };
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host_port}\r\n{auth_header}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body_bytes.len()
    );
    stream
        .write_all(req.as_bytes())
        .and_then(|()| stream.write_all(&body_bytes))
        .expect("write request");
    let mut raw = String::new();
    stream.read_to_string(&mut raw).expect("read response");
    let (_, resp_body) = raw.split_once("\r\n\r\n").expect("split http response");
    if resp_body.trim().is_empty() {
        json!({ "ok": true })
    } else {
        serde_json::from_str(resp_body).expect("parse json response")
    }
}

#[tokio::test]
async fn real_server_c22_subagent_projection_separates_providers_enforces_observation_only_and_survives_restart()
 {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .ancestors()
        .find(|a| {
            a.join("server-rs/Cargo.toml").is_file()
                && a.join("server-rs/crates/af-desk-db/migrations").is_dir()
        })
        .expect("locate repo root")
        .to_path_buf();
    let migrations_dir = repo_root.join("server-rs/crates/af-desk-db/migrations");
    let server_bin = resolve_server_bin();

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-c22-e2e-{}-{nanos}", std::process::id()));
    for sub in ["home", "afdesk-home", "data", "lock", "bin", "project"] {
        std::fs::create_dir_all(root.join(sub)).expect("create temp sub");
    }
    let _dir_guard = TempDirGuard(root.clone());

    let fake_claude = root.join("bin/claude");
    let script = "#!/bin/sh\n\
case \"$1\" in\n\
  --version|-v) printf '2.1.100 (Claude Code)\\n'; exit 0 ;;\n\
esac\n\
printf '%s\\n' '{\"type\":\"system\",\"subtype\":\"task_started\",\"task_id\":\"bash-bg-99\",\"task_type\":\"local_bash\",\"description\":\"Background cargo check\"}'\n\
printf '%s\\n' '{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"claude-child-1\",\"name\":\"Agent\",\"input\":{\"description\":\"Duplicate title worker\",\"subagent_type\":\"research\"}}]}}'\n\
printf '%s\\n' '{\"type\":\"system\",\"subtype\":\"task_started\",\"task_id\":\"task-agent-1\",\"tool_use_id\":\"claude-child-1\",\"task_type\":\"local_agent\",\"description\":\"Duplicate title worker\"}'\n\
printf '%s\\n' '{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"claude-child-2\",\"name\":\"Agent\",\"input\":{\"description\":\"Duplicate title worker\",\"subagent_type\":\"research\"}}]}}'\n\
printf '%s\\n' '{\"type\":\"system\",\"subtype\":\"task_notification\",\"task_id\":\"task-agent-1\",\"tool_use_id\":\"claude-child-1\",\"status\":\"completed\",\"summary\":\"First child verified\",\"usage\":{\"total_tokens\":512,\"tool_uses\":3,\"duration_ms\":900}}'\n\
printf '%s\\n' '{\"type\":\"user\",\"message\":{\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"claude-child-2\",\"is_error\":false,\"content\":\"Second child verified\"}]},\"tool_use_result\":{\"agentId\":\"task-agent-2\",\"status\":\"completed\",\"totalTokens\":770,\"totalToolUseCount\":4,\"totalDurationMs\":1150}}'\n\
printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"Claude C22 finished\",\"session_id\":\"claude-c22-sess\"}'\n";
    std::fs::write(&fake_claude, script).expect("write fake claude");
    std::fs::set_permissions(&fake_claude, std::fs::Permissions::from_mode(0o755))
        .expect("chmod fake claude");

    let fake_codex = root.join("bin/codex");
    let codex_script = "#!/bin/sh\n\
case \"$1\" in\n\
  --version|-V) printf 'codex-cli 0.120.0\\n'; exit 0 ;;\n\
esac\n\
printf '%s\\n' '{\"type\":\"thread.started\",\"thread_id\":\"codex-c22-root\"}'\n\
printf '%s\\n' '{\"type\":\"item.completed\",\"item\":{\"id\":\"call-spawn-1\",\"type\":\"collab_agent_tool_call\",\"tool\":\"spawn_agent\",\"status\":\"completed\",\"receiver_thread_ids\":[\"codex-child-alpha\"],\"agent_type\":\"reviewer\",\"description\":\"Codex worker alpha\",\"agents_states\":{\"codex-child-alpha\":{\"status\":\"running\"}}}}'\n\
printf '%s\\n' '{\"type\":\"item.completed\",\"item\":{\"id\":\"call-wait-1\",\"type\":\"collab_agent_tool_call\",\"tool\":\"wait\",\"status\":\"completed\",\"receiver_thread_ids\":[\"codex-child-alpha\"],\"agents_states\":{\"codex-child-alpha\":{\"status\":\"completed\",\"message\":\"Codex alpha done\"}}}}'\n\
printf '%s\\n' '{\"type\":\"item.completed\",\"item\":{\"id\":\"msg-final\",\"type\":\"agent_message\",\"text\":\"Codex C22 finished\"}}'\n\
printf '%s\\n' '{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":80,\"output_tokens\":20}}'\n";
    std::fs::write(&fake_codex, codex_script).expect("write fake codex");
    std::fs::set_permissions(&fake_codex, std::fs::Permissions::from_mode(0o755))
        .expect("chmod fake codex");

    let fake_agy = root.join("bin/agy");
    std::fs::write(
        &fake_agy,
        "#!/bin/sh\ncase \"$1\" in\n  --version|-v) printf 'agy 1.0.0\\n'; exit 0 ;;\nesac\nexit 0\n",
    )
    .expect("write fake agy");
    std::fs::set_permissions(&fake_agy, std::fs::Permissions::from_mode(0o755))
        .expect("chmod fake agy");

    std::fs::write(
        root.join("data/tools.lock.json"),
        json!({
            "schema": 1,
            "providers": {
                "claude": { "path": fake_claude.display().to_string() },
                "codex": { "path": fake_codex.display().to_string() },
                "agy": { "path": fake_agy.display().to_string() }
            }
        })
        .to_string(),
    )
    .expect("write tools.lock.json");

    let token = "c22-e2e-token-0123456789abcdef0123456789abcdef";
    let token_file = root.join("install-token");
    std::fs::write(&token_file, format!("{token}\n")).expect("write token");
    std::fs::set_permissions(&token_file, std::fs::Permissions::from_mode(0o600))
        .expect("chmod token");

    let (base_url, child_guard) =
        spawn_guarded_server(&server_bin, &root, &token_file, &migrations_dir, 0);
    let bound_port: u16 = base_url
        .rsplit(':')
        .next()
        .and_then(|s| s.trim_end_matches('/').parse().ok())
        .expect("parse port");
    let client =
        DeskClient::new(DeskConfig::new(&base_url, token).expect("desk config")).expect("client");

    let snap = client.get_snapshot().await.expect("get snapshot");
    assert_eq!(
        snap.live_subagent_support_for_provider("claude"),
        LiveStreamSupport::Supported
    );
    assert_eq!(
        snap.live_subagent_support_for_provider("codex"),
        LiveStreamSupport::Supported
    );
    assert_eq!(
        snap.live_subagent_support_for_provider("agy"),
        LiveStreamSupport::Unsupported
    );

    let outcome = client
        .start_session_with_input(
            &StartSessionRequest {
                provider: Some("claude".to_string()),
                purpose: Some("C22 subagent real-server check".to_string()),
                title: Some("C22 부모 세션".to_string()),
                create_worktree: Some(false),
                ..Default::default()
            },
            Some("Run C22 subagent check"),
            &[],
        )
        .await
        .expect("start claude session");
    let session_id = match outcome {
        StartSessionOutcome::Started { session_id, .. }
        | StartSessionOutcome::Queued { session_id, .. }
        | StartSessionOutcome::Joined { session_id } => session_id,
        other => panic!("unexpected start outcome: {other:?}"),
    };

    let deadline = Instant::now() + Duration::from_secs(15);
    let final_snap = loop {
        let s = client
            .get_session_snapshot(&session_id, None)
            .await
            .expect("get session snapshot");
        let sub_count = s
            .items
            .iter()
            .filter(|rec| rec.item.as_subagent().is_some())
            .count();
        let all_done = sub_count == 2
            && s.items
                .iter()
                .filter_map(|rec| rec.item.as_subagent())
                .all(|sub| sub.status == ItemStatus::Completed);
        if all_done {
            break s;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for 2 completed subagents; got {sub_count}, status={:?}, items={:?}",
            s.session.status,
            s.items
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    };

    let mut coord = SubagentControlCoordinator::from_snapshot(
        &final_snap,
        snap.live_subagent_support_for_provider("claude"),
        SubagentAutonomyLevel::Supervised,
    );
    let proj = coord.projection();
    assert_eq!(proj.children.len(), 2);
    assert!(
        proj.children
            .iter()
            .all(|c| c.parent_thread_id == proj.root_thread_id)
    );
    assert!(
        proj.children
            .iter()
            .all(|c| c.control.is_observation_only())
    );
    assert!(
        proj.children
            .iter()
            .all(|c| c.child_thread_id != "bash-bg-99")
    );
    let stop_ctx = SubagentStopContext {
        session_id: session_id.clone(),
        parent_thread_id: proj.root_thread_id.clone(),
        parent_autonomy: SubagentAutonomyLevel::Supervised,
        is_read_only_client: false,
        auth_revoked: false,
        connected: true,
    };
    for child in &proj.children {
        assert!(!child.shows_stop_control(&stop_ctx));
    }
    let first_cid = proj.children[0].child_thread_id.clone();
    assert!(matches!(
        coord.request_stop_child(&first_cid, &stop_ctx),
        Err(SubagentStopDenial::ChildNotRunning(_) | SubagentStopDenial::ObservationOnly)
    ));
    assert_eq!(coord.side_effect_count(), 0);

    let pair_issued = http_json(
        "POST",
        &base_url,
        token,
        "/api/network/mobile-pair",
        Some(&json!({ "allowLoopback": true, "scope": "mobile:readonly" })),
    );
    let exchanged = http_json(
        "POST",
        &base_url,
        "",
        "/api/auth/pair/exchange",
        Some(&json!({
            "code": pair_issued["code"],
            "deviceName": "c22-readonly-gpui",
            "platform": "macos",
            "env": pair_issued["environmentId"],
            "host": pair_issued["host"],
        })),
    );
    let paired_device_id = exchanged["sessionId"].as_str().expect("paired sessionId");
    let paired_token = exchanged["sessionToken"]
        .as_str()
        .expect("paired sessionToken");
    let ro_client = DeskClient::new(DeskConfig::new(&base_url, paired_token).expect("ro config"))
        .expect("ro client");
    let ro_stop_err = ro_client.stop_session(&session_id).await;
    assert!(
        matches!(ro_stop_err, Err(DeskError::HttpStatus { status: 403, .. })),
        "expected mobile:readonly stop_session to be rejected with 403, got {ro_stop_err:?}"
    );
    let _ = http_json(
        "DELETE",
        &base_url,
        token,
        &format!("/api/network/devices/{paired_device_id}"),
        None,
    );
    let revoked_err = ro_client.get_session_snapshot(&session_id, None).await;
    assert!(
        matches!(revoked_err, Err(DeskError::HttpStatus { status: 401, .. })),
        "expected revoked paired device to fail with 401, got {revoked_err:?}"
    );

    drop(child_guard);
    let (restarted_url, _restarted_guard) =
        spawn_guarded_server(&server_bin, &root, &token_file, &migrations_dir, bound_port);
    let restarted_client =
        DeskClient::new(DeskConfig::new(&restarted_url, token).expect("restarted config"))
            .expect("restarted client");
    let reopened_snap = restarted_client
        .get_session_snapshot(&session_id, None)
        .await
        .expect("snapshot after restart");
    coord.close_and_reopen(
        &reopened_snap,
        LiveStreamSupport::Supported,
        SubagentAutonomyLevel::Supervised,
    );
    assert_eq!(coord.projection().children.len(), 2);
    assert!(
        coord
            .projection()
            .children
            .iter()
            .all(|c| c.parent_thread_id == coord.projection().root_thread_id)
    );
    assert_eq!(coord.side_effect_count(), 0);

    let codex_outcome = client
        .start_session_with_input(
            &StartSessionRequest {
                provider: Some("codex".to_string()),
                purpose: Some("C22 codex subagent check".to_string()),
                title: Some("C22 Codex 부모".to_string()),
                create_worktree: Some(false),
                ..Default::default()
            },
            Some("Run C22 codex check"),
            &[],
        )
        .await
        .expect("start codex session");
    let codex_sid = match codex_outcome {
        StartSessionOutcome::Started { session_id, .. }
        | StartSessionOutcome::Queued { session_id, .. }
        | StartSessionOutcome::Joined { session_id } => session_id,
        other => panic!("unexpected codex start outcome: {other:?}"),
    };
    let codex_deadline = Instant::now() + Duration::from_secs(15);
    let codex_snap = loop {
        let s = client
            .get_session_snapshot(&codex_sid, None)
            .await
            .expect("get codex snapshot");
        let done = s
            .items
            .iter()
            .filter_map(|rec| rec.item.as_subagent())
            .any(|sub| {
                sub.child_thread_id == "codex-child-alpha" && sub.status == ItemStatus::Completed
            });
        if done {
            break s;
        }
        assert!(
            Instant::now() < codex_deadline,
            "timed out waiting for codex subagent; status={:?}, items={:?}",
            s.session.status,
            s.items
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let codex_coord = SubagentControlCoordinator::from_snapshot(
        &codex_snap,
        snap.live_subagent_support_for_provider("codex"),
        SubagentAutonomyLevel::Supervised,
    );
    assert_eq!(codex_coord.projection().children.len(), 1);
    assert_eq!(
        codex_coord.projection().children[0].child_thread_id,
        "codex-child-alpha"
    );
    assert!(
        codex_coord.projection().children[0]
            .control
            .is_observation_only()
    );
}
