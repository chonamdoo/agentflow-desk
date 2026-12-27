#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::setup_status::SetupProbeEnv;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "af-review-q2-test-token-0123456789abcdef0123456789";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn unique_temp_dir(label: &str) -> TempDirGuard {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-review-q2-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    TempDirGuard(dir)
}

fn write_executable(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, body).expect("write executable");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod executable");
    path
}

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("encode body"))
        .unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"));
    if !bytes.is_empty() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

struct Q2Harness {
    _root_guard: TempDirGuard,
    data_dir: PathBuf,
    repo_dir: PathBuf,
    af_log_path: PathBuf,
    af_show_json_path: PathBuf,
    af_show_exit_path: PathBuf,
    codex_login_state_path: PathBuf,
    server: RunningServer,
}

impl Q2Harness {
    async fn start(label: &str) -> Self {
        let guard = unique_temp_dir(label);
        let root = guard.0.clone();
        let data_dir = root.join("data");
        let lock_home = root.join("lock");
        let bin_dir = root.join("bin");
        let setup_home = root.join("setup-home");
        let discovery_home = root.join("discovery-home");
        let repo_dir = root.join("repo");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(&lock_home).expect("lock home");
        fs::create_dir_all(&bin_dir).expect("bin dir");
        fs::create_dir_all(&setup_home).expect("setup home");
        fs::create_dir_all(&discovery_home).expect("discovery home");
        fs::create_dir_all(repo_dir.join(".git").join("agent-flow").join("kit")).expect("kit dir");

        let af_log_path = root.join("af-invocations.log");
        let af_show_json_path = root.join("af-review-show.json");
        let af_show_exit_path = root.join("af-review-show.exit");
        let codex_login_state_path = root.join("codex-login.state");
        fs::write(&af_show_exit_path, "0").expect("write show exit");
        fs::write(&codex_login_state_path, "in").expect("write codex state");

        write_executable(
            &bin_dir,
            "claude",
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo '2.1.300 (Claude Code)'\n  exit 0\nfi\necho '{\"loggedIn\":true,\"authMethod\":\"oauth\",\"email\":\"reviewer@example.com\"}'\n",
        );
        write_executable(
            &bin_dir,
            "codex",
            &format!(
                "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo 'codex-cli 0.160.0'\n  exit 0\nfi\nread -r st < '{}'\nif [ \"$st\" = \"in\" ]; then\n  echo 'Logged in using ChatGPT'\n  exit 0\nfi\necho 'Not logged in'\nexit 1\n",
                codex_login_state_path.display()
            ),
        );
        write_executable(
            &bin_dir,
            "git",
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo 'git version 2.45.0'\n  exit 0\nfi\nif [ \"$3\" = \"user.name\" ]; then\n  echo 'QA Reviewer'\n  exit 0\nfi\nif [ \"$3\" = \"user.email\" ]; then\n  echo 'qa@example.com'\n  exit 0\nfi\nexit 1\n",
        );

        let state_root = root.join("state-root");
        fs::create_dir_all(&state_root).expect("state root");
        let start_flips_codex = root.join("af-start-flips-codex");
        let af_script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{log}'\ncmd=\"$1\"\nif [ \"$cmd\" = \"--version\" ]; then\n  echo 'af 2.6.0'\n  exit 0\nfi\nif [ \"$cmd\" = \"state-root\" ]; then\n  echo '{{\"resolved\":\"{state_root}\"}}'\n  exit 0\nfi\nif [ \"$cmd\" = \"host\" ] && [ \"$2\" = \"id\" ]; then\n  echo '0190a1b2-c3d4-7e5f-8a9b-0000000000aa'\n  exit 0\nfi\nif [ \"$cmd\" = \"review\" ] && [ \"$2\" = \"show\" ]; then\n  read -r rc < '{exit_file}'\n  if [ \"$rc\" != \"0\" ]; then\n    echo 'kit_too_old: upgrade project kit' >&2\n    exit \"$rc\"\n  fi\n  cat '{show_file}'\n  exit 0\nfi\nif [ \"$cmd\" = \"review\" ] && [ \"$2\" = \"set\" ]; then\n  echo '{{\"ok\":true}}'\n  exit 0\nfi\nif [ \"$cmd\" = \"project\" ] && [ \"$2\" = \"set\" ]; then\n  echo '{{\"ok\":true}}'\n  exit 0\nfi\nif [ \"$cmd\" = \"start\" ]; then\n  if [ -f '{flip_flag}' ]; then\n    printf 'in\\n' > '{codex_state}'\n  fi\n  echo '{{\"run\":\"run-q2-1\",\"status\":\"queued\"}}'\n  exit 0\nfi\necho '{{}}'\n",
            log = af_log_path.display(),
            state_root = state_root.display(),
            exit_file = af_show_exit_path.display(),
            show_file = af_show_json_path.display(),
            flip_flag = start_flips_codex.display(),
            codex_state = codex_login_state_path.display(),
        );
        let af_bin = write_executable(&bin_dir, "af", &af_script);
        fs::write(
            data_dir.join("tools.lock.json"),
            json!({ "schema": 1, "af": { "path": af_bin.display().to_string() } }).to_string(),
        )
        .expect("write tools.lock.json");

        let config = Config {
            host: "127.0.0.1".to_string(),
            port: 0,
            token: TEST_TOKEN.to_string(),
            version: "0.7.10-q2".to_string(),
            host_mode: HostMode::Normal,
            attach_port: None,
            headless_host: true,
            enable_ssh_attach: false,
            instance_id: "inst-q2".to_string(),
            legacy_upstream: None,
            shadow_log: None,
            allowed_origins: Vec::new(),
            resume_cmd: None,
            lock_home,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        };
        let server =
            spawn_server_with_isolated_discovery(config, discovery_home, bin_dir.clone(), true)
                .await
                .expect("spawn server");
        server.set_test_setup_probe_env(
            Some(SetupProbeEnv::for_isolated_path(
                bin_dir,
                setup_home,
                Duration::from_secs(2),
            )),
            Some(Duration::from_secs(60)),
        );

        Self {
            _root_guard: guard,
            data_dir,
            repo_dir,
            af_log_path,
            af_show_json_path,
            af_show_exit_path,
            codex_login_state_path,
            server,
        }
    }

    fn write_kit(&self, capabilities: &[&str], pinned: &[&str]) {
        fs::write(
            self.repo_dir
                .join(".git")
                .join("agent-flow")
                .join("kit")
                .join("kit.json"),
            json!({
                "version": "2.6.0",
                "capabilities": capabilities,
                "pinned_providers": pinned,
            })
            .to_string(),
        )
        .expect("write kit.json");
    }

    fn write_af_review_show(&self, val: &Value) {
        fs::write(
            &self.af_show_json_path,
            serde_json::to_string(val).expect("serialize show json"),
        )
        .expect("write af-review-show.json");
    }

    fn set_codex_logged_in(&self, logged_in: bool) {
        fs::write(
            &self.codex_login_state_path,
            if logged_in { "in" } else { "out" },
        )
        .expect("write codex login state");
    }

    fn clear_af_log(&self) {
        let _ = fs::remove_file(&self.af_log_path);
    }

    fn read_af_log(&self) -> Vec<String> {
        fs::read_to_string(&self.af_log_path)
            .unwrap_or_default()
            .lines()
            .map(ToString::to_string)
            .collect()
    }

    fn seed_projection_project(&self, pid: &str) {
        let proj_db_path = self.data_dir.join("projection.db");
        let seed_proj = std::process::Command::new("python3")
            .args([
                "-c",
                r#"
import sqlite3, sys
db_path, pid, repo_dir = sys.argv[1:4]
conn = sqlite3.connect(db_path)
conn.execute("CREATE TABLE IF NOT EXISTS projects (id TEXT PRIMARY KEY, path TEXT NOT NULL, kit_json TEXT)")
conn.execute("INSERT OR REPLACE INTO projects (id, path, kit_json) VALUES (?, ?, NULL)", (pid, repo_dir))
conn.commit()
conn.close()
"#,
                &proj_db_path.display().to_string(),
                pid,
                &self.repo_dir.display().to_string(),
            ])
            .status()
            .expect("seed projects table");
        assert!(seed_proj.success(), "seed projects table failed");
    }
}

fn default_show_payload(floor: &str, declared_slots: Value, max_parallel: u64) -> Value {
    json!({
        "units": [
            {
                "provider": "claude",
                "pinned": true,
                "version": "2.1.300",
                "launcher": "/usr/local/bin/claude",
                "credential": "host_session"
            },
            {
                "provider": "codex",
                "pinned": true,
                "version": "0.160.0",
                "launcher": "/usr/local/bin/codex",
                "credential": "seeded_login"
            }
        ],
        "backend": "sandbox",
        "floor": floor,
        "required": if floor == "single" { 1 } else { 2 },
        "profile": "default",
        "declared": {
            "slots": declared_slots,
            "max_parallel": max_parallel
        }
    })
}

#[tokio::test]
async fn t_d1_status_usability_matrix_and_degraded_kit_fallback() {
    let h = Q2Harness::start("td1").await;
    let port = h.server.port();

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "path": h.repo_dir.display().to_string(), "name": "Q2Status" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    for (id, label, profile_dir) in [
        ("acc-c1", "Claude Primary", "profiles/claude-1"),
        ("acc-c2", "Claude Backup", "profiles/claude-2"),
    ] {
        let (st_acc, err_acc) = http_req(
            port,
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": id,
                "providerKind": "claude",
                "label": label,
                "authMode": "subscription_cli",
                "profileDir": profile_dir,
                "enabled": true
            })),
        )
        .await;
        assert!(
            st_acc.is_success(),
            "create provider account failed: {st_acc} {err_acc}"
        );
    }

    h.write_kit(&["afdesk/1", "afdesk/5"], &["claude"]);
    h.clear_af_log();
    let (st, old_kit_status) = http_req(
        port,
        Method::GET,
        &format!("/api/af/review/status?projectId={pid}&refresh=1"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(old_kit_status["supportsReviewConfig"], json!(false));
    assert_eq!(old_kit_status["degradedReason"], json!("kit_too_old"));
    assert_eq!(old_kit_status["usableCount"], json!(0));
    assert!(
        h.read_af_log()
            .iter()
            .all(|line| !line.contains("review show")),
        "must not invoke af review show when kit lacks afdesk/6"
    );
    let units_old = old_kit_status["units"].as_array().expect("units");
    let claude_old = units_old
        .iter()
        .find(|u| u["provider"] == "claude")
        .expect("claude");
    assert_eq!(claude_old["pinned"], json!(true));
    assert_eq!(claude_old["reason"], json!("unknown"));
    let codex_old = units_old
        .iter()
        .find(|u| u["provider"] == "codex")
        .expect("codex");
    assert_eq!(codex_old["pinned"], json!(false));
    assert_eq!(codex_old["reason"], json!("not_pinned"));

    h.write_kit(&["afdesk/1", "afdesk/5", "afdesk/6"], &["claude", "codex"]);
    h.write_af_review_show(&default_show_payload(
        "cross_provider",
        json!([
            { "provider": "claude", "model": "claude-sonnet-4-6", "effort": "medium" },
            { "provider": "codex", "model": "gpt-5.4", "effort": "high" }
        ]),
        1,
    ));

    let (st, ready) = http_req(
        port,
        Method::GET,
        &format!("/api/af/review/status?projectId={pid}&refresh=1"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ready["supportsReviewConfig"], json!(true));
    assert_eq!(ready["usableCount"], json!(2));
    assert_eq!(ready["recommendedMaxParallel"], json!(2));
    assert_eq!(ready["drift"], json!("none"));
    assert_eq!(ready["floor"], json!("cross_provider"));
    assert_eq!(ready["required"], json!(2));
    assert_eq!(ready["supportsEffort"]["claude"], json!(true));
    assert_eq!(ready["supportsEffort"]["codex"], json!(true));
    assert_eq!(ready["supportsEffort"]["agy"], json!(true));
    let claude_ready = ready["units"]
        .as_array()
        .expect("units")
        .iter()
        .find(|u| u["provider"] == "claude")
        .expect("claude");
    assert_eq!(claude_ready["usable"], json!(true));
    assert_eq!(claude_ready["accountCount"], json!(2));
    assert_eq!(
        claude_ready["accountLabels"],
        json!(["Claude Primary", "Claude Backup"])
    );

    h.set_codex_logged_in(false);
    let (st, codex_out) = http_req(
        port,
        Method::GET,
        &format!("/api/af/review/status?projectId={pid}&refresh=1"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(codex_out["usableCount"], json!(1));
    assert_eq!(codex_out["drift"], json!("fewer"));
    let codex_unit = codex_out["units"]
        .as_array()
        .expect("units")
        .iter()
        .find(|u| u["provider"] == "codex")
        .expect("codex");
    assert_eq!(codex_unit["usable"], json!(false));
    assert_eq!(codex_unit["reason"], json!("logged_out"));

    h.set_codex_logged_in(true);
    fs::write(
        h.data_dir.join("settings.json"),
        json!({ "providers": { "disabled": ["codex"] } }).to_string(),
    )
    .expect("disable codex in settings");
    let (st, disabled_res) = http_req(
        port,
        Method::GET,
        &format!("/api/af/review/status?projectId={pid}&refresh=1"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(disabled_res["usableCount"], json!(1));
    let codex_disabled = disabled_res["units"]
        .as_array()
        .expect("units")
        .iter()
        .find(|u| u["provider"] == "codex")
        .expect("codex");
    assert_eq!(codex_disabled["usable"], json!(false));
    assert_eq!(codex_disabled["disabled"], json!(true));
    assert_eq!(codex_disabled["reason"], json!("disabled"));

    fs::write(&h.af_show_exit_path, "78").expect("force kit_too_old");
    let (st, exit_78) = http_req(
        port,
        Method::GET,
        &format!("/api/af/review/status?projectId={pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(exit_78["supportsReviewConfig"], json!(false));
}

#[tokio::test]
async fn t_d2_put_config_invokes_af_review_set_and_never_writes_local_yaml() {
    let h = Q2Harness::start("td2").await;
    let port = h.server.port();

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "path": h.repo_dir.display().to_string(), "name": "Q2Config" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    h.write_kit(&["afdesk/1", "afdesk/6"], &["claude", "codex"]);
    h.write_af_review_show(&default_show_payload(
        "cross_provider",
        json!([{ "provider": "claude" }]),
        1,
    ));

    h.set_codex_logged_in(false);
    let (st, _) = http_req(
        port,
        Method::GET,
        &format!("/api/af/review/status?projectId={pid}&refresh=1"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, conflict_res) = http_req(
        port,
        Method::PUT,
        "/api/af/review/config",
        Some(json!({
            "projectId": pid,
            "slots": [
                { "provider": "claude", "model": "claude-sonnet-4-6", "effort": "high" },
                { "provider": "codex", "model": "gpt-5.4", "effort": "medium" }
            ],
            "maxParallel": 2
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(conflict_res["error"]["code"], json!("provider_unusable"));
    assert_eq!(conflict_res["error"]["provider"], json!("codex"));
    assert_eq!(conflict_res["error"]["reason"], json!("logged_out"));

    h.set_codex_logged_in(true);
    let (st, _) = http_req(
        port,
        Method::GET,
        &format!("/api/af/review/status?projectId={pid}&refresh=1"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, bad_effort) = http_req(
        port,
        Method::PUT,
        "/api/af/review/config",
        Some(json!({
            "projectId": pid,
            "slots": [{ "provider": "claude", "effort": "bad effort!" }],
            "maxParallel": 1
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(bad_effort["error"]["code"], json!("invalid_effort"));

    let (st, bad_parallel) = http_req(
        port,
        Method::PUT,
        "/api/af/review/config",
        Some(json!({
            "projectId": pid,
            "slots": [{ "provider": "claude" }],
            "maxParallel": 2
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_parallel["error"]["code"], json!("invalid_max_parallel"));

    let (st, dup_prov) = http_req(
        port,
        Method::PUT,
        "/api/af/review/config",
        Some(json!({
            "projectId": pid,
            "slots": [
                { "provider": "claude" },
                { "provider": "claude" }
            ],
            "maxParallel": 1
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(dup_prov["error"]["code"], json!("duplicate_provider"));

    let (st, bad_prov) = http_req(
        port,
        Method::PUT,
        "/api/af/review/config",
        Some(json!({
            "projectId": pid,
            "slots": [{ "provider": "unknown-provider" }],
            "maxParallel": 1
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_prov["error"]["code"], json!("invalid_provider"));

    let (st, bad_model) = http_req(
        port,
        Method::PUT,
        "/api/af/review/config",
        Some(json!({
            "projectId": pid,
            "slots": [{ "provider": "claude", "model": "bad model:colon" }],
            "maxParallel": 1
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_model["error"]["code"], json!("invalid_model"));

    h.clear_af_log();
    let (st, ok_put) = http_req(
        port,
        Method::PUT,
        "/api/af/review/config",
        Some(json!({
            "projectId": pid,
            "slots": [
                { "provider": "claude", "model": "claude-sonnet-4-6", "effort": "high" },
                { "provider": "codex", "model": "gpt-5.4", "effort": "medium" }
            ],
            "maxParallel": 2
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ok_put["ok"], json!(true));
    let log = h.read_af_log();
    let set_cmd = log
        .iter()
        .find(|line| line.starts_with("review set "))
        .expect("af review set invocation logged");
    assert_eq!(
        set_cmd,
        &format!(
            "review set --project {pid} --slot claude:claude-sonnet-4-6:high --slot codex:gpt-5.4:medium --max-parallel 2"
        )
    );
    assert!(
        !h.repo_dir.join(".agent-flow").join("profiles").exists(),
        "server must never write .local.yaml directly"
    );

    h.clear_af_log();
    let (st, unconfirmed_floor) = http_req(
        port,
        Method::POST,
        "/api/af/review/floor",
        Some(json!({ "projectId": pid, "floor": "single", "confirm": false })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(
        unconfirmed_floor["error"]["code"],
        json!("confirmation_required")
    );
    assert!(h.read_af_log().is_empty());

    let (st, bad_floor) = http_req(
        port,
        Method::POST,
        "/api/af/review/floor",
        Some(json!({ "projectId": pid, "floor": "invalid_mode", "confirm": true })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_floor["error"]["code"], json!("invalid_floor"));

    h.write_af_review_show(&default_show_payload(
        "single",
        json!([{ "provider": "claude" }]),
        1,
    ));
    let (st, ok_floor) = http_req(
        port,
        Method::POST,
        "/api/af/review/floor",
        Some(json!({ "projectId": pid, "floor": "single", "confirm": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ok_floor["ok"], json!(true));
    assert_eq!(ok_floor["status"]["floor"], json!("single"));
    assert_eq!(ok_floor["status"]["required"], json!(1));
    let floor_log = h.read_af_log();
    assert!(
        floor_log
            .iter()
            .any(|line| line == &format!("project set {pid} --review-floor single"))
    );
}

fn seed_slug(db: &af_desk_db::DeskDb, path: &Path, slug: &str) -> String {
    let (project, _) = db
        .create_project(&json!({"name": "Legacy", "path": path}))
        .expect("create desk project");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE projects SET slug = ? WHERE id = ?",
            (slug, &project.id),
        )?;
        Ok(())
    })
    .expect("seed legacy slug");
    let row = db.get_project(&project.id).expect("read legacy project");
    json!(row)["slug"].as_str().expect("wire slug").to_owned()
}

#[tokio::test]
async fn start_rejects_a_regular_file_before_running_af() {
    let h = Q2Harness::start("start-file").await;
    let file = h.repo_dir.join("not-a-project");
    fs::write(&file, b"not a directory").expect("write file");
    h.clear_af_log();
    let (status, body) = http_req(
        h.server.port(),
        Method::POST,
        "/api/af/start",
        Some(json!({"project": file, "task": "t1", "provider": "claude"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "invalid_request");
    assert!(
        h.read_af_log()
            .iter()
            .all(|line| !line.starts_with("start "))
    );
}

#[tokio::test]
async fn legacy_alias_resolves_registered_af_project_for_compositions_and_review() {
    let h = Q2Harness::start("legacy-alias").await;
    let port = h.server.port();
    let db = af_desk_db::DeskDb::open(
        &h.data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open desk db");
    let alias = seed_slug(&db, &h.repo_dir, &"legacy-project-".repeat(4));
    assert!(alias.starts_with("p--"));
    let af_id = "registered-repo";
    h.seed_projection_project(af_id);
    db.with_conn(|conn| {
        conn.execute(
            "ATTACH DATABASE ? AS projection",
            [h.data_dir.join("projection.db").to_str().expect("db path")],
        )?;
        conn.execute_batch(
            "CREATE TABLE projection.runs (project TEXT, row_json TEXT);
             INSERT INTO projection.runs SELECT id, '{\"desired\":\"live\"}' FROM projection.projects;
             DETACH DATABASE projection;",
        )?;
        Ok(())
    })
    .expect("seed live run");

    for key in [&alias[..], af_id] {
        let (st, list) = http_req(
            port,
            Method::GET,
            &format!("/api/af/compositions?project={key}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{list}");
        assert_eq!(list["project"], af_id);
        assert_eq!(list["activeRunCount"], 1);
        assert_eq!(list["hasLiveRuns"], true);
    }

    let dir = h.repo_dir.join(".agent-flow/compositions");
    fs::create_dir_all(&dir).expect("composition directory");
    fs::write(dir.join("sample.yaml"), "version: 2").expect("custom composition");
    let (st, deleted) = http_req(
        port,
        Method::DELETE,
        &format!("/api/af/compositions/sample?project={alias}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{deleted}");
    let event = db
        .list_events_after(0, 100)
        .expect("read events")
        .into_iter()
        .find(|e| e.event_type == "af.compositions.updated")
        .expect("composition deletion event");
    assert_eq!(event.payload["projectId"], af_id);

    h.write_kit(&["afdesk/1", "afdesk/6"], &["claude"]);
    h.write_af_review_show(&default_show_payload(
        "single",
        json!([{"provider":"claude"}]),
        1,
    ));
    h.clear_af_log();
    let (st, floor) = http_req(
        port,
        Method::POST,
        "/api/af/review/floor",
        Some(json!({"projectId": alias, "floor": "single", "confirm": true})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{floor}");
    assert_eq!(floor["status"]["projectId"], af_id);
    assert!(
        h.read_af_log()
            .contains(&format!("project set {af_id} --review-floor single"))
    );

    h.clear_af_log();
    let (st, started) = http_req(
        port,
        Method::POST,
        "/api/af/start",
        Some(json!({"project": alias, "task": "t1", "provider": "claude"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{started}");
    assert_eq!(started["reviewPreflight"]["supportsReviewConfig"], true);
    assert!(
        h.read_af_log()
            .contains(&format!("review show --json --project {af_id}"))
    );

    let other = h.data_dir.join("other");
    fs::create_dir(&other).expect("other project");
    seed_slug(&db, &other, &alias);
    h.clear_af_log();
    for url in [
        format!("/api/af/compositions?project={alias}"),
        format!("/api/af/review/status?projectId={alias}"),
    ] {
        let (st, body) = http_req(port, Method::GET, &url, None).await;
        assert_eq!(st, StatusCode::CONFLICT, "{body}");
    }
    assert!(
        h.read_af_log()
            .iter()
            .all(|line| !line.starts_with("review "))
    );
}

#[tokio::test]
async fn t_d3_start_preflight_reports_drift_without_mutating_review_set() {
    let h = Q2Harness::start("td3").await;
    let port = h.server.port();

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "path": h.repo_dir.display().to_string(), "name": "Q2Start" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    h.write_kit(&["afdesk/1", "afdesk/6"], &["claude", "codex"]);
    h.write_af_review_show(&default_show_payload(
        "cross_provider",
        json!([
            { "provider": "claude", "model": "claude-sonnet-4-6" },
            { "provider": "codex", "model": "gpt-5.4" }
        ]),
        2,
    ));
    h.seed_projection_project(&pid);
    h.set_codex_logged_in(false);
    h.clear_af_log();

    let (st, started) = http_req(
        port,
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": pid,
            "title": "Preflight Test",
            "task": "t1",
            "provider": "claude"
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "af start failed: {started}; log={:?}",
        h.read_af_log()
    );
    assert_eq!(started["code"], json!(0));
    assert_eq!(
        started["reviewPreflight"]["supportsReviewConfig"],
        json!(true)
    );
    assert_eq!(started["reviewPreflight"]["usableCount"], json!(1));
    assert_eq!(started["reviewPreflight"]["drift"], json!("fewer"));
    assert_eq!(
        started["reviewPreflight"]["declared"]["slots"]
            .as_array()
            .map(Vec::len),
        Some(2)
    );
    assert!(
        h.read_af_log()
            .iter()
            .all(|line| !line.contains("review set")),
        "af start preflight must never auto-rewrite af review set"
    );
}

#[tokio::test]
async fn t_d3_preflight_captured_before_start_and_isolated_from_mid_start_login_change() {
    let h = Q2Harness::start("td3-order").await;
    let port = h.server.port();

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "path": h.repo_dir.display().to_string(), "name": "Q2Order" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    h.write_kit(&["afdesk/1", "afdesk/6"], &["claude", "codex"]);
    h.write_af_review_show(&default_show_payload(
        "cross_provider",
        json!([
            { "provider": "claude", "model": "claude-sonnet-4-6" },
            { "provider": "codex", "model": "gpt-5.4" }
        ]),
        2,
    ));
    h.seed_projection_project(&pid);
    h.set_codex_logged_in(false);
    fs::write(h._root_guard.0.join("af-start-flips-codex"), "1").expect("write flip marker");
    h.clear_af_log();

    let (st, started) = http_req(
        port,
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": pid,
            "title": "Preflight Before Start",
            "task": "t1",
            "provider": "claude"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "af start failed: {started}");
    assert_eq!(started["reviewPreflight"]["usableCount"], json!(1));
    assert_eq!(started["reviewPreflight"]["drift"], json!("fewer"));

    let log = h.read_af_log();
    let review_idx = log
        .iter()
        .position(|line| line.starts_with("review show "))
        .expect("review show logged");
    let start_idx = log
        .iter()
        .position(|line| line.starts_with("start "))
        .expect("start logged");
    assert!(
        review_idx < start_idx,
        "review show must run BEFORE af start: {log:?}"
    );

    let (st, post_status) = http_req(
        port,
        Method::GET,
        &format!("/api/af/review/status?projectId={pid}&refresh=true"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(post_status["usableCount"], json!(2));
}

#[tokio::test]
async fn board_projection_preserves_run_review_fields_into_snapshot() {
    let h = Q2Harness::start("snapshot-review").await;
    let port = h.server.port();

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "path": h.repo_dir.display().to_string(), "name": "Q2Board" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let proj_db_path = h.data_dir.join("projection.db");
    let row_json = json!({
        "run": "run-board-1",
        "project": pid,
        "card_state": "WAITING",
        "review": {
            "floor": "single",
            "required": 1,
            "max_parallel": 2,
            "independence": "single",
            "slots": [
                {
                    "reviewer": "claude",
                    "model_requested": "claude-sonnet-4-6",
                    "model_observed": "claude-sonnet-4-6",
                    "effort": "high",
                    "verdict": "approve",
                    "seq": 1
                },
                {
                    "reviewer": "codex",
                    "model_requested": "gpt-5.4",
                    "model_observed": null,
                    "effort": "medium",
                    "verdict": "unavailable",
                    "seq": 2
                }
            ]
        }
    })
    .to_string();
    let seed_status = std::process::Command::new("python3")
        .args([
            "-c",
            r#"
import sqlite3, sys
db_path, pid, repo_dir, row_json = sys.argv[1:5]
conn = sqlite3.connect(db_path)
conn.execute("CREATE TABLE IF NOT EXISTS projects (id TEXT PRIMARY KEY, path TEXT NOT NULL, kit_json TEXT)")
conn.execute("CREATE TABLE IF NOT EXISTS runs (origin TEXT, project TEXT, run TEXT, card_state TEXT, desired TEXT, row_json TEXT)")
conn.execute("CREATE TABLE IF NOT EXISTS cards (project TEXT, key TEXT, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, exec_args_json TEXT)")
conn.execute("CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT)")
conn.execute("INSERT OR REPLACE INTO projects (id, path, kit_json) VALUES (?, ?, NULL)", (pid, repo_dir))
conn.execute("INSERT INTO runs (origin, project, run, card_state, desired, row_json) VALUES (?, ?, ?, ?, ?, ?)", ("card:board-1", pid, "run-board-1", "WAITING", "live", row_json))
conn.commit()
conn.close()
"#,
            &proj_db_path.display().to_string(),
            &pid,
            &h.repo_dir.display().to_string(),
            &row_json,
        ])
        .status()
        .expect("seed projection.db");
    assert!(
        seed_status.success(),
        "python3 projection.db seed must succeed"
    );

    let (st, snap) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    let runs = snap["af"]["runs"].as_array().expect("af.runs");
    let run = runs
        .iter()
        .find(|r| r["run"] == "run-board-1")
        .expect("run-board-1 in snapshot");
    assert_eq!(run["review"]["floor"], json!("single"));
    assert_eq!(run["review"]["independence"], json!("single"));
    assert_eq!(run["review"]["slots"][0]["reviewer"], json!("claude"));
    assert_eq!(run["review"]["slots"][0]["verdict"], json!("approve"));
    assert_eq!(run["review"]["slots"][1]["reviewer"], json!("codex"));
    assert_eq!(run["review"]["slots"][1]["verdict"], json!("unavailable"));
}

#[test]
fn usability_matrix_blocks_each_missing_gate_and_rejects_agy_none_login() {
    use af_desk_server::features::af_cli::review::{
        ReviewProviderInput, evaluate_provider_usability,
    };

    let all_ok = ReviewProviderInput {
        provider: "claude",
        disabled: false,
        supports_review_config: true,
        has_backend: true,
        pinned: true,
        has_launcher: true,
        credential: "host_session",
        logged_in: Some(true),
        allow_agy_review: false,
    };
    assert_eq!(evaluate_provider_usability(&all_ok), (true, None));
    assert_eq!(
        evaluate_provider_usability(&ReviewProviderInput {
            disabled: true,
            ..all_ok
        }),
        (false, Some("disabled"))
    );
    assert_eq!(
        evaluate_provider_usability(&ReviewProviderInput {
            supports_review_config: false,
            ..all_ok
        }),
        (false, Some("unknown"))
    );
    assert_eq!(
        evaluate_provider_usability(&ReviewProviderInput {
            supports_review_config: false,
            pinned: false,
            ..all_ok
        }),
        (false, Some("not_pinned"))
    );
    assert_eq!(
        evaluate_provider_usability(&ReviewProviderInput {
            pinned: false,
            ..all_ok
        }),
        (false, Some("not_pinned"))
    );
    assert_eq!(
        evaluate_provider_usability(&ReviewProviderInput {
            has_launcher: false,
            ..all_ok
        }),
        (false, Some("no_launcher"))
    );
    assert_eq!(
        evaluate_provider_usability(&ReviewProviderInput {
            has_backend: false,
            ..all_ok
        }),
        (false, Some("no_backend"))
    );
    assert_eq!(
        evaluate_provider_usability(&ReviewProviderInput {
            credential: "none",
            ..all_ok
        }),
        (false, Some("no_credential"))
    );
    assert_eq!(
        evaluate_provider_usability(&ReviewProviderInput {
            logged_in: Some(false),
            ..all_ok
        }),
        (false, Some("logged_out"))
    );
    assert_eq!(
        evaluate_provider_usability(&ReviewProviderInput {
            provider: "agy",
            logged_in: None,
            allow_agy_review: true,
            ..all_ok
        }),
        (false, Some("logged_out"))
    );
}

#[test]
fn format_slot_arg_preserves_positional_model_and_effort() {
    use af_desk_server::features::af_cli::review::{DeclaredReviewSlot, format_slot_arg};

    assert_eq!(
        format_slot_arg(&DeclaredReviewSlot {
            provider: "claude".to_string(),
            model: Some("claude-sonnet-4-6".to_string()),
            effort: Some("high".to_string()),
        }),
        "claude:claude-sonnet-4-6:high"
    );
    assert_eq!(
        format_slot_arg(&DeclaredReviewSlot {
            provider: "codex".to_string(),
            model: None,
            effort: Some("medium".to_string()),
        }),
        "codex::medium"
    );
    assert_eq!(
        format_slot_arg(&DeclaredReviewSlot {
            provider: "codex".to_string(),
            model: Some("gpt-5.4".to_string()),
            effort: None,
        }),
        "codex:gpt-5.4"
    );
    assert_eq!(
        format_slot_arg(&DeclaredReviewSlot {
            provider: "claude".to_string(),
            model: None,
            effort: None,
        }),
        "claude"
    );
}

mod policy_v9_e2e {
    use super::*;

    struct PolicyHarness {
        _root_guard: TempDirGuard,
        repo_dir: PathBuf,
        af_log_path: PathBuf,
        af_show_json_path: PathBuf,
        af_set_stdin_path: PathBuf,
        af_set_exit_path: PathBuf,
        af_set_stderr_path: PathBuf,
        server: RunningServer,
    }

    impl PolicyHarness {
        async fn start(label: &str) -> Self {
            let guard = unique_temp_dir(label);
            let root = guard.0.clone();
            let data_dir = root.join("data");
            let lock_home = root.join("lock");
            let bin_dir = root.join("bin");
            let setup_home = root.join("setup-home");
            let discovery_home = root.join("discovery-home");
            let repo_dir = root.join("repo");
            fs::create_dir_all(&data_dir).expect("data dir");
            fs::create_dir_all(&lock_home).expect("lock home");
            fs::create_dir_all(&bin_dir).expect("bin dir");
            fs::create_dir_all(&setup_home).expect("setup home");
            fs::create_dir_all(&discovery_home).expect("discovery home");
            fs::create_dir_all(repo_dir.join(".git").join("agent-flow").join("kit"))
                .expect("kit dir");

            let af_log_path = root.join("af-invocations.log");
            let af_show_json_path = root.join("af-review-show.json");
            let af_set_stdin_path = root.join("af-review-set-stdin.json");
            let af_set_exit_path = root.join("af-review-set.exit");
            let af_set_stderr_path = root.join("af-review-set.stderr");
            fs::write(&af_set_exit_path, "0").expect("write set exit");
            fs::write(&af_set_stderr_path, "").expect("write set stderr");

            write_executable(
                &bin_dir,
                "claude",
                "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo '2.1.300 (Claude Code)'\n  exit 0\nfi\necho '{\"loggedIn\":true,\"authMethod\":\"oauth\",\"email\":\"reviewer@example.com\"}'\n",
            );
            write_executable(
                &bin_dir,
                "codex",
                "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo 'codex-cli 0.160.0'\n  exit 0\nfi\necho 'Logged in using ChatGPT'\n",
            );
            write_executable(
                &bin_dir,
                "git",
                "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo 'git version 2.45.0'\n  exit 0\nfi\nexit 1\n",
            );

            let state_root = root.join("state-root");
            fs::create_dir_all(&state_root).expect("state root");
            let af_script = format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{log}'\ncmd=\"$1\"\nif [ \"$cmd\" = \"--version\" ]; then\n  echo 'af 2.9.0'\n  exit 0\nfi\nif [ \"$cmd\" = \"capabilities\" ] && [ \"$2\" = \"--json\" ]; then\n  echo '{{\"schema\":1,\"version\":\"2.9.0\",\"capabilities\":{{\"parallel_review\":{{\"supported\":true,\"kit_capability\":\"afdesk/9\"}}}}}}'\n  exit 0\nfi\nif [ \"$cmd\" = \"state-root\" ]; then\n  echo '{{\"resolved\":\"{state_root}\"}}'\n  exit 0\nfi\nif [ \"$cmd\" = \"host\" ] && [ \"$2\" = \"id\" ]; then\n  echo '0190a1b2-c3d4-7e5f-8a9b-0000000000bb'\n  exit 0\nfi\nif [ \"$cmd\" = \"review\" ] && [ \"$2\" = \"show\" ]; then\n  cat '{show_file}'\n  exit 0\nfi\nif [ \"$cmd\" = \"review\" ] && [ \"$2\" = \"set\" ]; then\n  wrote_stdin=0\n  for arg in \"$@\"; do\n    if [ \"$arg\" = \"--policy-stdin\" ]; then\n      cat > '{stdin_file}'\n      wrote_stdin=1\n    fi\n  done\n  read -r rc < '{set_exit}'\n  if [ \"$rc\" != \"0\" ]; then\n    cat '{set_stderr}' >&2\n    exit \"$rc\"\n  fi\n  if [ \"$wrote_stdin\" = \"1\" ] && [ -f '{stdin_file}' ]; then\n    node -e 'const fs=require(\"fs\"); const [showPath, stdinPath]=process.argv.slice(1); const show=JSON.parse(fs.readFileSync(showPath,\"utf8\")); const pol=JSON.parse(fs.readFileSync(stdinPath,\"utf8\")); show.policy=pol; show.revision=pol.revision; fs.writeFileSync(showPath, JSON.stringify(show));' '{show_file}' '{stdin_file}'\n  fi\n  echo '{{\"ok\":true}}'\n  exit 0\nfi\necho '{{}}'\n",
                log = af_log_path.display(),
                state_root = state_root.display(),
                show_file = af_show_json_path.display(),
                stdin_file = af_set_stdin_path.display(),
                set_exit = af_set_exit_path.display(),
                set_stderr = af_set_stderr_path.display(),
            );
            let af_bin = write_executable(&bin_dir, "af", &af_script);
            fs::write(
                data_dir.join("tools.lock.json"),
                json!({ "schema": 1, "af": { "path": af_bin.display().to_string() } }).to_string(),
            )
            .expect("write tools.lock.json");

            let config = Config {
                host: "127.0.0.1".to_string(),
                port: 0,
                token: TEST_TOKEN.to_string(),
                version: "0.7.10-policy".to_string(),
                host_mode: HostMode::Normal,
                attach_port: None,
                headless_host: true,
                enable_ssh_attach: false,
                instance_id: "inst-policy".to_string(),
                legacy_upstream: None,
                shadow_log: None,
                allowed_origins: Vec::new(),
                resume_cmd: None,
                lock_home,
                data_dir: Some(data_dir.clone()),
                web_dir: None,
                migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            };
            let server =
                spawn_server_with_isolated_discovery(config, discovery_home, bin_dir.clone(), true)
                    .await
                    .expect("spawn server");
            server.set_test_setup_probe_env(
                Some(SetupProbeEnv::for_isolated_path(
                    bin_dir,
                    setup_home,
                    Duration::from_secs(2),
                )),
                Some(Duration::from_secs(60)),
            );

            Self {
                _root_guard: guard,
                repo_dir,
                af_log_path,
                af_show_json_path,
                af_set_stdin_path,
                af_set_exit_path,
                af_set_stderr_path,
                server,
            }
        }

        fn write_kit(&self, capabilities: &[&str], pinned: &[&str]) {
            fs::write(
                self.repo_dir
                    .join(".git")
                    .join("agent-flow")
                    .join("kit")
                    .join("kit.json"),
                json!({
                    "version": "2.9.0",
                    "capabilities": capabilities,
                    "pinned_providers": pinned,
                })
                .to_string(),
            )
            .expect("write kit.json");
        }

        fn write_show(&self, payload: &Value) {
            fs::write(
                &self.af_show_json_path,
                serde_json::to_string(payload).expect("encode show"),
            )
            .expect("write show");
        }

        fn set_af_write_refusal(&self, exit_code: i32, stderr: &str) {
            fs::write(&self.af_set_exit_path, exit_code.to_string()).expect("write exit");
            fs::write(&self.af_set_stderr_path, stderr).expect("write stderr");
        }

        fn clear_af_log(&self) {
            let _ = fs::remove_file(&self.af_log_path);
            let _ = fs::remove_file(&self.af_set_stdin_path);
        }

        fn read_af_log(&self) -> Vec<String> {
            fs::read_to_string(&self.af_log_path)
                .unwrap_or_default()
                .lines()
                .map(ToString::to_string)
                .collect()
        }

        fn read_stdin_policy(&self) -> Value {
            let raw = fs::read_to_string(&self.af_set_stdin_path).expect("read stdin policy");
            serde_json::from_str(&raw).expect("parse stdin policy")
        }
    }

    fn afdesk9_show_payload(policy: Value) -> Value {
        json!({
            "units": [
                {
                    "provider": "claude",
                    "pinned": true,
                    "version": "2.1.300",
                    "launcher": "/usr/local/bin/claude",
                    "credential": "host_session",
                    "accounts": ["acc-c1", "acc-c2"],
                    "models": [
                        { "id": "claude-opus-5-5", "efforts": ["low", "medium", "high"] }
                    ]
                },
                {
                    "provider": "codex",
                    "pinned": true,
                    "version": "0.160.0",
                    "launcher": "/usr/local/bin/codex",
                    "credential": "seeded_login",
                    "accounts": ["acc-x1"],
                    "models": [
                        { "id": "gpt-6-3-astra", "efforts": ["medium", "high"] }
                    ]
                }
            ],
            "backend": "sandbox",
            "floor": "cross_provider",
            "required": 2,
            "profile": "default",
            "revision": "rev-1",
            "policy": policy
        })
    }

    #[tokio::test]
    async fn afdesk9_policy_reads_and_writes_via_policy_stdin_without_duplicate_judgments() {
        let h = PolicyHarness::start("afdesk9-roundtrip").await;
        let port = h.server.port();

        let (st, created) = http_req(
            port,
            Method::POST,
            "/api/projects",
            Some(json!({ "path": h.repo_dir.display().to_string(), "name": "Policy956" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let pid = created["project"]["id"]
            .as_str()
            .expect("project id")
            .to_string();

        h.write_kit(
            &["afdesk/1", "afdesk/6", "afdesk/8", "afdesk/9"],
            &["claude", "codex"],
        );
        h.write_show(&afdesk9_show_payload(json!({
            "revision": "rev-1",
            "parallel": true,
            "max_rounds": 3,
            "slots": [
                {
                    "id": "slot-claude-1",
                    "primary": {
                        "provider": "claude",
                        "account_id": "acc-c1",
                        "model": "claude-opus-5-5",
                        "effort": "high"
                    },
                    "backups": []
                }
            ]
        })));

        let (st, status) = http_req(
            port,
            Method::GET,
            &format!("/api/af/review/status?projectId={pid}&refresh=1"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(status["supportsPolicyConfig"], json!(true));
        assert_eq!(status["revision"], json!("rev-1"));
        assert_eq!(status["effectiveMaxParallel"], json!(1));
        assert_eq!(status["independentProviderCount"], json!(1));
        assert_eq!(status["minRoundsCap"], json!(1));
        assert_eq!(status["maxRoundsCap"], json!(3));
        assert_eq!(status["stackConflict"], json!(false));

        h.clear_af_log();
        let (st, updated) = http_req(
            port,
            Method::PUT,
            "/api/af/review/config",
            Some(json!({
                "projectId": pid,
                "revision": "rev-1",
                "parallel": true,
                "maxRounds": 2,
                "slots": [
                    {
                        "id": "slot-claude-a",
                        "primary": {
                            "provider": "claude",
                            "accountId": "acc-c1",
                            "model": "claude-opus-5-5",
                            "effort": "high"
                        },
                        "backups": [
                            {
                                "provider": "codex",
                                "accountId": "acc-x1",
                                "model": "gpt-6-3-astra",
                                "effort": "high"
                            }
                        ]
                    },
                    {
                        "id": "slot-claude-b",
                        "primary": {
                            "provider": "claude",
                            "accountId": "acc-c2",
                            "model": "claude-opus-5-5",
                            "effort": "high"
                        },
                        "backups": []
                    }
                ]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "unexpected failure: {updated}");
        assert_eq!(updated["ok"], json!(true));

        let log = h.read_af_log();
        assert!(
            log.iter()
                .any(|line| line == &format!("review set --project {pid} --policy-stdin")),
            "expected --policy-stdin invocation: {log:?}"
        );
        let stdin_policy = h.read_stdin_policy();
        assert_eq!(stdin_policy["revision"], json!("rev-1"));
        assert_eq!(stdin_policy["parallel"], json!(true));
        assert_eq!(stdin_policy["max_rounds"], json!(2));
        assert_eq!(
            stdin_policy["slots"][0]["primary"]["account_id"],
            json!("acc-c1")
        );
        assert_eq!(
            stdin_policy["slots"][1]["primary"]["account_id"],
            json!("acc-c2")
        );
        assert_eq!(
            stdin_policy["slots"][0]["backups"][0]["provider"],
            json!("codex")
        );
        assert!(
            !h.repo_dir.join(".agent-flow").join("profiles").exists(),
            "server must never write .local.yaml directly"
        );

        let (st, snap) = http_req(port, Method::GET, "/api/snapshot", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            snap["capabilities"]["items"]["af.parallel_review"],
            json!({"state": "unavailable", "reason": "disabled"})
        );
    }

    #[tokio::test]
    async fn afdesk9_validation_errors_and_af_conflict_codes_match_contract() {
        let h = PolicyHarness::start("afdesk9-errors").await;
        let port = h.server.port();

        let (st, created) = http_req(
            port,
            Method::POST,
            "/api/projects",
            Some(json!({ "path": h.repo_dir.display().to_string(), "name": "PolicyErr" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let pid = created["project"]["id"]
            .as_str()
            .expect("project id")
            .to_string();

        h.write_kit(&["afdesk/1", "afdesk/6", "afdesk/9"], &["claude", "codex"]);
        h.write_show(&afdesk9_show_payload(json!({
            "revision": "rev-3",
            "parallel": false,
            "max_rounds": 3,
            "slots": [
                {
                    "id": "slot-1",
                    "primary": {
                        "provider": "claude",
                        "account_id": "acc-c1",
                        "model": "claude-opus-5-5",
                        "effort": "high"
                    },
                    "backups": []
                }
            ]
        })));
        let (st, _) = http_req(
            port,
            Method::GET,
            &format!("/api/af/review/status?projectId={pid}&refresh=1"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        h.clear_af_log();
        let cases = [
            (
                json!({
                    "projectId": pid,
                    "revision": "rev-3",
                    "parallel": false,
                    "maxRounds": 4,
                    "slots": [{
                        "id": "s1",
                        "primary": { "provider": "claude", "accountId": "acc-c1", "model": "claude-opus-5-5", "effort": "high" },
                        "backups": []
                    }]
                }),
                StatusCode::BAD_REQUEST,
                "invalid_max_rounds",
            ),
            (
                json!({
                    "projectId": pid,
                    "revision": "rev-3",
                    "parallel": false,
                    "maxRounds": 2,
                    "slots": []
                }),
                StatusCode::BAD_REQUEST,
                "empty_slots",
            ),
            (
                json!({
                    "projectId": pid,
                    "revision": "rev-3",
                    "parallel": true,
                    "maxRounds": 2,
                    "slots": [
                        {
                            "id": "dup",
                            "primary": { "provider": "claude", "accountId": "acc-c1", "model": "claude-opus-5-5", "effort": "high" },
                            "backups": []
                        },
                        {
                            "id": "dup",
                            "primary": { "provider": "codex", "accountId": "acc-x1", "model": "gpt-6-3-astra", "effort": "high" },
                            "backups": []
                        }
                    ]
                }),
                StatusCode::BAD_REQUEST,
                "duplicate_slot_id",
            ),
            (
                json!({
                    "projectId": pid,
                    "revision": "rev-3",
                    "parallel": true,
                    "maxRounds": 2,
                    "slots": [
                        {
                            "id": "s1",
                            "primary": { "provider": "claude", "accountId": "acc-c1", "model": "claude-opus-5-5", "effort": "high" },
                            "backups": []
                        },
                        {
                            "id": "s2",
                            "primary": { "provider": "claude", "accountId": "acc-c1", "model": "claude-opus-5-5", "effort": "high" },
                            "backups": []
                        }
                    ]
                }),
                StatusCode::BAD_REQUEST,
                "duplicate_primary_candidate",
            ),
            (
                json!({
                    "projectId": pid,
                    "revision": "rev-3",
                    "parallel": false,
                    "maxRounds": 2,
                    "slots": [{
                        "id": "s1",
                        "primary": { "provider": "claude", "accountId": "acc-c1", "model": "claude-opus-5-5", "effort": "high" },
                        "backups": [{ "provider": "claude", "accountId": "acc-c1", "model": "claude-opus-5-5", "effort": "high" }]
                    }]
                }),
                StatusCode::BAD_REQUEST,
                "duplicate_slot_candidate",
            ),
            (
                json!({
                    "projectId": pid,
                    "revision": "rev-3",
                    "parallel": false,
                    "maxRounds": 2,
                    "slots": [{
                        "id": "s1",
                        "primary": { "provider": "claude", "accountId": "acc-not-owned", "model": "claude-opus-5-5", "effort": "high" },
                        "backups": []
                    }]
                }),
                StatusCode::FORBIDDEN,
                "unauthorized_account",
            ),
            (
                json!({
                    "projectId": pid,
                    "revision": "rev-3",
                    "parallel": false,
                    "maxRounds": 2,
                    "slots": [{
                        "id": "s1",
                        "primary": { "provider": "claude", "accountId": "acc-c1", "model": "unsupported-model", "effort": "high" },
                        "backups": []
                    }]
                }),
                StatusCode::UNPROCESSABLE_ENTITY,
                "unsupported_combination",
            ),
            (
                json!({
                    "projectId": pid,
                    "revision": "rev-3",
                    "parallel": false,
                    "maxRounds": 2,
                    "slots": [{
                        "id": "s1",
                        "primary": { "provider": "codex", "accountId": "acc-x1", "model": "gpt-6-3-astra", "effort": "low" },
                        "backups": []
                    }]
                }),
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_effort",
            ),
            (
                json!({
                    "projectId": pid,
                    "slots": [{ "provider": "claude" }],
                    "maxParallel": 1
                }),
                StatusCode::CONFLICT,
                "review_policy_required",
            ),
        ];

        for (payload, expected_status, expected_code) in cases {
            let (st, resp) =
                http_req(port, Method::PUT, "/api/af/review/config", Some(payload)).await;
            assert_eq!(st, expected_status, "code={expected_code} resp={resp}");
            assert_eq!(resp["error"]["code"], json!(expected_code));
        }
        assert!(
            h.read_af_log()
                .iter()
                .all(|line| !line.starts_with("review set")),
            "invalid payloads must be rejected before invoking af review set"
        );

        let valid_payload = json!({
            "projectId": pid,
            "revision": "rev-3",
            "parallel": false,
            "maxRounds": 2,
            "slots": [{
                "id": "s1",
                "primary": { "provider": "claude", "accountId": "acc-c1", "model": "claude-opus-5-5", "effort": "high" },
                "backups": []
            }]
        });
        for (stderr_line, expected_code) in [
            (
                "af: review_revision_conflict: stale revision rev-3\n",
                "review_revision_conflict",
            ),
            (
                "af: stack_conflict: stacks disagree on policy\n",
                "stack_conflict",
            ),
            (
                "af: review_policy_required: extended policy active\n",
                "review_policy_required",
            ),
        ] {
            h.set_af_write_refusal(2, stderr_line);
            let (st, resp) = http_req(
                port,
                Method::PUT,
                "/api/af/review/config",
                Some(valid_payload.clone()),
            )
            .await;
            assert_eq!(st, StatusCode::CONFLICT, "resp={resp}");
            assert_eq!(resp["error"]["code"], json!(expected_code));
        }
    }

    #[tokio::test]
    async fn old_kit_without_afdesk9_rejects_extended_policy_without_false_save() {
        let h = PolicyHarness::start("old-kit-956").await;
        let port = h.server.port();

        let (st, created) = http_req(
            port,
            Method::POST,
            "/api/projects",
            Some(json!({ "path": h.repo_dir.display().to_string(), "name": "OldKit956" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let pid = created["project"]["id"]
            .as_str()
            .expect("project id")
            .to_string();

        h.write_kit(&["afdesk/1", "afdesk/6"], &["claude", "codex"]);
        h.write_show(&json!({
            "units": [
                { "provider": "claude", "pinned": true, "launcher": "/usr/local/bin/claude", "credential": "host_session" }
            ],
            "backend": "sandbox",
            "floor": "cross_provider",
            "required": 2,
            "profile": "default",
            "declared": { "slots": [{ "provider": "claude" }], "max_parallel": 1 }
        }));

        let (st, status) = http_req(
            port,
            Method::GET,
            &format!("/api/af/review/status?projectId={pid}&refresh=1"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(status["supportsReviewConfig"], json!(true));
        assert_eq!(status["supportsPolicyConfig"], json!(false));
        assert_eq!(status["policy"], Value::Null);
        let status_log = h.read_af_log();
        assert!(
            status_log
                .iter()
                .any(|line| line.starts_with("review show")),
            "the fake af must record review calls: {status_log:?}"
        );

        h.clear_af_log();
        let (st, resp) = http_req(
            port,
            Method::PUT,
            "/api/af/review/config",
            Some(json!({
                "projectId": pid,
                "revision": "rev-1",
                "parallel": true,
                "maxRounds": 2,
                "slots": [{
                    "id": "s1",
                    "primary": { "provider": "claude", "accountId": "default" },
                    "backups": []
                }]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(resp["error"]["code"], json!("kit_too_old"));
        let af_log = h.read_af_log();
        assert!(
            af_log
                .iter()
                .all(|line| !line.starts_with("review set") && !line.starts_with("project set")),
            "must not invoke af review set on old kit lacking afdesk/9: {af_log:?}"
        );
        assert!(
            !h.af_set_stdin_path.exists(),
            "must not hand a policy to af on old kit lacking afdesk/9: {af_log:?}"
        );
    }

    #[tokio::test]
    async fn r1_regression_revision_merge_flat_show_account_parity_and_caps() {
        let h = PolicyHarness::start("r1-regressions").await;
        let port = h.server.port();

        let (st, created) = http_req(
            port,
            Method::POST,
            "/api/projects",
            Some(json!({ "path": h.repo_dir.display().to_string(), "name": "R1Reg" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let pid = created["project"]["id"]
            .as_str()
            .expect("project id")
            .to_string();

        for (id, label, profile_dir) in [
            ("acc-c1", "Claude Authorized", "profiles/claude-auth"),
            ("acc-c2", "Claude Unauthorized", "profiles/claude-unauth"),
        ] {
            let (st_acc, _) = http_req(
                port,
                Method::POST,
                "/api/provider-accounts",
                Some(json!({
                    "id": id,
                    "providerKind": "claude",
                    "label": label,
                    "authMode": "subscription_cli",
                    "profileDir": profile_dir,
                    "enabled": true
                })),
            )
            .await;
            assert!(st_acc.is_success());
        }

        h.write_kit(&["afdesk/1", "afdesk/6", "afdesk/9"], &["claude", "codex"]);
        h.write_show(&json!({
            "units": [
                {
                    "provider": "claude",
                    "pinned": true,
                    "version": "2.1.300",
                    "launcher": "/usr/local/bin/claude",
                    "credential": "host_session",
                    "accounts": ["acc-c1"],
                    "models": [
                        { "id": "claude-opus-5-5", "efforts": ["low", "medium", "high"] }
                    ]
                },
                {
                    "provider": "codex",
                    "pinned": true,
                    "version": "0.160.0",
                    "launcher": "/usr/local/bin/codex",
                    "credential": "none",
                    "models": []
                }
            ],
            "backend": "sandbox",
            "floor": "cross_provider",
            "required": 2,
            "profile": "default",
            "runner_max_parallel": 4,
            "revision": "rev-flat-9",
            "parallel": true,
            "max_rounds": 2,
            "slots": [
                {
                    "id": "slot-1",
                    "primary": { "provider": "claude", "account_id": "acc-c1", "model": "claude-opus-5-5", "effort": "high" },
                    "backups": []
                },
                {
                    "id": "slot-2",
                    "primary": { "provider": "claude", "account_id": "acc-c1", "model": "claude-opus-5-5", "effort": "medium" },
                    "backups": []
                },
                {
                    "id": "slot-3",
                    "primary": { "provider": "claude", "account_id": "acc-c1", "model": "claude-opus-5-5", "effort": "low" },
                    "backups": []
                },
                {
                    "id": "slot-4",
                    "primary": { "provider": "claude", "account_id": "acc-c1" },
                    "backups": []
                }
            ]
        }));

        let (st, status) = http_req(
            port,
            Method::GET,
            &format!("/api/af/review/status?projectId={pid}&refresh=1"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(status["revision"], json!("rev-flat-9"));
        assert_eq!(status["hasExtendedPolicy"], json!(true));
        assert_eq!(status["policyParseError"], Value::Null);
        assert_eq!(status["legacyMaxSlotCap"], json!(2));
        assert_eq!(status["runnerMaxParallelCap"], json!(4));
        assert_eq!(status["maxParallelCap"], json!(4));
        assert_eq!(status["effectiveMaxParallel"], json!(4));

        let claude_unit = status["units"]
            .as_array()
            .expect("units")
            .iter()
            .find(|u| u["provider"] == "claude")
            .expect("claude unit");
        assert_eq!(claude_unit["accountCount"], json!(1));
        assert_eq!(claude_unit["accountIds"], json!(["acc-c1"]));
        assert_eq!(claude_unit["accountLabels"], json!(["Claude Authorized"]));

        h.clear_af_log();
        let mut modified_policy = status["policy"].clone();
        modified_policy.as_object_mut().unwrap().remove("revision");
        modified_policy["max_rounds"] = json!(1);
        let (st, ok_roundtrip) = http_req(
            port,
            Method::PUT,
            "/api/af/review/config",
            Some(json!({
                "projectId": pid,
                "revision": status["revision"],
                "policy": modified_policy
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "roundtrip failed: {ok_roundtrip}");
        let written = h.read_stdin_policy();
        assert_eq!(written["revision"], json!("rev-flat-9"));
        assert_eq!(written["max_rounds"], json!(1));

        h.clear_af_log();
        let (st, rev_conflict) = http_req(
            port,
            Method::PUT,
            "/api/af/review/config",
            Some(json!({
                "projectId": pid,
                "revision": "rev-flat-9",
                "policy": {
                    "revision": "rev-other",
                    "parallel": false,
                    "max_rounds": 2,
                    "slots": [{
                        "id": "slot-1",
                        "primary": { "provider": "claude", "account_id": "acc-c1", "model": "claude-opus-5-5", "effort": "high" },
                        "backups": []
                    }]
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(
            rev_conflict["error"]["code"],
            json!("review_revision_conflict")
        );

        let (st, rev_precedence) = http_req(
            port,
            Method::PUT,
            "/api/af/review/config",
            Some(json!({
                "projectId": pid,
                "revision": "   ",
                "parallel": false,
                "maxRounds": 4,
                "slots": []
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(rev_precedence["error"]["code"], json!("invalid_revision"));

        let (st, unauth_db_acc) = http_req(
            port,
            Method::PUT,
            "/api/af/review/config",
            Some(json!({
                "projectId": pid,
                "revision": "rev-flat-9",
                "parallel": false,
                "maxRounds": 2,
                "slots": [{
                    "id": "slot-1",
                    "primary": { "provider": "claude", "accountId": "acc-c2", "model": "claude-opus-5-5", "effort": "high" },
                    "backups": []
                }]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        assert_eq!(
            unauth_db_acc["error"]["code"],
            json!("unauthorized_account")
        );

        let (st, unusable_no_acct) = http_req(
            port,
            Method::PUT,
            "/api/af/review/config",
            Some(json!({
                "projectId": pid,
                "revision": "rev-flat-9",
                "parallel": false,
                "maxRounds": 2,
                "slots": [{
                    "id": "slot-codex",
                    "primary": { "provider": "codex", "accountId": "default", "model": "gpt-6-3-astra", "effort": "high" },
                    "backups": []
                }]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(
            unusable_no_acct["error"]["code"],
            json!("provider_unusable")
        );
        assert_eq!(unusable_no_acct["error"]["reason"], json!("no_credential"));

        h.write_show(&json!({
            "units": [
                { "provider": "claude", "pinned": true, "launcher": "/usr/local/bin/claude", "credential": "host_session" }
            ],
            "backend": "sandbox",
            "floor": "cross_provider",
            "required": 2,
            "revision": "rev-corrupt",
            "parallel": true,
            "max_rounds": 2,
            "slots": [
                { "id": "slot-1", "primary": { "provider": "claude", "unknown_field": true }, "backups": [] }
            ]
        }));
        let (st, corrupt_status) = http_req(
            port,
            Method::GET,
            &format!("/api/af/review/status?projectId={pid}&refresh=1"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(corrupt_status["hasExtendedPolicy"], json!(true));
        assert_eq!(corrupt_status["policy"], Value::Null);
        assert!(corrupt_status["policyParseError"].is_string());

        let (st, blocked_legacy) = http_req(
            port,
            Method::PUT,
            "/api/af/review/config",
            Some(json!({
                "projectId": pid,
                "slots": [{ "provider": "claude" }],
                "maxParallel": 1
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(
            blocked_legacy["error"]["code"],
            json!("review_policy_required")
        );

        h.write_kit(&["afdesk/1", "afdesk/9"], &["claude"]);
        let (st, v9_only_legacy) = http_req(
            port,
            Method::PUT,
            "/api/af/review/config",
            Some(json!({
                "projectId": pid,
                "slots": [{ "provider": "claude" }],
                "maxParallel": 1
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(
            v9_only_legacy["error"]["code"],
            json!("review_policy_required")
        );

        h.write_kit(&["afdesk/1", "afdesk/5"], &["claude"]);
        let (st, pre6_legacy) = http_req(
            port,
            Method::PUT,
            "/api/af/review/config",
            Some(json!({
                "projectId": pid,
                "slots": [{ "provider": "claude" }],
                "maxParallel": 1
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(pre6_legacy["error"]["code"], json!("kit_too_old"));

        assert!(
            h.read_af_log()
                .iter()
                .all(|line| !line.starts_with("review set")),
            "no af review set writes allowed across all rejected cases: {:?}",
            h.read_af_log()
        );
    }

    #[tokio::test]
    async fn r2_regression_missing_slots_invalid_and_account_display_parity() {
        let h = PolicyHarness::start("r2-regressions").await;
        let port = h.server.port();

        let (st, created) = http_req(
            port,
            Method::POST,
            "/api/projects",
            Some(json!({
                "name": "review-policy-r2-reg",
                "path": h.repo_dir.to_string_lossy()
            })),
        )
        .await;
        assert!(st.is_success(), "create project failed: {st} {created}");
        let pid = created["project"]["id"]
            .as_str()
            .expect("project id")
            .to_string();

        h.write_kit(&["afdesk/1", "afdesk/6", "afdesk/9"], &["claude", "codex"]);

        h.write_show(&json!({"revision": "rev-before-setup"}));
        let (st, unconfigured) = http_req(
            port,
            Method::GET,
            &format!("/api/af/review/status?projectId={pid}&refresh=1"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(unconfigured["revision"], json!("rev-before-setup"));
        assert_eq!(unconfigured["hasExtendedPolicy"], json!(false));
        assert_eq!(unconfigured["policyParseError"], Value::Null);

        h.write_show(&json!({
            "units": [
                {
                    "provider": "claude",
                    "pinned": true,
                    "launcher": "/usr/local/bin/claude",
                    "credential": "host_session"
                },
                {
                    "provider": "codex",
                    "pinned": true,
                    "launcher": "/usr/local/bin/codex",
                    "credential": "seeded_login"
                }
            ],
            "backend": "sandbox",
            "floor": "cross_provider",
            "required": 2,
            "profile": "default",
            "declared": { "slots": [{ "provider": "claude" }], "max_parallel": 1 }
        }));

        let (st, legacy_status) = http_req(
            port,
            Method::GET,
            &format!("/api/af/review/status?projectId={pid}&refresh=1"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(legacy_status["hasExtendedPolicy"], json!(false));
        assert_eq!(legacy_status["policyParseError"], Value::Null);
        assert!(legacy_status.get("policyError").is_none());

        let claude_omitted = legacy_status["units"]
            .as_array()
            .expect("units")
            .iter()
            .find(|u| u["provider"] == "claude")
            .expect("claude");
        assert_eq!(claude_omitted["usable"], json!(true));
        assert_eq!(claude_omitted["accountCount"], json!(1));
        assert_eq!(claude_omitted["accountIds"], json!(["default"]));

        h.clear_af_log();
        let (st, legacy_ok) = http_req(
            port,
            Method::PUT,
            "/api/af/review/config",
            Some(json!({
                "projectId": pid,
                "slots": [{ "provider": "claude" }],
                "maxParallel": 1
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "legacy write on absent policy: {legacy_ok}"
        );
        assert!(
            h.read_af_log()
                .iter()
                .any(|line| line.starts_with("review set")),
            "expected legacy af review set write when policy is absent"
        );

        h.clear_af_log();
        let (st, omitted_default_ok) = http_req(
            port,
            Method::PUT,
            "/api/af/review/config",
            Some(json!({
                "projectId": pid,
                "parallel": false,
                "maxRounds": 2,
                "slots": [{
                    "id": "slot-claude-default",
                    "primary": { "provider": "claude", "accountId": "default" },
                    "backups": []
                }]
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "usable provider with omitted accounts and 0 DB accounts allows displayed default: {omitted_default_ok}"
        );

        h.clear_af_log();
        let (st, omitted_other_denied) = http_req(
            port,
            Method::PUT,
            "/api/af/review/config",
            Some(json!({
                "projectId": pid,
                "parallel": false,
                "maxRounds": 2,
                "slots": [{
                    "id": "slot-claude-other",
                    "primary": { "provider": "claude", "accountId": "acc-unauth" },
                    "backups": []
                }]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        assert_eq!(
            omitted_other_denied["error"]["code"],
            json!("unauthorized_account")
        );
        assert!(
            h.read_af_log()
                .iter()
                .all(|line| !line.starts_with("review set")),
            "unauthorized account must not invoke af review set"
        );

        h.write_show(&json!({
            "units": [
                {
                    "provider": "claude",
                    "pinned": true,
                    "launcher": "/usr/local/bin/claude",
                    "credential": "host_session",
                    "accounts": []
                }
            ],
            "backend": "sandbox",
            "floor": "cross_provider",
            "required": 2,
            "revision": "rev-1",
            "parallel": true,
            "max_rounds": 2
        }));

        let (st, broken_status) = http_req(
            port,
            Method::GET,
            &format!("/api/af/review/status?projectId={pid}&refresh=1"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(broken_status["hasExtendedPolicy"], json!(true));
        assert_eq!(broken_status["policy"], Value::Null);
        assert!(broken_status["policyParseError"].is_string());
        assert!(broken_status.get("policyError").is_none());

        let claude_explicit_empty = broken_status["units"]
            .as_array()
            .expect("units")
            .iter()
            .find(|u| u["provider"] == "claude")
            .expect("claude");
        assert_eq!(claude_explicit_empty["usable"], json!(true));
        assert_eq!(claude_explicit_empty["accountCount"], json!(0));
        assert_eq!(claude_explicit_empty["accountIds"], json!([]));

        h.clear_af_log();
        let (st, blocked_legacy_missing_slots) = http_req(
            port,
            Method::PUT,
            "/api/af/review/config",
            Some(json!({
                "projectId": pid,
                "slots": [{ "provider": "claude" }],
                "maxParallel": 1
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(
            blocked_legacy_missing_slots["error"]["code"],
            json!("review_policy_required")
        );

        let (st, explicit_empty_default_denied) = http_req(
            port,
            Method::PUT,
            "/api/af/review/config",
            Some(json!({
                "projectId": pid,
                "revision": "rev-1",
                "parallel": false,
                "maxRounds": 2,
                "slots": [{
                    "id": "slot-claude-empty",
                    "primary": { "provider": "claude", "accountId": "default" },
                    "backups": []
                }]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        assert_eq!(
            explicit_empty_default_denied["error"]["code"],
            json!("unauthorized_account")
        );
        assert!(
            h.read_af_log()
                .iter()
                .all(|line| !line.starts_with("review set")),
            "missing-slots legacy overwrite and explicit empty accounts default save must perform 0 writes: {:?}",
            h.read_af_log()
        );
    }
}
