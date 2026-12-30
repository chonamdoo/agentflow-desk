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

use desk_protocol::{
    AutomationEventFilter, AutomationGuardsConfig, AutomationQuietHours, AutomationTriagePolicy,
    CapabilityId, CapabilityState, CapabilityUnavailableReason, CreateAutomationRequest,
    DeskClient, DeskConfig, DeskError, FactoryAutonomyMode, FactoryTuningSettings, PostMergeResult,
    PostMergeRevertCheck, PostMergeSignalSource, UpdateAutomationRequest,
    build_factory_autonomy_patch, canonical_automation_event_name, is_capability_available,
    resolve_capability_state,
};
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "proj-add-real-server-token-0123456789abcdef0123456789abcdef0123";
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
        "af-desk-proto-proj-add-{label}-{}-{seq}-{nanos}",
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

    let mut cmd = Command::new(&server_bin);
    cmd.env("HOME", home_dir)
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

#[tokio::test]
async fn real_server_desk_client_add_project_by_path_detailed_journey() {
    let root_guard = temp_dir("journey");
    let root = &root_guard.0;
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("user-home");
    let state_root = root.join("state-root");
    let repo_dir = root.join("sample-repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&home_dir).expect("mkdir home");
    fs::create_dir_all(&state_root).expect("mkdir state-root");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir .git");

    let srv = spawn_isolated_server(root, &data_dir, &lock_dir, &home_dir, None).await;
    let client = DeskClient::new(DeskConfig::new(&srv.base_url, TEST_TOKEN).unwrap()).unwrap();
    let repo_str = repo_dir.display().to_string();
    let expected_lock = data_dir.join("tools.lock.json");

    let missing = client
        .add_project_by_path_detailed(&repo_str)
        .await
        .unwrap_err();
    assert!(missing.summary_ko.contains("tools.lock.json"));
    let missing_guidance = missing.guidance_ko.as_deref().unwrap_or("");
    assert!(missing_guidance.contains("af tools resolve"));
    assert!(missing_guidance.contains(&expected_lock.display().to_string()));
    assert!(missing_guidance.contains("AF_BIN"));
    assert!(
        missing
            .raw_detail
            .as_deref()
            .unwrap_or("")
            .contains("tools_lock_missing")
    );
    assert!(client.get_snapshot().await.unwrap().projects.is_empty());

    fs::write(&expected_lock, "{bad json").expect("write invalid lock");
    let invalid = client
        .add_project_by_path_detailed(&repo_str)
        .await
        .unwrap_err();
    assert!(invalid.summary_ko.contains("tools.lock.json"));
    assert!(
        invalid
            .guidance_ko
            .as_deref()
            .unwrap_or("")
            .contains("af tools resolve")
    );

    let non_exec_af = root.join("af-non-exec");
    fs::write(&non_exec_af, "#!/bin/sh\nexit 0\n").expect("write non-exec");
    fs::set_permissions(&non_exec_af, fs::Permissions::from_mode(0o644)).expect("chmod 644");
    fs::write(
        &expected_lock,
        json!({ "schema": 1, "af": { "path": non_exec_af.display().to_string() } }).to_string(),
    )
    .expect("write non-exec lock");
    let non_exec = client
        .add_project_by_path_detailed(&repo_str)
        .await
        .unwrap_err();
    assert!(non_exec.summary_ko.contains("실행"));
    assert!(
        non_exec
            .guidance_ko
            .as_deref()
            .unwrap_or("")
            .contains("af tools resolve")
    );

    let fake_af = root.join("af-stub");
    let mode_file = root.join("af-mode.txt");
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"state-root\" ]; then\n\
           echo '{{\"resolved\":\"{}\"}}'\n\
           exit 0\n\
         fi\n\
         MODE=$(cat \"{}\" 2>/dev/null || echo ok)\n\
         if [ \"$MODE\" = \"kit_upgrade_blocked\" ]; then\n\
           echo 'af: kit_upgrade_blocked: unfinished run exists' >&2\n\
           exit 78\n\
         fi\n\
         if [ \"$MODE\" = \"state_root_mismatch\" ]; then\n\
           echo '{{\"refused\":\"state_root_mismatch\",\"message\":\"state root differs\"}}'\n\
           exit 2\n\
         fi\n\
         printf '{{\"added\":true,\"kit\":{{\"action\":\"installed\",\"capabilities\":[\"afdesk/5\"],\"differs_from_machine\":false,\"digest\":\"{sha}\",\"version\":\"2.0.0\"}},\"project\":{{\"id\":\"proj-gpui-e2e-1\",\"path\":\"%s\"}}}}\\n' \"$3\"\n\
         exit 0\n",
        state_root.display(),
        mode_file.display(),
        sha = "a".repeat(64),
    );
    fs::write(&fake_af, script).expect("write fake af");
    fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).expect("chmod 755");
    fs::write(
        &expected_lock,
        json!({ "schema": 1, "af": { "path": fake_af.display().to_string() } }).to_string(),
    )
    .expect("write valid lock");

    fs::write(&mode_file, "kit_upgrade_blocked").expect("set mode blocked");
    let blocked = client
        .add_project_by_path_detailed(&repo_str)
        .await
        .unwrap_err();
    assert!(blocked.summary_ko.contains("진행 중인 작업"));

    fs::write(&mode_file, "state_root_mismatch").expect("set mode mismatch");
    let mismatch = client
        .add_project_by_path_detailed(&repo_str)
        .await
        .unwrap_err();
    assert!(mismatch.summary_ko.contains("다른 상태 경로"));

    fs::write(&mode_file, "ok").expect("set mode ok");
    let added = client
        .add_project_by_path_detailed(&repo_str)
        .await
        .expect("locked project-add succeeds");
    assert_eq!(added.as_deref(), Some("proj-gpui-e2e-1"));

    let snap = client.get_snapshot().await.unwrap();
    assert!(
        snap.projects.iter().any(|p| p.id == "proj-gpui-e2e-1"),
        "real server snapshot must project registered project"
    );

    drop(srv);

    let sr_root_guard = temp_dir("state-root-err");
    let sr_root = &sr_root_guard.0;
    let sr_data = sr_root.join("data");
    let sr_lock = sr_root.join("lock");
    let sr_home = sr_root.join("user-home");
    fs::create_dir_all(&sr_data).expect("mkdir sr data");
    fs::create_dir_all(&sr_lock).expect("mkdir sr lock");
    fs::create_dir_all(&sr_home).expect("mkdir sr home");
    let sr_srv = spawn_isolated_server(
        sr_root,
        &sr_data,
        &sr_lock,
        &sr_home,
        Some("relative/state"),
    )
    .await;
    let sr_client =
        DeskClient::new(DeskConfig::new(&sr_srv.base_url, TEST_TOKEN).unwrap()).unwrap();
    let sr_err = sr_client
        .add_project_by_path_detailed(&repo_str)
        .await
        .unwrap_err();
    assert!(sr_err.summary_ko.contains("AGENT_FLOW_STATE_ROOT"));
    assert!(
        sr_err
            .guidance_ko
            .as_deref()
            .unwrap_or("")
            .contains("AGENT_FLOW_STATE_ROOT")
    );
}

