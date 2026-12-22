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

const TEST_TOKEN: &str = "af-start-model-test-token-0123456789abcdef0123456789";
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
        "af-start-model-{label}-{}-{seq}-{nanos}",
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

struct StartHarness {
    _root_guard: TempDirGuard,
    data_dir: PathBuf,
    repo_dir: PathBuf,
    af_log_path: PathBuf,
    claude_bin: PathBuf,
    server: RunningServer,
}

impl StartHarness {
    async fn start(label: &str) -> Self {
        Self::start_with_cached_claude_models(label, None).await
    }

    async fn start_with_cached_claude_models(
        label: &str,
        cached_models: Option<Vec<Value>>,
    ) -> Self {
        let guard = unique_temp_dir(label);
        let root = guard.0.clone();
        let data_dir = root.join("data");
        let lock_home = root.join("lock");
        let bin_dir = root.join("bin");
        let setup_home = root.join("setup-home");
        let discovery_home = root.join("discovery-home");
        let repo_dir = root.join("repo");
        for dir in [
            &data_dir,
            &lock_home,
            &bin_dir,
            &setup_home,
            &discovery_home,
        ] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        fs::create_dir_all(repo_dir.join(".git")).expect("repo dir");

        let claude_bin = write_executable(
            &bin_dir,
            "claude",
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo '2.1.300 (Claude Code)'\n  exit 0\nfi\necho '{\"loggedIn\":true,\"authMethod\":\"oauth\"}'\n",
        );
        if let Some(models) = cached_models {
            let meta = fs::metadata(&claude_bin).expect("claude bin metadata");
            let mtime_unix_secs = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let cache_payload = json!({
                "version": 2,
                "providers": {
                    "claude": {
                        "provider": "claude",
                        "fingerprint": {
                            "binaryPath": claude_bin.display().to_string(),
                            "fileSizeBytes": meta.len(),
                            "mtimeUnixSecs": mtime_unix_secs
                        },
                        "status": "live",
                        "fetchedAt": "2026-12-12T00:00:00Z",
                        "models": models
                    }
                }
            });
            fs::write(
                data_dir.join("provider-models-cache.json"),
                serde_json::to_vec(&cache_payload).expect("serialize model cache"),
            )
            .expect("write provider-models-cache.json");
        }
        write_executable(
            &bin_dir,
            "codex",
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo 'codex-cli 0.160.0'\n  exit 0\nfi\necho 'Logged in using ChatGPT'\n",
        );

        let af_log_path = root.join("af-invocations.log");
        let state_root = root.join("state-root");
        fs::create_dir_all(&state_root).expect("state root");
        let af_script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{log}'\ncmd=\"$1\"\nif [ \"$cmd\" = \"--version\" ]; then\n  echo 'af 2.6.0'\n  exit 0\nfi\nif [ \"$cmd\" = \"state-root\" ]; then\n  echo '{{\"resolved\":\"{state_root}\"}}'\n  exit 0\nfi\nif [ \"$cmd\" = \"host\" ] && [ \"$2\" = \"id\" ]; then\n  echo '0190a1b2-c3d4-7e5f-8a9b-0000000000ab'\n  exit 0\nfi\nif [ \"$cmd\" = \"start\" ]; then\n  echo '{{\"run\":\"run-model-1\",\"status\":\"queued\"}}'\n  exit 0\nfi\nif [ \"$cmd\" = \"cost\" ]; then\n  printf '{{\"format\":\"af-cost/1\",\"run\":\"%s\",\"by\":\"%s\",\"human_env\":\"%s\",\"summary\":{{\"total_tokens\":4200}}}}\\n' \"$3\" \"$5\" \"${{AF_HUMAN_SURFACE:-unset}}\"\n  exit 0\nfi\necho '{{}}'\n",
            log = af_log_path.display(),
            state_root = state_root.display(),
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
            version: "0.7.10-start-model".to_string(),
            host_mode: HostMode::Normal,
            attach_port: None,
            headless_host: true,
            instance_id: "inst-start-model".to_string(),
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
            claude_bin,
            server,
        }
    }

    async fn project(&self) -> String {
        let (st, created) = http_req(
            self.server.port(),
            Method::POST,
            "/api/projects",
            Some(json!({ "path": self.repo_dir.display().to_string(), "name": "ModelSel" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
        self.repo_dir.display().to_string()
    }

    async fn post_start(&self, body: Value) -> (StatusCode, Value) {
        let _ = fs::remove_file(&self.af_log_path);
        http_req(
            self.server.port(),
            Method::POST,
            "/api/af/start",
            Some(body),
        )
        .await
    }

    fn start_lines(&self) -> Vec<String> {
        fs::read_to_string(&self.af_log_path)
            .unwrap_or_default()
            .lines()
            .filter(|l| l.starts_with("start "))
            .map(ToString::to_string)
            .collect()
    }
}

#[tokio::test]
async fn claude_model_start_emits_managed_provider_qualified_worker_model() {
    let h = StartHarness::start("claude").await;
    let pid = h.project().await;
    for provider in ["claude", "claude-code"] {
        let (st, body) = h
            .post_start(json!({
                "project": pid,
                "title": "Model pick",
                "task": "t1",
                "provider": provider,
                "model": "claude-fable-5-2"
            }))
            .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "{provider}: {body}; log={:?}",
            fs::read_to_string(&h.af_log_path)
        );
        let lines = h.start_lines();
        assert_eq!(lines.len(), 1, "{provider}: {lines:?}");
        assert!(
            lines[0].contains("--provider claude --model worker=claude:claude-fable-5-2 --managed"),
            "{provider}: {}",
            lines[0]
        );
        assert!(!lines[0].contains("claude-code:"), "{}", lines[0]);
    }
}

#[tokio::test]
async fn invalid_model_requests_are_refused_before_af_start() {
    let h = StartHarness::start("invalid").await;
    let pid = h.project().await;
    for (provider, model) in [
        (Some("claude"), "opus"),
        (Some("claude"), "claude fable-5-2"),
        (Some("claude"), "-claude-5-2"),
        (Some("claude"), "reviewer=claude-fable-5-2"),
        (Some("claude"), "worker=reviewer=claude-fable-5-2"),
        (Some("claude"), "claude:claude-fable-5-2"),
        (Some("claude"), "worker=codex:gpt-5.4"),
        (Some("claude"), "sk-ant-abcdefghij-5"),
        (None, "claude-fable-5-2"),
        (Some("not-a-provider"), "claude-fable-5-2"),
    ] {
        let mut body = json!({ "project": pid, "task": "t1", "model": model });
        if let Some(provider) = provider {
            body["provider"] = json!(provider);
        }
        let (st, res) = h.post_start(body).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{provider:?} {model}: {res}");
        assert_eq!(res["error"]["code"], "invalid_request", "{model}: {res}");
        assert!(
            h.start_lines().is_empty(),
            "{model} must not reach af start"
        );
    }
}

#[tokio::test]
async fn codex_model_or_managed_is_refused_and_plain_codex_still_starts() {
    let h = StartHarness::start("codex").await;
    let pid = h.project().await;
    for body in [
        json!({ "project": pid, "task": "t1", "provider": "codex", "model": "gpt-5.4" }),
        json!({ "project": pid, "task": "t1", "provider": "codex", "managed": true }),
        json!({ "project": pid, "task": "t1", "provider": "codex", "model": "gpt-5.4", "managed": false }),
    ] {
        let (st, res) = h.post_start(body.clone()).await;
        assert_eq!(st, StatusCode::CONFLICT, "{body}: {res}");
        assert_eq!(res["error"]["code"], "managed_cost_unobserved", "{res}");
        assert!(h.start_lines().is_empty(), "{body} must not reach af start");
    }

    let (st, res) = h
        .post_start(json!({
            "project": pid,
            "task": "t1",
            "provider": "codex",
            "model": "default",
            "managed": false
        }))
        .await;
    assert_eq!(st, StatusCode::OK, "{res}");
    let lines = h.start_lines();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("--provider codex"), "{}", lines[0]);
    assert!(!lines[0].contains("--managed"), "{}", lines[0]);
    assert!(!lines[0].contains("--model"), "{}", lines[0]);
}

#[tokio::test]
async fn post_af_cost_is_read_only_without_human_surface_and_validates_run() {
    let h = StartHarness::start("cost").await;
    let pid = h.project().await;

    let (st, res) = http_req(
        h.server.port(),
        Method::POST,
        "/api/af/cost",
        Some(json!({
            "project": pid,
            "run": "run-cost-700",
            "argv": ["--should-be-rejected"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{res}");
    assert_eq!(res["error"]["code"], "invalid_request", "{res}");

    let (st, res) = http_req(
        h.server.port(),
        Method::POST,
        "/api/af/cost",
        Some(json!({
            "project": pid,
            "run": "run-cost-700",
            "human": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{res}");
    assert_eq!(res["code"], 0, "{res}");
    let stdout_val: Value =
        serde_json::from_str(res["stdout"].as_str().expect("stdout str").trim())
            .expect("parse af cost stdout");
    assert_eq!(stdout_val["format"], "af-cost/1");
    assert_eq!(stdout_val["run"], "run-cost-700");
    assert_eq!(stdout_val["by"], "task");
    assert_eq!(stdout_val["human_env"], "unset");
    assert_eq!(stdout_val["summary"]["total_tokens"], 4200);

    let log_raw = fs::read_to_string(&h.af_log_path).expect("read af log");
    let cost_lines: Vec<&str> = log_raw
        .lines()
        .filter(|line| line.starts_with("cost "))
        .collect();
    assert_eq!(cost_lines, vec!["cost --run run-cost-700 --by task"]);

    let calls_raw = fs::read_to_string(h.data_dir.join("af-calls.jsonl")).expect("af-calls.jsonl");
    let cost_entry = calls_raw
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|v| v["argv"].as_array().and_then(|a| a.first()) == Some(&json!("cost")))
        .expect("cost call logged in af-calls.jsonl");
    assert_eq!(cost_entry["kind"], "read", "{cost_entry}");
    assert_eq!(cost_entry["human"], false, "{cost_entry}");

    let (bad_st, bad_res) = http_req(
        h.server.port(),
        Method::POST,
        "/api/af/cost",
        Some(json!({ "project": pid, "run": "--inject" })),
    )
    .await;
    assert_eq!(bad_st, StatusCode::BAD_REQUEST, "{bad_res}");
    assert_eq!(bad_res["error"]["code"], "invalid_request", "{bad_res}");
    let log_after = fs::read_to_string(&h.af_log_path).expect("read af log after invalid");
    assert_eq!(
        log_after
            .lines()
            .filter(|line| line.starts_with("cost "))
            .count(),
        1,
        "invalid run must not invoke af cost"
    );
}

#[tokio::test]
async fn policy_denial_precedes_codex_managed_cost_unobserved_on_af_start() {
    let h = StartHarness::start("policy-before-codex-cost").await;
    let pid = h.project().await;
    let codex_body = json!({
        "project": pid,
        "task": "t1",
        "provider": "codex",
        "model": "gpt-5.4"
    });

    let (st, res) = http_req(
        h.server.port(),
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "providers": {
                "allowlist": [
                    { "provider": "claude", "model": "claude-fable-5-2", "account": "default" }
                ]
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{res}");

    let (st, res) = h.post_start(codex_body.clone()).await;
    assert_eq!(st, StatusCode::CONFLICT, "{res}");
    assert_eq!(res["error"]["code"], "model_not_allowed", "{res}");
    assert!(h.start_lines().is_empty());

    let (st, res) = http_req(
        h.server.port(),
        Method::POST,
        "/api/bots/estop",
        Some(json!({ "active": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{res}");

    let (st, res) = h.post_start(codex_body).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{res}");
    assert_eq!(res["error"]["code"], "estop_active", "{res}");
    assert!(h.start_lines().is_empty());
}

#[tokio::test]
async fn cached_resolved_model_id_substitutes_alias_over_http_and_invalidates_on_cli_change() {
    let h = StartHarness::start_with_cached_claude_models(
        "cached-resolved-http",
        Some(vec![json!({
            "id": "opus",
            "resolvedId": "claude-opus-4-6"
        })]),
    )
    .await;
    let pid = h.project().await;

    let (st, res) = h
        .post_start(json!({
            "project": pid,
            "title": "Cached alias pick",
            "task": "t1",
            "provider": "claude",
            "model": "opus"
        }))
        .await;
    assert_eq!(st, StatusCode::OK, "{res}");
    let lines = h.start_lines();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].contains("--provider claude --model worker=claude:claude-opus-4-6 --managed"),
        "expected cached_resolved_model_id substitution over HTTP, got: {}",
        lines[0]
    );
    assert!(
        !lines[0].contains("worker=claude:opus"),
        "unsubstituted alias must not reach af start: {}",
        lines[0]
    );

    fs::write(
        &h.claude_bin,
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo '2.1.301 (Claude Code upgraded)'\n  exit 0\nfi\necho '{\"loggedIn\":true,\"authMethod\":\"oauth\"}'\n",
    )
    .expect("mutate claude binary to invalidate fingerprint");
    fs::set_permissions(&h.claude_bin, fs::Permissions::from_mode(0o755))
        .expect("chmod mutated claude binary");

    let (st_after, res_after) = h
        .post_start(json!({
            "project": pid,
            "title": "Stale alias pick",
            "task": "t2",
            "provider": "claude",
            "model": "opus"
        }))
        .await;
    assert_eq!(st_after, StatusCode::BAD_REQUEST, "{res_after}");
    assert_eq!(res_after["error"]["code"], "invalid_request", "{res_after}");
    assert!(
        h.start_lines().is_empty(),
        "stale cached alias must not reach af start after CLI fingerprint change"
    );
}
