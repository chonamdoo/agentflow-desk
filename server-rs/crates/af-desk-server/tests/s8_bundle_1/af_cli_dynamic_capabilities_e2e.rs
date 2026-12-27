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

const TEST_TOKEN: &str = "af-cli-dyn-caps-token-0123456789abcdef0123456789ab";
static SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn unique_temp_dir(label: &str) -> TempDirGuard {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-cli-dyn-caps-{label}-{}-{seq}-{nanos}",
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

struct DynHarness {
    _guard: TempDirGuard,
    root: PathBuf,
    bin_dir: PathBuf,
    repo_dir: PathBuf,
    state_root: PathBuf,
    af_bin: PathBuf,
    af_log_path: PathBuf,
    show_json_path: PathBuf,
    stdin_path: PathBuf,
    server: RunningServer,
}

impl DynHarness {
    async fn start(label: &str, af_script_body: &str) -> Self {
        let guard = unique_temp_dir(label);
        let root = guard.0.clone();
        let data_dir = root.join("data");
        let lock_home = root.join("lock");
        let bin_dir = root.join("bin");
        let setup_home = root.join("setup-home");
        let discovery_home = root.join("discovery-home");
        let repo_dir = root.join("repo");
        let state_root = root.join("state-root");
        for dir in [
            &data_dir,
            &lock_home,
            &bin_dir,
            &setup_home,
            &discovery_home,
            &state_root,
        ] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        fs::create_dir_all(repo_dir.join(".git").join("agent-flow").join("kit")).expect("kit dir");

        let claude_bin = write_executable(
            &bin_dir,
            "claude",
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo '2.1.300 (Claude Code)'\n  exit 0\nfi\necho '{\"loggedIn\":true,\"authMethod\":\"oauth\",\"email\":\"dev@example.com\"}'\n",
        );
        let claude_meta = fs::metadata(&claude_bin).expect("claude meta");
        let claude_mtime = claude_meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let model_cache = json!({
            "version": 2,
            "providers": {
                "claude": {
                    "provider": "claude",
                    "fingerprint": {
                        "binaryPath": claude_bin.display().to_string(),
                        "fileSizeBytes": claude_meta.len(),
                        "mtimeUnixSecs": claude_mtime
                    },
                    "status": "live",
                    "fetchedAt": "2026-12-12T00:00:00Z",
                    "models": [
                        { "id": "claude-opus-5-5", "resolvedId": "claude-opus-5-5", "displayName": "Opus" },
                        { "id": "claude-sonnet-4-6", "resolvedId": "claude-sonnet-4-6", "displayName": "Sonnet" }
                    ]
                }
            }
        });
        fs::write(
            data_dir.join("provider-models-cache.json"),
            serde_json::to_vec(&model_cache).expect("encode model cache"),
        )
        .expect("write provider-models-cache.json");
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

        let af_log_path = root.join("af-calls.log");
        let show_json_path = root.join("review-show.json");
        let stdin_path = root.join("review-stdin.json");
        fs::write(&show_json_path, "{}").expect("write show");
        let rendered = af_script_body
            .replace("{LOG}", &af_log_path.display().to_string())
            .replace("{STATE_ROOT}", &state_root.display().to_string())
            .replace("{SHOW}", &show_json_path.display().to_string())
            .replace("{STDIN}", &stdin_path.display().to_string());
        let af_bin = write_executable(&bin_dir, "af", &rendered);
        fs::write(
            data_dir.join("tools.lock.json"),
            json!({ "schema": 1, "af": { "path": af_bin.display().to_string() } }).to_string(),
        )
        .expect("write tools.lock.json");

        let config = Config {
            host: "127.0.0.1".to_string(),
            port: 0,
            token: TEST_TOKEN.to_string(),
            version: "0.7.10-dyn".to_string(),
            host_mode: HostMode::Normal,
            attach_port: None,
            headless_host: true,
            enable_ssh_attach: false,
            instance_id: "inst-dyn".to_string(),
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
                bin_dir.clone(),
                setup_home,
                Duration::from_secs(2),
            )),
            Some(Duration::from_secs(60)),
        );
        Self {
            _guard: guard,
            root,
            bin_dir,
            repo_dir,
            state_root,
            af_bin,
            af_log_path,
            show_json_path,
            stdin_path,
            server,
        }
    }

    fn replace_af(&self, af_script_body: &str) {
        let rendered = af_script_body
            .replace("{LOG}", &self.af_log_path.display().to_string())
            .replace("{STATE_ROOT}", &self.state_root.display().to_string())
            .replace("{SHOW}", &self.show_json_path.display().to_string())
            .replace("{STDIN}", &self.stdin_path.display().to_string());
        let tmp = self.bin_dir.join("af.new");
        fs::write(&tmp, rendered).expect("write replacement af");
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755)).expect("chmod replacement af");
        fs::rename(&tmp, &self.af_bin).expect("rename replacement af");
    }

    fn clear_log(&self) {
        let _ = fs::remove_file(&self.af_log_path);
        let _ = fs::remove_file(&self.stdin_path);
    }

    fn read_log(&self) -> Vec<String> {
        fs::read_to_string(&self.af_log_path)
            .unwrap_or_default()
            .lines()
            .map(ToString::to_string)
            .collect()
    }

    fn start_call_count(&self) -> usize {
        self.read_log()
            .iter()
            .filter(|line| line.starts_with("start ") && !line.contains("--help"))
            .count()
    }

    fn review_set_count(&self) -> usize {
        self.read_log()
            .iter()
            .filter(|line| line.starts_with("review set") && !line.contains("--help"))
            .count()
    }

    fn capability_probe_count(&self) -> usize {
        self.read_log()
            .iter()
            .filter(|line| line == &"capabilities --json")
            .count()
    }

    fn write_kit(&self, repo: &Path, capabilities: &[&str]) {
        let kit_dir = repo.join(".git").join("agent-flow").join("kit");
        fs::create_dir_all(&kit_dir).expect("mkdir kit");
        fs::write(
            kit_dir.join("kit.json"),
            json!({
                "kit": {
                    "version": "2.9.0",
                    "capabilities": capabilities,
                    "providers": ["claude", "codex"]
                }
            })
            .to_string(),
        )
        .expect("write kit.json");
    }

    fn write_show(&self, payload: &Value) {
        fs::write(
            &self.show_json_path,
            serde_json::to_vec(payload).expect("serialize show"),
        )
        .expect("write show json");
    }

    async fn seed_claude_account(&self, id: &str) {
        let (st, resp) = http_req(
            self.server.port(),
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": id,
                "providerKind": "claude",
                "label": "Claude Test",
                "authMode": "subscription_cli",
                "profileDir": format!("profiles/{id}"),
                "enabled": true
            })),
        )
        .await;
        assert!(st.is_success(), "seed account failed: {st} {resp}");
    }

    async fn create_project(&self, repo: &Path, name: &str) -> String {
        let (st, created) = http_req(
            self.server.port(),
            Method::POST,
            "/api/projects",
            Some(json!({ "path": repo.display().to_string(), "name": name })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
        created["project"]["id"]
            .as_str()
            .expect("project id")
            .to_string()
    }

    async fn shutdown(self) {
        self.server.shutdown().await;
    }
}

fn script_with_caps(version: &str, caps_json: &str) -> String {
    format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{{LOG}}'\ncmd=\"$1\"\nif [ \"$cmd\" = \"--version\" ]; then\n  echo 'af {version}'\n  exit 0\nfi\nif [ \"$cmd\" = \"capabilities\" ] && [ \"$2\" = \"--json\" ]; then\n  printf '%s\\n' '{caps_json}'\n  exit 0\nfi\nif [ \"$cmd\" = \"state-root\" ]; then\n  echo '{{\"resolved\":\"{{STATE_ROOT}}\"}}'\n  exit 0\nfi\nif [ \"$cmd\" = \"host\" ] && [ \"$2\" = \"id\" ]; then\n  echo '0190a1b2-c3d4-7e5f-8a9b-0000000000cc'\n  exit 0\nfi\nif [ \"$cmd\" = \"start\" ] || [ \"$cmd\" = \"pm-start\" ]; then\n  echo '{{\"run\":\"run-dyn-1\",\"status\":\"queued\",\"cost\":null}}'\n  exit 0\nfi\nif [ \"$cmd\" = \"review\" ] && [ \"$2\" = \"show\" ]; then\n  cat '{{SHOW}}'\n  exit 0\nfi\nif [ \"$cmd\" = \"review\" ] && [ \"$2\" = \"set\" ]; then\n  wrote_stdin=0\n  for arg in \"$@\"; do\n    if [ \"$arg\" = \"--policy-stdin\" ]; then\n      cat > '{{STDIN}}'\n      wrote_stdin=1\n    fi\n  done\n  if [ \"$wrote_stdin\" = \"1\" ] && [ ! -f '{{SHOW}}.freeze' ]; then\n    node -e 'const fs=require(\"fs\"); const [showPath, stdinPath]=process.argv.slice(1); const show=JSON.parse(fs.readFileSync(showPath,\"utf8\")); const pol=JSON.parse(fs.readFileSync(stdinPath,\"utf8\")); show.policy=pol; show.revision=pol.revision; fs.writeFileSync(showPath, JSON.stringify(show));' '{{SHOW}}' '{{STDIN}}'\n  fi\n  echo '{{\"ok\":true}}'\n  exit 0\nfi\necho '{{}}'\n"
    )
}

fn script_unsupported_v2() -> String {
    "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{LOG}'\ncmd=\"$1\"\nif [ \"$cmd\" = \"--version\" ]; then\n  echo 'af 2.0.0-alpha.2'\n  exit 0\nfi\nif [ \"$cmd\" = \"capabilities\" ]; then\n  echo 'error: unknown or unsupported command: capabilities --effort --policy-stdin' >&2\n  exit 2\nfi\nif [ \"$cmd\" = \"start\" ] && [ \"$2\" = \"--help\" ]; then\n  echo 'usage: af start [--model worker=<name>] [--effort worker=<level>] [--managed]' >&2\n  exit 2\nfi\nif [ \"$cmd\" = \"review\" ] && [ \"$2\" = \"set\" ] && [ \"$3\" = \"--help\" ]; then\n  echo 'error: unknown or unsupported command: review set --policy-stdin' >&2\n  exit 2\nfi\nif [ \"$cmd\" = \"state-root\" ]; then\n  echo '{\"resolved\":\"{STATE_ROOT}\"}'\n  exit 0\nfi\nif [ \"$cmd\" = \"host\" ] && [ \"$2\" = \"id\" ]; then\n  echo '0190a1b2-c3d4-7e5f-8a9b-0000000000cc'\n  exit 0\nfi\nif [ \"$cmd\" = \"start\" ]; then\n  echo '{\"run\":\"run-dyn-1\",\"status\":\"queued\"}'\n  exit 0\nfi\necho '{}'\n"
        .to_string()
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
                "accounts": ["acc-c1"],
                "models": [
                    { "id": "claude-opus-5-5", "efforts": ["low", "medium", "high"] }
                ]
            }
        ],
        "backend": "sandbox",
        "floor": "cross_provider",
        "required": 2,
        "profile": "default",
        "revision": policy["revision"],
        "policy": policy,
        "stackPolicies": [],
        "stackConflict": false,
        "declared": { "slots": [], "max_parallel": 1 }
    })
}