#[tokio::test]
async fn real_server_reports_regression_watch_gate_factory_state_and_resume() {
    let root_guard = temp_dir("post-merge-watch");
    let root = &root_guard.0;
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("user-home");
    let repo_dir = root.join("sample-repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&home_dir).expect("mkdir home");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir .git");

    let srv = spawn_isolated_server(root, &data_dir, &lock_dir, &home_dir, None).await;
    let client = DeskClient::new(DeskConfig::new(&srv.base_url, TEST_TOKEN).unwrap()).unwrap();

    let snapshot = client.get_snapshot().await.expect("get snapshot");
    let caps = snapshot.capabilities.expect("snapshot capabilities");
    let state = resolve_capability_state(Some(&caps), CapabilityId::FactoryRegressionWatch);
    assert_eq!(
        state,
        Some(CapabilityState::Unavailable {
            reason: CapabilityUnavailableReason::Disabled,
        })
    );
    assert!(!is_capability_available(
        Some(&caps),
        CapabilityId::FactoryRegressionWatch
    ));

    let http = reqwest::Client::builder().gzip(false).build().unwrap();
    let enable_resp = http
        .patch(format!("{}/api/settings", srv.base_url))
        .bearer_auth(TEST_TOKEN)
        .json(&json!({ "factory": { "enabled": true } }))
        .send()
        .await
        .expect("enable factory settings");
    assert!(
        enable_resp.status().is_success(),
        "PATCH /api/settings failed: {}",
        enable_resp.status()
    );

    let project_id = "pm-watch-proj".to_string();
    let create_resp = http
        .post(format!("{}/api/projects", srv.base_url))
        .bearer_auth(TEST_TOKEN)
        .json(&json!({
            "id": project_id,
            "name": "post-merge-test",
            "path": repo_dir.display().to_string(),
        }))
        .send()
        .await
        .expect("create project request");
    assert!(
        create_resp.status().is_success(),
        "POST /api/projects failed: {}",
        create_resp.status()
    );

    let err = client
        .set_project_autonomy(
            &project_id,
            &json!({
                "mode": "assisted",
                "limits": {
                    "postMergeWatch": {
                        "enabled": true,
                        "environments": ["production"],
                        "healthUrl": null,
                        "migrationPaths": []
                    }
                }
            }),
        )
        .await
        .expect_err("server must reject postMergeWatch.enabled while flag is disabled");
    match err {
        DeskError::HttpStatus { status, message } => {
            assert_eq!(status, 503, "unexpected status {status}: {message}");
            assert!(
                message.contains("capability_unavailable"),
                "expected capability_unavailable in {message}"
            );
        }
        other => panic!("expected HttpStatus 503, got {other:?}"),
    }

    let item_json = json!({
        "id": "item-950",
        "issue": {
            "repo": "acme/demo",
            "number": 950,
            "title": "Regression watch test",
            "author": "owner",
            "labels": [],
            "created_at": 1_764_892_800
        },
        "work_type": "bug",
        "trust": "trusted",
        "last_request_id": "req-950",
        "data": {
            "stage": "watching",
            "merge_sha": "deadbeef",
            "since": 1_764_892_800
        },
        "postMerge": {
            "result": "failed",
            "failedSignals": ["ci"],
            "noDeploymentRecord": true,
            "since": 1_764_892_800,
            "until": 1_764_900_000,
            "revert": {
                "number": 42,
                "url": "https://github.com/org/repo/pull/42",
                "check": "exact"
            }
        }
    });
    let loop_json = json!({
        "mode": "software_factory",
        "pausedReason": "regression",
        "resumeSeq": 0
    });
    let inbox_resolution_json = json!({
        "factoryInboxKind": {
            "kind": "loop_paused",
            "reason": "regression"
        }
    });
    let sql = format!(
        "INSERT INTO factory_items (id, project_id, stage, work_key, item, created_at, updated_at) \
         VALUES ('item-950', '{project_id}', 'watching', 'issue:acme/demo#950', '{}', \
         '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z');\
         INSERT INTO factory_loops (project_id, state, loop, updated_at) \
         VALUES ('{project_id}', 'paused', '{}', '2026-12-27T00:00:00Z') \
         ON CONFLICT(project_id) DO UPDATE SET state = excluded.state, loop = excluded.loop, updated_at = excluded.updated_at;\
         INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, project_id, item_id, resolution, attempts, created_at, updated_at) \
         VALUES ('factory:{project_id}:item-950', 'message', 'open', 'high', 'needs_you', '병합 뒤 CI 실패: #950 Regression watch test', '되돌리기 PR #42', '{project_id}', 'item-950', '{}', 1, '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z');",
        item_json.to_string().replace('\'', "''"),
        loop_json.to_string().replace('\'', "''"),
        inbox_resolution_json.to_string().replace('\'', "''"),
    );
    let sqlite_status = Command::new("sqlite3")
        .arg("-cmd")
        .arg(".timeout 5000")
        .arg(data_dir.join("agentflow.db"))
        .arg(&sql)
        .status()
        .expect("run sqlite3");
    assert!(
        sqlite_status.success(),
        "seed sqlite failed: {sqlite_status}"
    );

    let factory_state = client
        .get_factory_state(&project_id)
        .await
        .expect("get factory state");
    assert_eq!(factory_state.project_id, project_id);
    let seeded_loop = factory_state.loop_state.as_ref().expect("seeded loop");
    assert_eq!(seeded_loop.state, "paused");
    assert_eq!(seeded_loop.paused_reason(), Some("regression"));

    let seeded_item = factory_state
        .items
        .iter()
        .find(|item| item.id == "item-950")
        .expect("seeded factory item");
    let pm = seeded_item.post_merge().expect("decoded postMerge");
    assert_eq!(pm.result, PostMergeResult::Failed);
    assert_eq!(pm.source, Some(PostMergeSignalSource::Ci));
    assert!(pm.has_no_deployment_record());
    let revert = pm.revert.expect("revert pr");
    assert_eq!(revert.number, 42);
    assert_eq!(revert.url, "https://github.com/org/repo/pull/42");
    assert_eq!(revert.check, PostMergeRevertCheck::Exact);

    let inbox = client.list_inbox().await.expect("list inbox");
    let paused_notice = inbox
        .iter()
        .find(|entry| entry.id == format!("factory:{project_id}:item-950"))
        .expect("seeded loop_paused inbox notice");
    assert!(paused_notice.is_factory_paused_notice());

    let resumed = client
        .trigger_factory_control(&project_id, "factory/resume", None)
        .await
        .expect("factory resume");
    assert_eq!(resumed.state, "idle");
    assert_eq!(resumed.paused_reason(), None);
}

