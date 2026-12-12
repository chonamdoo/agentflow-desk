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

use desk_protocol::{DeskClient, DeskConfig};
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
async fn real_server_qa_attempt_rejects_foreign_device_before_recording_pass() {
    use desk_protocol::qa::{CreateQaRequestBody, QaJobState, QaPlatform, QaVerdict};

    let guard = temp_dir("qa-device");
    let root = &guard.0;
    let data = root.join("data");
    let lock = root.join("lock");
    let home = root.join("home");
    let repo = root.join("repo");
    for dir in [&data, &lock, &home] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::create_dir_all(repo.join(".git")).unwrap();
    let srv = spawn_isolated_server(root, &data, &lock, &home, None).await;
    let client = DeskClient::new(DeskConfig::new(&srv.base_url, TEST_TOKEN).unwrap()).unwrap();
    let http = reqwest::Client::new();
    let post = |path: &str, body: &Value| {
        http.post(format!("{}{path}", srv.base_url))
            .bearer_auth(TEST_TOKEN)
            .json(body)
            .send()
    };
    let project = post("/api/projects", &json!({"name": "QA", "path": repo}))
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let draft = client
        .create_qa_request(&CreateQaRequestBody {
            request_id: "req-device".into(),
            project_id: project["project"]["id"].as_str().unwrap().into(),
            af_run: "run-device".into(),
            commit_sha: "a".repeat(40),
            suite_id: "smoke".into(),
            required_platforms: vec![QaPlatform::Android, QaPlatform::Ios],
        })
        .await
        .unwrap();
    client
        .approve_qa_request(&draft.request_id, &draft.payload_sha256)
        .await
        .unwrap();
    post(
        "/api/qa-node/register",
        &json!({
            "nodeId": "node-device", "sessionId": "sess-device",
            "projectIds": [draft.project_id], "platforms": ["android", "ios"],
            "simulators": [
                {"platform": "android", "udidOrAvd": "registered-device"},
                {"platform": "ios", "udidOrAvd": "ios-device"}
            ]
        }),
    )
    .await
    .unwrap()
    .error_for_status()
    .unwrap();
    for (platform, device, foreign) in [
        (QaPlatform::Android, "registered-device", "foreign-device"),
        (QaPlatform::Ios, "ios-device", "registered-device"),
    ] {
        let plat = platform.as_str();
        let claimed = post(
            "/api/qa-node/claim",
            &json!({"nodeId": "node-device", "platforms": [plat]}),
        )
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
        let job = &claimed["job"];
        assert_eq!(job["platform"], plat);
        assert_eq!(job["requiredTestIds"], json!(["smoke.launch"]));
        let path = format!("/api/qa-node/jobs/req-device/{plat}/1");
        let mut body = json!({
            "leaseId": job["leaseId"], "nodeId": "node-device", "deviceId": device
        });
        post(&format!("{path}/started"), &body)
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let before = client.get_qa_request(&draft.request_id).await.unwrap();
        let attempt = before.attempts.iter().find(|a| a.platform == platform).unwrap();
        assert_eq!(attempt.state, QaJobState::Running);
        assert!(attempt.result.is_none());
        body = json!({
            "leaseId": job["leaseId"], "nodeId": "node-device", "deviceId": foreign,
            "deviceName": "QA", "osVersion": "1", "verdict": "PASS",
            "builtCommitSha": draft.commit_sha, "checkoutSha": draft.commit_sha,
            "artifactSha256": "b".repeat(64), "installedSha256": "b".repeat(64),
            "appQaRunId": format!("dq-req-device-{plat}-1"),
            "requiredTestIds": job["requiredTestIds"],
            "tests": [{"id": "smoke.launch", "status": "PASS", "deviceId": device}]
        });
        let report = format!("{path}/report");
        let rejected = post(&report, &body).await.unwrap();
        assert_eq!(rejected.status(), reqwest::StatusCode::CONFLICT);
        let after = client.get_qa_request(&draft.request_id).await.unwrap();
        assert_eq!(after.attempts, before.attempts);
        body["deviceId"] = json!(device);
        post(&report, &body).await.unwrap().error_for_status().unwrap();
        let detail = client.get_qa_request(&draft.request_id).await.unwrap();
        let attempt = detail.attempts.iter().find(|a| a.platform == platform).unwrap();
        assert_eq!(attempt.state, QaJobState::Reported);
        assert!(attempt.binding_chain.as_ref().unwrap().matched);
        let result = attempt.result.as_ref().unwrap();
        assert_eq!(result.status, QaVerdict::Pass);
        assert_eq!(result.device_id, device);
        let list = client
            .list_qa_requests(Some(&draft.project_id), Some(&draft.af_run))
            .await
            .unwrap();
        assert_eq!(list[0].attempts, detail.attempts);
    }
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