#[tokio::test]
async fn af_cli_stage_models() {
    let supported_json = r#"{"schema":1,"version":"2.5.0","capabilities":{"stage_models":{"supported":true,"syntax":"stage_model_flag"}}}"#;
    let h = DynHarness::start("stage-ok", &script_with_caps("2.5.0", supported_json)).await;
    let port = h.server.port();

    h.clear_log();
    let (st, resp) = http_req(
        port,
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h.repo_dir.display().to_string(),
            "provider": "claude",
            "composition": "core-stage1",
            "stageModels": {
                "plan": { "provider": "claude", "model": "claude-opus-5-5", "effort": "high" },
                "review": "claude-sonnet-4-6"
            },
            "task": "stage test"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{resp}");
    let log = h.read_log();
    let start_line = log
        .iter()
        .find(|l| l.starts_with("start "))
        .expect("start invocation");
    assert!(
        start_line.contains("--stage-model plan=claude:claude-opus-5-5"),
        "{start_line}"
    );
    assert!(
        start_line.contains("--stage-effort plan=high"),
        "{start_line}"
    );
    assert!(
        start_line.contains("--stage-model review=claude:claude-sonnet-4-6"),
        "{start_line}"
    );
    let (st, bad_stage) = http_req(
        port,
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h.repo_dir.display().to_string(),
            "provider": "claude",
            "composition": "core-stage1",
            "stageModels": {
                "bogus_stage": "claude-opus-5-5"
            },
            "task": "unknown stage"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_stage}");

    let (st, no_comp) = http_req(
        port,
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h.repo_dir.display().to_string(),
            "provider": "claude",
            "stageModels": {
                "plan": "claude-opus-5-5"
            },
            "task": "stage without composition"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{no_comp}");

    let (st, unknown_model) = http_req(
        port,
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h.repo_dir.display().to_string(),
            "provider": "claude",
            "composition": "core-stage1",
            "stageModels": {
                "plan": "bogus-model-9"
            },
            "task": "unknown model in stageModels"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{unknown_model}");

    let (st, disabled_stage_prov) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "providers": {
                "disabled": ["claude"]
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{disabled_stage_prov}");
    h.clear_log();
    let (st, denied) = http_req(
        port,
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h.repo_dir.display().to_string(),
            "composition": "core-stage1",
            "stageModels": {
                "plan": { "provider": "claude", "model": "claude-opus-5-5" }
            },
            "task": "disabled provider stage"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{denied}");
    assert_eq!(h.start_call_count(), 0);
    h.shutdown().await;

    let h_unsup = DynHarness::start("stage-unsup", &script_unsupported_v2()).await;
    let port = h_unsup.server.port();
    h_unsup.clear_log();
    let (st, resp) = http_req(
        port,
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h_unsup.repo_dir.display().to_string(),
            "provider": "claude",
            "composition": "core-stage1",
            "stageModels": {
                "plan": "claude-opus-5-5"
            },
            "task": "must reject"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{resp}");
    assert_eq!(resp["error"]["code"], json!("capability_unavailable"));
    assert_eq!(resp["error"]["capability"], json!("af.stage_models"));
    assert_eq!(resp["error"]["reason"], json!("disabled"));
    assert_eq!(h_unsup.start_call_count(), 0);

    h_unsup.clear_log();
    let (st, pm_resp) = http_req(
        h_unsup.server.port(),
        Method::POST,
        "/api/af/pm-start",
        Some(json!({
            "project": h_unsup.repo_dir.display().to_string(),
            "provider": "claude",
            "model": "claude-opus-5-5",
            "effort": "max",
            "task": "pm effort unsupported"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{pm_resp}");
    assert_eq!(pm_resp["error"]["code"], json!("capability_unavailable"));
    assert_eq!(pm_resp["error"]["capability"], json!("af.effort_max"));
    assert_eq!(pm_resp["error"]["reason"], json!("disabled"));
    assert_eq!(
        h_unsup
            .read_log()
            .iter()
            .filter(|l| l.starts_with("pm-start "))
            .count(),
        0
    );
    h_unsup.shutdown().await;
}

#[tokio::test]
async fn af_cli_parallel_review() {
    let supported_json = r#"{"schema":1,"version":"2.9.0","capabilities":{"parallel_review":{"supported":true,"kit_capability":"afdesk/9"}}}"#;
    let h = DynHarness::start("par-rev-ok", &script_with_caps("2.9.0", supported_json)).await;
    let port = h.server.port();
    let pid = h.create_project(&h.repo_dir, "ParRevOk").await;
    h.seed_claude_account("acc-c1").await;
    h.write_kit(
        &h.repo_dir,
        &["afdesk/1", "afdesk/6", "afdesk/8", "afdesk/9"],
    );
    h.write_show(&afdesk9_show_payload(json!({
        "revision": "rev-1",
        "parallel": true,
        "max_rounds": 3,
        "slots": [{
            "id": "s1",
            "primary": { "provider": "claude", "account_id": "acc-c1", "model": "claude-opus-5-5", "effort": "high" },
            "backups": []
        }]
    })));
    h.clear_log();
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
                "primary": { "provider": "claude", "accountId": "acc-c1", "model": "claude-opus-5-5", "effort": "high" },
                "backups": []
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{resp}");
    assert_eq!(h.review_set_count(), 1);
    let (snap_st, snap) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(snap_st, StatusCode::OK);
    assert_eq!(
        snap["capabilities"]["items"]["af.parallel_review"],
        json!({"state": "unavailable", "reason": "disabled"})
    );
    let stdin_json: Value =
        serde_json::from_slice(&fs::read(&h.stdin_path).expect("read stdin")).expect("parse stdin");
    assert_eq!(stdin_json["parallel"], json!(true));
    assert_eq!(stdin_json["max_rounds"], json!(2));
    assert!(
        h.read_log()
            .iter()
            .any(|l| l.starts_with("review show --json"))
    );

    fs::write(format!("{}.freeze", h.show_json_path.display()), "1").expect("freeze show");
    h.write_show(&afdesk9_show_payload(json!({
        "revision": "rev-1",
        "parallel": true,
        "max_rounds": 3,
        "slots": [{
            "id": "s1",
            "primary": { "provider": "claude", "account_id": "acc-c1", "model": "claude-opus-5-5", "effort": "high" },
            "backups": []
        }]
    })));
    let (mismatch_st, mismatch_resp) = http_req(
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
                "primary": { "provider": "claude", "accountId": "acc-c1", "model": "claude-opus-5-5", "effort": "high" },
                "backups": []
            }]
        })),
    )
    .await;
    assert_eq!(mismatch_st, StatusCode::BAD_GATEWAY, "{mismatch_resp}");
    assert_eq!(
        mismatch_resp["error"]["code"],
        json!("review_verify_failed")
    );
    h.shutdown().await;

    let h_unsup = DynHarness::start("par-rev-unsup", &script_unsupported_v2()).await;
    let port = h_unsup.server.port();
    let pid = h_unsup
        .create_project(&h_unsup.repo_dir, "ParRevUnsup")
        .await;
    h_unsup.write_kit(&h_unsup.repo_dir, &["afdesk/1", "afdesk/6", "afdesk/9"]);
    h_unsup.clear_log();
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
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{resp}");
    assert_eq!(resp["error"]["code"], json!("capability_unavailable"));
    assert_eq!(resp["error"]["capability"], json!("af.parallel_review"));
    assert_eq!(resp["error"]["reason"], json!("disabled"));
    assert_eq!(h_unsup.review_set_count(), 0);
    h_unsup.shutdown().await;
}

#[tokio::test]
async fn af_cli_effort_max() {
    let role_json = r#"{"schema":1,"version":"2.5.0","capabilities":{"effort_max":{"supported":true,"syntax":"role_prefixed"}}}"#;
    let h = DynHarness::start("effort-role", &script_with_caps("2.5.0", role_json)).await;
    let port = h.server.port();
    h.clear_log();
    let (st, resp) = http_req(
        port,
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h.repo_dir.display().to_string(),
            "provider": "claude",
            "model": "claude-opus-5-5",
            "effort": "max",
            "task": "effort role max"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{resp}");
    let start_line = h
        .read_log()
        .into_iter()
        .find(|l| l.starts_with("start "))
        .expect("start call");
    assert!(start_line.contains("--effort worker=max"), "{start_line}");

    let (st, bad_role) = http_req(
        port,
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h.repo_dir.display().to_string(),
            "provider": "claude",
            "model": "claude-opus-5-5",
            "effort": "reviewer=max",
            "task": "bad role"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_role}");

    let (st, dup) = http_req(
        port,
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h.repo_dir.display().to_string(),
            "provider": "claude",
            "model": "claude-opus-5-5",
            "effort": "high",
            "argv": ["--effort", "worker=max"],
            "task": "dup effort"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{dup}");

    h.clear_log();
    for argv in [
        json!(["--effort", "reviewer=max"]),
        json!(["--effort=reviewer=max"]),
    ] {
        let (st, bad_arg_role) = http_req(
            port,
            Method::POST,
            "/api/af/start",
            Some(json!({
                "project": h.repo_dir.display().to_string(),
                "provider": "claude",
                "model": "claude-opus-5-5",
                "argv": argv,
                "task": "argv effort"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_arg_role}");
        assert_eq!(bad_arg_role["error"]["code"], "invalid_request");
    }
    assert!(!h.read_log().iter().any(|l| l.starts_with("start ")));

    h.clear_log();
    let (st, prefixed_ok) = http_req(
        port,
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h.repo_dir.display().to_string(),
            "provider": "claude",
            "model": "claude-opus-5-5",
            "effort": "worker=max",
            "task": "prefixed effort role"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{prefixed_ok}");
    let prefixed_line = h
        .read_log()
        .into_iter()
        .find(|l| l.starts_with("start "))
        .expect("prefixed start call");
    assert!(
        prefixed_line.contains("--effort worker=max"),
        "{prefixed_line}"
    );

    h.clear_log();
    let (st, eq_ok) = http_req(
        port,
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h.repo_dir.display().to_string(),
            "provider": "claude",
            "model": "claude-opus-5-5",
            "argv": ["--effort=max"],
            "task": "eq effort role"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{eq_ok}");
    let eq_line = h
        .read_log()
        .into_iter()
        .find(|l| l.starts_with("start "))
        .expect("eq start call");
    assert!(eq_line.contains("--effort=worker=max"), "{eq_line}");

    let both_json = r#"{"schema":1,"version":"2.5.0","capabilities":{"stage_models":{"supported":true,"syntax":"stage_model_flag"},"effort_max":{"supported":true,"syntax":"role_prefixed"}}}"#;
    h.replace_af(&script_with_caps("2.5.0", both_json));
    let (st, no_worker_model) = http_req(
        port,
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h.repo_dir.display().to_string(),
            "provider": "claude",
            "composition": "core-stage1",
            "effort": "max",
            "stageModels": { "plan": "claude-opus-5-5" },
            "task": "worker effort max without worker model"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{no_worker_model}");
    h.shutdown().await;

    let plain_json = r#"{"schema":1,"version":"2.5.0","capabilities":{"effort_max":{"supported":true,"syntax":"plain"}}}"#;
    let h_plain = DynHarness::start("effort-plain", &script_with_caps("2.5.0", plain_json)).await;
    h_plain.clear_log();
    let (st, resp) = http_req(
        h_plain.server.port(),
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h_plain.repo_dir.display().to_string(),
            "provider": "claude",
            "model": "claude-opus-5-5",
            "effort": "max",
            "task": "effort plain max"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{resp}");
    let start_line = h_plain
        .read_log()
        .into_iter()
        .find(|l| l.starts_with("start "))
        .expect("start call");
    assert!(
        start_line.contains("--effort max") && !start_line.contains("--effort worker=max"),
        "{start_line}"
    );
    h_plain.clear_log();
    let (st, prefixed_plain) = http_req(
        h_plain.server.port(),
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h_plain.repo_dir.display().to_string(),
            "provider": "claude",
            "model": "claude-opus-5-5",
            "effort": "worker=max",
            "task": "prefixed plain effort"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{prefixed_plain}");
    let prefixed_plain_line = h_plain
        .read_log()
        .into_iter()
        .find(|l| l.starts_with("start "))
        .expect("prefixed plain start call");
    assert!(
        prefixed_plain_line.contains("--effort max")
            && !prefixed_plain_line.contains("--effort worker=max"),
        "{prefixed_plain_line}"
    );
    h_plain.clear_log();
    let (st, eq_plain) = http_req(
        h_plain.server.port(),
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h_plain.repo_dir.display().to_string(),
            "provider": "claude",
            "model": "claude-opus-5-5",
            "argv": ["--effort=worker=max"],
            "task": "eq plain effort"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{eq_plain}");
    let eq_plain_line = h_plain
        .read_log()
        .into_iter()
        .find(|l| l.starts_with("start "))
        .expect("eq plain start call");
    assert!(
        eq_plain_line.contains("--effort=max") && !eq_plain_line.contains("--effort=worker=max"),
        "{eq_plain_line}"
    );
    h_plain.shutdown().await;

    let h_unsup = DynHarness::start("effort-unsup", &script_unsupported_v2()).await;
    h_unsup.clear_log();
    let (st, resp) = http_req(
        h_unsup.server.port(),
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h_unsup.repo_dir.display().to_string(),
            "provider": "claude",
            "model": "claude-opus-5-5",
            "effort": "max",
            "task": "effort unsupported"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{resp}");
    assert_eq!(resp["error"]["code"], json!("capability_unavailable"));
    assert_eq!(resp["error"]["capability"], json!("af.effort_max"));
    assert_eq!(resp["error"]["reason"], json!("disabled"));
    assert_eq!(h_unsup.start_call_count(), 0);

    h_unsup.clear_log();
    let (st, pm_resp) = http_req(
        h_unsup.server.port(),
        Method::POST,
        "/api/af/pm-start",
        Some(json!({
            "project": h_unsup.repo_dir.display().to_string(),
            "provider": "claude",
            "model": "claude-opus-5-5",
            "effort": "max",
            "task": "pm effort unsupported"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{pm_resp}");
    assert_eq!(pm_resp["error"]["code"], json!("capability_unavailable"));
    assert_eq!(pm_resp["error"]["capability"], json!("af.effort_max"));
    assert_eq!(pm_resp["error"]["reason"], json!("disabled"));
    assert_eq!(
        h_unsup
            .read_log()
            .iter()
            .filter(|l| l.starts_with("pm-start "))
            .count(),
        0
    );
    h_unsup.shutdown().await;
}

#[tokio::test]
async fn af_cli_managed_model_cost() {
    let supported_json = r#"{"schema":1,"version":"2.9.0","capabilities":{"managed_cost_observation":{"supported":true,"codex_usage_observed":true}}}"#;
    let h = DynHarness::start(
        "cost-keep-disabled",
        &script_with_caps("2.9.0", supported_json),
    )
    .await;
    h.clear_log();
    let (st, resp) = http_req(
        h.server.port(),
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h.repo_dir.display().to_string(),
            "provider": "codex",
            "model": "gpt-5.4",
            "managed": true,
            "task": "codex managed must remain refused under contract 30.7"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{resp}");
    assert_eq!(resp["error"]["code"], json!("managed_cost_unobserved"));
    assert_eq!(h.start_call_count(), 0);
    let (snap_st, snap) = http_req(h.server.port(), Method::GET, "/api/snapshot", None).await;
    assert_eq!(snap_st, StatusCode::OK);
    assert_eq!(
        snap["capabilities"]["items"]["af.unverified_start_models"],
        json!({"state": "unavailable", "reason": "disabled"})
    );
    h.shutdown().await;
}

#[tokio::test]
async fn af_cli_probe_invalid_json() {
    let h = DynHarness::start(
        "invalid-json",
        &script_with_caps("2.5.0", "{not-valid-json"),
    )
    .await;
    let (st, resp) = http_req(
        h.server.port(),
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h.repo_dir.display().to_string(),
            "provider": "claude",
            "model": "claude-opus-5-5",
            "effort": "max",
            "task": "invalid json"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{resp}");
    assert_eq!(resp["error"]["reason"], json!("missing_dependency"));
    let (snap_st, snap) = http_req(h.server.port(), Method::GET, "/api/snapshot", None).await;
    assert_eq!(snap_st, StatusCode::OK);
    for id in ["af.stage_models", "af.effort_max"] {
        assert_eq!(
            snap["capabilities"]["items"][id],
            json!({"state": "unavailable", "reason": "missing_dependency"}),
            "{id}"
        );
    }
    for id in ["af.parallel_review", "af.unverified_start_models"] {
        assert_eq!(
            snap["capabilities"]["items"][id],
            json!({"state": "unavailable", "reason": "disabled"}),
            "{id}"
        );
    }
    h.shutdown().await;
}

#[tokio::test]
async fn af_cli_probe_timeout() {
    let supported_json = r#"{"schema":1,"version":"2.5.0","capabilities":{"effort_max":{"supported":true,"syntax":"role_prefixed"}}}"#;
    let h = DynHarness::start("timeout", &script_with_caps("2.5.0", supported_json)).await;
    let (st, _) = http_req(
        h.server.port(),
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h.repo_dir.display().to_string(),
            "provider": "claude",
            "model": "claude-opus-5-5",
            "effort": "max",
            "task": "warm cache"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let hanging = "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{LOG}'\nif [ \"$1\" = \"state-root\" ]; then\n  printf '{\"resolved\":\"%s/state-root\",\"source\":\"env\"}\\n' \"$(CDPATH= cd -- \"$(dirname \"$0\")\" && pwd)\"\n  exit 0\nfi\nif [ \"$1\" = \"--version\" ]; then\n  echo 'af 2.5.0'\n  exit 0\nfi\nif [ \"$1\" = \"capabilities\" ]; then\n  sleep 5\n  exit 0\nfi\nexit 0\n";
    h.replace_af(hanging);
    h.clear_log();
    let (st, resp) = http_req(
        h.server.port(),
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h.repo_dir.display().to_string(),
            "provider": "claude",
            "model": "claude-opus-5-5",
            "effort": "max",
            "task": "must timeout and fail closed"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{resp}");
    assert_eq!(resp["error"]["reason"], json!("missing_dependency"));
    assert_eq!(h.start_call_count(), 0);
    let (snap_st, snap) = http_req(h.server.port(), Method::GET, "/api/snapshot", None).await;
    assert_eq!(snap_st, StatusCode::OK);
    assert_eq!(
        snap["capabilities"]["items"]["af.effort_max"],
        json!({"state": "unavailable", "reason": "missing_dependency"})
    );
    h.shutdown().await;
}

#[tokio::test]
async fn af_cli_probe_binary_replaced() {
    let supported_json = r#"{"schema":1,"version":"2.5.0","capabilities":{"effort_max":{"supported":true,"syntax":"role_prefixed"}}}"#;
    let h = DynHarness::start("replaced", &script_with_caps("2.5.0", supported_json)).await;
    let (st, _) = http_req(
        h.server.port(),
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h.repo_dir.display().to_string(),
            "provider": "claude",
            "model": "claude-opus-5-5",
            "effort": "max",
            "task": "before replace"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    h.replace_af(&script_unsupported_v2());
    let (snap_st, snap_after_replace) =
        http_req(h.server.port(), Method::GET, "/api/snapshot", None).await;
    assert_eq!(snap_st, StatusCode::OK);
    assert_eq!(
        snap_after_replace["capabilities"]["items"]["af.effort_max"],
        json!({"state": "unavailable", "reason": "disabled"})
    );

    h.clear_log();
    let (st, resp) = http_req(
        h.server.port(),
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h.repo_dir.display().to_string(),
            "provider": "claude",
            "model": "claude-opus-5-5",
            "effort": "max",
            "task": "after replace"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{resp}");
    assert_eq!(resp["error"]["reason"], json!("disabled"));
    assert_eq!(h.start_call_count(), 0);
    h.shutdown().await;
}

#[tokio::test]
async fn af_cli_probe_same_version_different_digest() {
    let caps_a = r#"{"schema":1,"version":"2.5.0","capabilities":{"effort_max":{"supported":true,"syntax":"role_prefixed"}}}"#;
    let caps_b =
        r#"{"schema":1,"version":"2.5.0","capabilities":{"effort_max":{"supported":false}}}"#;
    let h = DynHarness::start("same-ver", &script_with_caps("2.5.0", caps_a)).await;
    let (st, _) = http_req(
        h.server.port(),
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h.repo_dir.display().to_string(),
            "provider": "claude",
            "model": "claude-opus-5-5",
            "effort": "max",
            "task": "binary a"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    h.replace_af(&script_with_caps("2.5.0", caps_b));
    h.clear_log();
    let (st, resp) = http_req(
        h.server.port(),
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": h.repo_dir.display().to_string(),
            "provider": "claude",
            "model": "claude-opus-5-5",
            "effort": "max",
            "task": "binary b same version"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{resp}");
    assert_eq!(resp["error"]["reason"], json!("disabled"));
    assert_eq!(h.start_call_count(), 0);
    h.shutdown().await;
}

#[tokio::test]
async fn af_cli_probe_concurrent_snapshot() {
    let caps = r#"{"schema":1,"version":"2.5.0","capabilities":{"effort_max":{"supported":true,"syntax":"role_prefixed"}}}"#;
    let h = DynHarness::start("concurrent", &script_with_caps("2.5.0", caps)).await;
    let port = h.server.port();
    let warm_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let (st, snap) = http_req(port, Method::GET, "/api/snapshot", None).await;
        if st == StatusCode::OK
            && snap["capabilities"]["items"]["af.effort_max"] == json!({"state": "available"})
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < warm_deadline,
            "boot capability probe did not complete: status={st} snap={snap}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let fresh_script = script_with_caps("2.5.1", caps);
    h.replace_af(&fresh_script);
    h.clear_log();
    let reqs = (0..6).map(|_| {
        http_req(
            port,
            Method::POST,
            "/api/af/start",
            Some(json!({
                "project": h.repo_dir.display().to_string(),
                "provider": "claude",
                "model": "claude-opus-5-5",
                "effort": "max",
                "task": "coalesce"
            })),
        )
    });
    let results = futures_util::future::join_all(reqs).await;
    for (st, resp) in results {
        assert_eq!(st, StatusCode::OK, "{resp}");
    }
    assert_eq!(h.capability_probe_count(), 1);

    h.clear_log();
    let snaps = (0..4).map(|_| http_req(port, Method::GET, "/api/snapshot", None));
    let snap_results = futures_util::future::join_all(snaps).await;
    for (st, snap) in snap_results {
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            snap["capabilities"]["items"]["af.effort_max"],
            json!({"state": "available"})
        );
    }
    assert_eq!(h.capability_probe_count(), 0);
    h.shutdown().await;
}

#[tokio::test]
async fn af_cli_probe_project_kit_downgrade() {
    let supported_json = r#"{"schema":1,"version":"2.9.0","capabilities":{"parallel_review":{"supported":true,"kit_capability":"afdesk/9"}}}"#;
    let h = DynHarness::start("kit-down", &script_with_caps("2.9.0", supported_json)).await;
    let port = h.server.port();
    let old_repo = h.root.join("old-repo");
    fs::create_dir_all(old_repo.join(".git").join("agent-flow").join("kit")).expect("old kit dir");
    let pid_new = h.create_project(&h.repo_dir, "KitNew").await;
    let pid_old = h.create_project(&old_repo, "KitOld").await;

    h.seed_claude_account("acc-c1").await;
    h.write_kit(&h.repo_dir, &["afdesk/1", "afdesk/6", "afdesk/9"]);
    h.write_kit(&old_repo, &["afdesk/1", "afdesk/6"]);
    h.write_show(&afdesk9_show_payload(json!({
        "revision": "rev-1",
        "parallel": true,
        "max_rounds": 3,
        "slots": [{
            "id": "s1",
            "primary": { "provider": "claude", "account_id": "acc-c1", "model": "claude-opus-5-5", "effort": "high" },
            "backups": []
        }]
    })));

    let (st, resp) = http_req(
        port,
        Method::PUT,
        "/api/af/review/config",
        Some(json!({
            "projectId": pid_new,
            "revision": "rev-1",
            "parallel": true,
            "maxRounds": 2,
            "slots": [{
                "id": "s1",
                "primary": { "provider": "claude", "accountId": "acc-c1", "model": "claude-opus-5-5", "effort": "high" },
                "backups": []
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{resp}");

    h.clear_log();
    let (st, resp) = http_req(
        port,
        Method::PUT,
        "/api/af/review/config",
        Some(json!({
            "projectId": pid_old,
            "revision": "rev-1",
            "parallel": true,
            "maxRounds": 2,
            "slots": [{
                "id": "s1",
                "primary": { "provider": "claude", "accountId": "acc-c1", "model": "claude-opus-5-5", "effort": "high" },
                "backups": []
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{resp}");
    assert_eq!(resp["error"]["code"], json!("kit_too_old"));
    assert_eq!(h.review_set_count(), 0);
    h.shutdown().await;
}