#[tokio::test]
async fn real_server_enforces_spec_version_conflict_and_persists_dark_factory_spec_approval_off() {
    let root_guard = temp_dir("spec-version-2727");
    let root = &root_guard.0;
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("user-home");
    let repo_dir = root.join("sample-repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&home_dir).expect("mkdir home");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir .git");
    fs::write(
        repo_dir.join("VISION.md"),
        "# Vision\nShip reliable code.\n",
    )
    .expect("write vision");

    let srv = spawn_isolated_server(root, &data_dir, &lock_dir, &home_dir, None).await;
    let client = DeskClient::new(DeskConfig::new(&srv.base_url, TEST_TOKEN).unwrap()).unwrap();
    let http = reqwest::Client::builder().gzip(false).build().unwrap();

    let enable_resp = http
        .patch(format!("{}/api/settings", srv.base_url))
        .bearer_auth(TEST_TOKEN)
        .json(&json!({ "factory": { "enabled": true } }))
        .send()
        .await
        .expect("enable factory settings");
    assert!(enable_resp.status().is_success());

    let project_id = "spec-2727-proj".to_string();
    let create_resp = http
        .post(format!("{}/api/projects", srv.base_url))
        .bearer_auth(TEST_TOKEN)
        .json(&json!({
            "id": project_id,
            "name": "spec-2727-test",
            "path": repo_dir.display().to_string(),
        }))
        .send()
        .await
        .expect("create project");
    assert!(create_resp.status().is_success());

    client
        .set_project_autonomy(
            &project_id,
            &json!({
                "mode": "dark_factory",
                "limits": {
                    "dailyBudgetUsd": 25.0,
                    "specApproval": false
                }
            }),
        )
        .await
        .expect("enable dark_factory with specApproval false");

    let proj_resp = http
        .get(format!("{}/api/projects/{project_id}", srv.base_url))
        .bearer_auth(TEST_TOKEN)
        .send()
        .await
        .expect("get project");
    assert!(proj_resp.status().is_success());
    let proj_json: Value = proj_resp.json().await.expect("project json");
    let proj_obj = proj_json.get("project").unwrap_or(&proj_json);
    assert_eq!(proj_obj["autonomyMode"], "dark_factory");
    assert_eq!(proj_obj["factoryLimits"]["specApproval"], false);

    let item_json = json!({
        "id": "item-2727",
        "issue": {
            "repo": "acme/demo",
            "number": 2727,
            "title": "Spec version check",
            "author": "owner",
            "labels": [],
            "created_at": 1_764_892_800
        },
        "work_type": "feature",
        "trust": "trusted",
        "last_request_id": "req-2727",
        "data": { "stage": "building", "run": null },
        "specApproval": {
            "state": "pending",
            "requestedAt": "2026-12-27T10:00:00Z",
            "sentAt": "2026-12-27T10:00:05Z",
            "rounds": 0
        }
    });
    let sql = format!(
        "INSERT INTO factory_items (id, project_id, stage, work_key, item, created_at, updated_at) \
         VALUES ('item-2727', '{project_id}', 'building', 'issue:acme/demo#2727', '{}', \
         '2026-12-27T09:50:00Z', '2026-12-27T09:55:00Z');",
        item_json.to_string().replace('\'', "''"),
    );
    let sqlite_status = Command::new("sqlite3")
        .arg("-cmd")
        .arg(".timeout 5000")
        .arg(data_dir.join("agentflow.db"))
        .arg(&sql)
        .status()
        .expect("seed sqlite");
    assert!(sqlite_status.success());

    let state = client
        .get_factory_state(&project_id)
        .await
        .expect("get factory state");
    let seeded = state
        .items
        .iter()
        .find(|item| item.id == "item-2727")
        .expect("seeded item");
    assert_eq!(
        seeded.spec_approval().and_then(|s| s.sent_at).as_deref(),
        Some("2026-12-27T10:00:05Z")
    );
    assert_eq!(
        seeded.spec_decision_version().as_deref(),
        Some("2026-12-27T10:00:00Z")
    );

    let stale_err = client
        .decide_factory_item_spec(
            &project_id,
            "item-2727",
            "approve",
            None,
            Some("2026-12-27T09:00:00Z"),
        )
        .await
        .expect_err("stale version must fail with 409 spec_changed");
    match stale_err {
        DeskError::HttpStatus { status, message } => {
            assert_eq!(status, 409, "unexpected status {status}: {message}");
            assert!(
                message.contains("spec_changed"),
                "expected spec_changed in {message}"
            );
        }
        other => panic!("expected HttpStatus 409, got {other:?}"),
    }

    let approved = client
        .decide_factory_item_spec(
            &project_id,
            "item-2727",
            "approve",
            None,
            seeded.spec_decision_version().as_deref(),
        )
        .await
        .expect("matching version must approve");
    assert_eq!(
        approved.spec_approval().map(|s| s.state).as_deref(),
        Some("approved")
    );

    let repeat_err = client
        .decide_factory_item_spec(
            &project_id,
            "item-2727",
            "approve",
            None,
            Some("2026-12-27T10:00:00Z"),
        )
        .await
        .expect_err("non-pending spec must fail with 409 spec_not_pending");
    match repeat_err {
        DeskError::HttpStatus { status, message } => {
            assert_eq!(status, 409, "unexpected status {status}: {message}");
            assert!(
                message.contains("spec_not_pending"),
                "expected spec_not_pending in {message}"
            );
        }
        other => panic!("expected HttpStatus 409, got {other:?}"),
    }

    let typed_item_json = json!({
        "id": "item-2727-typed",
        "issue": {
            "repo": "acme/demo",
            "number": 2728,
            "title": "Typed ItemState spec version check",
            "author": "owner",
            "labels": [],
            "created_at": 1_764_892_800
        },
        "work_type": "feature",
        "trust": "trusted",
        "last_request_id": "req-2728",
        "protected_touched": false,
        "retry_count": 0,
        "specApproval": {
            "state": "pending",
            "requestedAt": "2026-12-27T11:00:00Z",
            "sentAt": "2026-12-27T11:00:05Z",
            "rounds": 0
        },
        "data": { "stage": "building", "run": null }
    });
    let typed_sql = format!(
        "INSERT INTO factory_items (id, project_id, stage, work_key, item, created_at, updated_at) \
         VALUES ('item-2727-typed', '{project_id}', 'building', 'issue:acme/demo#2728', '{}', \
         '2026-12-27T10:50:00Z', '2026-12-27T10:55:00Z');",
        typed_item_json.to_string().replace('\'', "''"),
    );
    let typed_sqlite_status = Command::new("sqlite3")
        .arg("-cmd")
        .arg(".timeout 5000")
        .arg(data_dir.join("agentflow.db"))
        .arg(&typed_sql)
        .status()
        .expect("seed typed sqlite row");
    assert!(typed_sqlite_status.success());

    let typed_stale_err = client
        .decide_factory_item_spec(
            &project_id,
            "item-2727-typed",
            "approve",
            None,
            Some("2026-12-27T10:00:00Z"),
        )
        .await
        .expect_err("typed ItemState stale version must fail with 409 spec_changed");
    match typed_stale_err {
        DeskError::HttpStatus { status, message } => {
            assert_eq!(status, 409, "unexpected status {status}: {message}");
            assert!(
                message.contains("spec_changed"),
                "expected spec_changed in {message}"
            );
        }
        other => panic!("expected HttpStatus 409, got {other:?}"),
    }

    let empty_fb_err = client
        .decide_factory_item_spec(
            &project_id,
            "item-2727-typed",
            "changes_requested",
            Some("   "),
            Some("2026-12-27T11:00:00Z"),
        )
        .await
        .expect_err("blank changes_requested feedback must fail with 400 invalid_request");
    match empty_fb_err {
        DeskError::HttpStatus { status, message } => {
            assert_eq!(status, 400, "unexpected status {status}: {message}");
            assert!(
                message.contains("invalid_request"),
                "expected invalid_request in {message}"
            );
        }
        other => panic!("expected HttpStatus 400, got {other:?}"),
    }

    let revised = client
        .decide_factory_item_spec(
            &project_id,
            "item-2727-typed",
            "changes_requested",
            Some("에러 처리를 보완해 주세요"),
            Some("2026-12-27T11:00:00Z"),
        )
        .await
        .expect("changes_requested with feedback and matching version must succeed");
    let revised_spec = revised.spec_approval().expect("revised specApproval");
    assert_eq!(revised_spec.state, "changes_requested");
    assert_eq!(revised_spec.rounds, 1);
    assert_eq!(
        revised_spec.feedback.as_deref(),
        Some("에러 처리를 보완해 주세요")
    );
}

#[tokio::test]
async fn real_server_automation_event_triggers_filters_actions_and_guards_round_trip() {
    let root_guard = temp_dir("auto-2582");
    let root = &root_guard.0;
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("user-home");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&home_dir).expect("mkdir home");

    let srv = spawn_isolated_server(root, &data_dir, &lock_dir, &home_dir, None).await;
    let client = DeskClient::new(DeskConfig::new(&srv.base_url, TEST_TOKEN).unwrap()).unwrap();

    let filter = AutomationEventFilter {
        labels: vec!["ci".to_string(), "urgent".to_string()],
        authors: vec!["alice".to_string()],
        branches: vec!["main".to_string(), "release".to_string()],
    };
    let trigger = filter.apply_to_trigger(&json!({}), "pr.checks_failed");
    let guards = AutomationGuardsConfig {
        overlap_policy: "queue".to_string(),
        max_concurrent: Some(2),
        max_per_day: Some(5),
        quiet_hours: Some(AutomationQuietHours {
            start: "22:00".to_string(),
            end: "07:00".to_string(),
            timezone: None,
        }),
        catch_up_missed: true,
    }
    .apply_to_value(&json!({}), true);

    let created = client
        .create_automation(&CreateAutomationRequest {
            name: "PR Checks PM Alert".to_string(),
            description: Some("Notify PM on CI failure".to_string()),
            enabled: true,
            trigger,
            action: json!({
                "type": "message_pm",
                "message": "PR checks failed on {{pr.branch}}"
            }),
            target: json!({ "type": "all_projects" }),
            guards,
            work_key: None,
        })
        .await
        .expect("create event automation with message_pm and guards");

    let fetched = client
        .get_automation(&created.id)
        .await
        .expect("read back created automation");
    assert_eq!(fetched.trigger["type"], "event");
    assert_eq!(fetched.trigger["event"], "pr.checks_failed");
    let loaded_filter = AutomationEventFilter::from_trigger_value(&fetched.trigger);
    assert_eq!(loaded_filter, filter);
    assert_eq!(fetched.action["type"], "message_pm");
    assert_eq!(
        fetched.action["message"],
        "PR checks failed on {{pr.branch}}"
    );
    let loaded_guards = AutomationGuardsConfig::from_value(&fetched.guards);
    assert_eq!(loaded_guards.overlap_policy, "queue");
    assert_eq!(loaded_guards.max_concurrent, Some(2));
    assert_eq!(loaded_guards.max_per_day, Some(5));
    assert!(loaded_guards.catch_up_missed);
    assert_eq!(
        loaded_guards
            .quiet_hours
            .as_ref()
            .map(|q| (q.start.as_str(), q.end.as_str())),
        Some(("22:00", "07:00"))
    );

    let mut triage_action = json!({
        "type": "triage",
        "instructions": "Triage finished session follow-ups"
    });
    let triage_policy = AutomationTriagePolicy {
        comment: false,
        close_rejected: true,
        auto_start: true,
    };
    triage_policy.apply_to_policy_object(triage_action.as_object_mut().expect("object"));
    let updated_guards = AutomationGuardsConfig {
        overlap_policy: "run-anyway".to_string(),
        max_concurrent: Some(3),
        max_per_day: None,
        quiet_hours: None,
        catch_up_missed: false,
    }
    .apply_to_value(&fetched.guards, true);

    let updated = client
        .update_automation(
            &created.id,
            &UpdateAutomationRequest {
                trigger: Some(json!({ "type": "event", "event": "session.finished" })),
                action: Some(triage_action),
                guards: Some(updated_guards),
                ..Default::default()
            },
        )
        .await
        .expect("update automation to session.finished and triage");

    assert_eq!(updated.trigger["event"], "session.finished");
    assert_eq!(updated.action["type"], "triage");
    assert_eq!(
        AutomationTriagePolicy::from_action_value(&updated.action),
        triage_policy
    );
    assert_eq!(updated.guards["overlapPolicy"], "run-anyway");
    assert_eq!(updated.guards["maxConcurrent"], 3);
    assert!(updated.guards["maxPerDay"].is_null());
    assert!(updated.guards["quietHours"].is_null());
    assert_eq!(updated.guards["catchUpMissed"], false);

    let canonical = client
        .create_automation(&CreateAutomationRequest {
            name: "Legacy Event".to_string(),
            description: None,
            enabled: false,
            trigger: json!({
                "type": "event",
                "event": "github.issue.opened",
                "filter": { "labels": ["triage"] }
            }),
            action: json!({ "type": "message_pm", "message": "New issue" }),
            target: json!({ "type": "all_projects" }),
            guards: json!({}),
            work_key: None,
        })
        .await
        .expect("create legacy event automation");
    assert_eq!(
        canonical.trigger["event"]
            .as_str()
            .map(canonical_automation_event_name),
        Some("issue.opened")
    );
    assert_eq!(canonical.trigger["event"], "issue.opened");

    let bad_guard_err = client
        .update_automation(
            &created.id,
            &UpdateAutomationRequest {
                guards: Some(json!({ "maxConcurrent": 0 })),
                ..Default::default()
            },
        )
        .await
        .expect_err("maxConcurrent 0 must fail validation");
    assert!(matches!(
        bad_guard_err,
        DeskError::HttpStatus { status: 400, .. }
    ));

    let bad_quiet_err = client
        .update_automation(
            &created.id,
            &UpdateAutomationRequest {
                guards: Some(json!({ "quietHours": { "start": "25:00", "end": "07:00" } })),
                ..Default::default()
            },
        )
        .await
        .expect_err("invalid quietHours must fail validation");
    assert!(matches!(
        bad_quiet_err,
        DeskError::HttpStatus { status: 400, .. }
    ));

    let _ = client.delete_automation(&created.id).await;
    let _ = client.delete_automation(&canonical.id).await;
}

#[tokio::test]
async fn real_server_persists_factory_tuning_rejects_invalid_keys_and_round_trips_fix_attempts() {
    let root_guard = temp_dir("factory-tuning-2562-3254");
    let root = &root_guard.0;
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("user-home");
    let repo_dir = root.join("sample-repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&home_dir).expect("mkdir home");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir .git");
    fs::write(
        repo_dir.join("VISION.md"),
        "# Vision\nShip reliable factory tuning.\n",
    )
    .expect("write vision");

    let srv = spawn_isolated_server(root, &data_dir, &lock_dir, &home_dir, None).await;
    let client = DeskClient::new(DeskConfig::new(&srv.base_url, TEST_TOKEN).unwrap()).unwrap();
    let http = reqwest::Client::builder().gzip(false).build().unwrap();

    let enable_resp = http
        .patch(format!("{}/api/settings", srv.base_url))
        .bearer_auth(TEST_TOKEN)
        .json(&json!({ "factory": { "enabled": true } }))
        .send()
        .await
        .expect("enable factory settings");
    assert!(enable_resp.status().is_success());

    let project_id = "tuning-2562-proj".to_string();
    let create_resp = http
        .post(format!("{}/api/projects", srv.base_url))
        .bearer_auth(TEST_TOKEN)
        .json(&json!({
            "id": project_id,
            "name": "tuning-2562-test",
            "path": repo_dir.display().to_string(),
        }))
        .send()
        .await
        .expect("create project");
    assert!(create_resp.status().is_success());

    let patch = build_factory_autonomy_patch(
        FactoryAutonomyMode::SoftwareFactory,
        Some(&json!({
            "dailyBudgetUsd": 30.0,
            "maxConcurrentBuilds": 3,
            "maxFixAttempts": 1,
            "specApproval": true,
            "autoMerge": false,
            "allowDeploy": true
        })),
        Some(&FactoryTuningSettings {
            spot_check_percent: Some(25),
            learn_from_reviews: Some(false),
        }),
    )
    .expect("valid factory autonomy patch");
    assert!(patch["limits"].get("autoMerge").is_none());
    assert!(patch["limits"].get("allowDeploy").is_none());

    client
        .set_project_autonomy(&project_id, &patch)
        .await
        .expect("persist factory tuning");

    let state = client
        .get_factory_state(&project_id)
        .await
        .expect("read factory state");
    let loop_rec = state.loop_state.as_ref().expect("loop record");
    let limits = loop_rec.limits().expect("limits object");
    assert_eq!(limits["maxConcurrentBuilds"], 3);
    assert_eq!(limits["maxFixAttempts"], 1);
    assert_eq!(limits["dailyBudgetUsd"], 30.0);
    assert_eq!(limits["specApproval"], true);
    let tuning = loop_rec.tuning();
    assert_eq!(tuning.spot_check_percent, Some(25));
    assert_eq!(tuning.learn_from_reviews, Some(false));
    assert!(!tuning.effective_learn_from_reviews());

    let toggle_only = build_factory_autonomy_patch(
        FactoryAutonomyMode::SoftwareFactory,
        None,
        Some(&FactoryTuningSettings {
            spot_check_percent: None,
            learn_from_reviews: Some(true),
        }),
    )
    .expect("toggle learnFromReviews patch");
    client
        .set_project_autonomy(&project_id, &toggle_only)
        .await
        .expect("toggle learnFromReviews back on");

    let state_after_toggle = client
        .get_factory_state(&project_id)
        .await
        .expect("read factory state after toggle");
    let loop_after = state_after_toggle.loop_state.as_ref().expect("loop record");
    assert_eq!(loop_after.limits().unwrap()["maxConcurrentBuilds"], 3);
    assert_eq!(loop_after.limits().unwrap()["maxFixAttempts"], 1);
    assert_eq!(loop_after.tuning().spot_check_percent, Some(25));
    assert_eq!(loop_after.tuning().learn_from_reviews, Some(true));

    let bad_fix = client
        .set_project_autonomy(
            &project_id,
            &json!({
                "mode": "software_factory",
                "limits": { "dailyBudgetUsd": 30.0, "maxFixAttempts": 99 }
            }),
        )
        .await
        .expect_err("server must reject maxFixAttempts=99");
    match bad_fix {
        DeskError::HttpStatus { status, message } => {
            assert_eq!(status, 400, "unexpected status {status}: {message}");
            assert!(message.contains("invalid_request"), "{message}");
        }
        other => panic!("expected HttpStatus 400, got {other:?}"),
    }

    let bad_limit_key = client
        .set_project_autonomy(
            &project_id,
            &json!({
                "mode": "software_factory",
                "limits": { "dailyBudgetUsd": 30.0, "allowDeploy": true }
            }),
        )
        .await
        .expect_err("server must reject unknown limit key");
    match bad_limit_key {
        DeskError::HttpStatus { status, message } => {
            assert_eq!(status, 400, "unexpected status {status}: {message}");
            assert!(message.contains("invalid_request"), "{message}");
        }
        other => panic!("expected HttpStatus 400, got {other:?}"),
    }

    let bad_tuning_key = client
        .set_project_autonomy(
            &project_id,
            &json!({
                "mode": "software_factory",
                "tuning": { "unknownTuning": true }
            }),
        )
        .await
        .expect_err("server must reject unknown tuning key");
    match bad_tuning_key {
        DeskError::HttpStatus { status, message } => {
            assert_eq!(status, 400, "unexpected status {status}: {message}");
            assert!(message.contains("invalid_request"), "{message}");
        }
        other => panic!("expected HttpStatus 400, got {other:?}"),
    }

    let bad_auto_merge = client
        .set_project_autonomy(
            &project_id,
            &json!({
                "mode": "software_factory",
                "limits": { "dailyBudgetUsd": 30.0, "autoMerge": true }
            }),
        )
        .await
        .expect_err("server must reject autoMerge=true");
    match bad_auto_merge {
        DeskError::HttpStatus { status, message } => {
            assert_eq!(status, 409, "unexpected status {status}: {message}");
            assert!(message.contains("auto_merge_unavailable"), "{message}");
        }
        other => panic!("expected HttpStatus 409, got {other:?}"),
    }

    let item_json = json!({
        "id": "item-3254",
        "issue": {
            "repo": "acme/demo",
            "number": 3254,
            "title": "Fix attempts round trip",
            "author": "owner",
            "labels": [],
            "created_at": 1_764_892_800
        },
        "work_type": "bug",
        "trust": "trusted",
        "last_request_id": "req-3254",
        "protected_touched": false,
        "retry_count": 3,
        "fixAttempts": 1,
        "data": { "stage": "building", "request_id": "req-3254", "run": null }
    });
    let sql = format!(
        "INSERT INTO factory_items (id, project_id, stage, work_key, item, created_at, updated_at) \
         VALUES ('item-3254', '{project_id}', 'building', 'issue:acme/demo#3254', '{}', \
         '2026-12-27T12:00:00Z', '2026-12-27T12:00:00Z');",
        item_json.to_string().replace('\'', "''"),
    );
    let sqlite_status = Command::new("sqlite3")
        .arg("-cmd")
        .arg(".timeout 5000")
        .arg(data_dir.join("agentflow.db"))
        .arg(&sql)
        .status()
        .expect("seed sqlite item-3254");
    assert!(sqlite_status.success());

    let state_with_item = client
        .get_factory_state(&project_id)
        .await
        .expect("read factory state with item");
    let item = state_with_item
        .items
        .iter()
        .find(|row| row.id == "item-3254")
        .expect("seeded item-3254");
    assert_eq!(item.fix_attempts(), 1);
    assert_eq!(item.max_fix_attempts(), Some(1));
    assert_eq!(item.item["retry_count"], 3);
}
