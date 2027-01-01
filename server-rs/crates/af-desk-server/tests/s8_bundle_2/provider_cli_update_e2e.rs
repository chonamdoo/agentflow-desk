#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use af_desk_db::rusqlite::Connection;
use af_desk_server::automation_engine::{
    AutomationRuntime, AutomationSchedulerState, dispatch_automation_event,
    run_automation_scheduler_tick,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::power_gate::{FakePowerStateProvider, PowerGate, PowerStateProvider};
use af_desk_server::provider_update::{
    CliUpdateDescriptor, CliUpdateRegistry, LookupCacheConfig, ManualLookupClock,
    ProviderCliUpdateCheckStatus, TestRegistryOverride, canonicalize_root_path,
};
use af_desk_server::providers::drivers::TestProviderExecEnv;
use af_desk_server::providers::{
    AccountRuntimeEnv, CliInstallMethod, CliInstallMethodSpec, CliUpdateSpec, IsolationScope,
    OfficialVersionSource, ResolvedPermission, SupportedProvider, TurnInstructions, TurnRequest,
    TurnTransport,
};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::session_runner::{ToolProfile, TurnPermissionPolicy};
use af_desk_server::setup_status::SetupProbeEnv;
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "provider-cli-update-e2e-token-0123456789abcdef";
const POLL_TIMEOUT: Duration = Duration::from_secs(12);

struct UpdateFx {
    srv: Option<RunningServer>,
    root: PathBuf,
    data_dir: PathBuf,
    lock_dir: PathBuf,
    home_dir: PathBuf,
    bin_dir: PathBuf,
    repo_dir: PathBuf,
}

impl UpdateFx {
    async fn start(host_mode: HostMode) -> Self {
        let root = std::env::temp_dir().join(format!(
            "af-provider-cli-update-e2e-{}",
            uuid::Uuid::new_v4()
        ));
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        let home_dir = root.join("home");
        let bin_dir = root.join("bin");
        let repo_dir = root.join("repo");
        for dir in [&data_dir, &lock_dir, &home_dir, &bin_dir, &repo_dir] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        fs::create_dir_all(repo_dir.join(".git")).expect("mkdir .git");
        fs::write(repo_dir.join("README.md"), "# Provider Update E2E\n").expect("write readme");

        let mut fx = Self {
            srv: None,
            root,
            data_dir,
            lock_dir,
            home_dir,
            bin_dir,
            repo_dir,
        };
        fx.boot_server(host_mode).await;
        fx
    }

    async fn boot_server(&mut self, host_mode: HostMode) {
        let cfg = Config {
            port: 0,
            host: "127.0.0.1".into(),
            token: TOKEN.into(),
            allowed_origins: vec![],
            legacy_upstream: None,
            shadow_log: None,
            lock_home: self.lock_dir.clone(),
            data_dir: Some(self.data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "provider-cli-update-e2e".into(),
            instance_id: format!("inst-p6-{}", uuid::Uuid::new_v4()),
            attach_port: None,
            headless_host: host_mode != HostMode::Normal,
            enable_ssh_attach: false,
            host_mode,
            resume_cmd: None,
        };
        let srv = spawn_server_with_isolated_discovery(
            cfg,
            self.home_dir.clone(),
            self.bin_dir.clone(),
            true,
        )
        .await
        .expect("spawn server");
        srv.set_test_setup_probe_env(
            Some(SetupProbeEnv::for_isolated_path(
                self.bin_dir.clone(),
                self.home_dir.clone(),
                Duration::from_secs(5),
            )),
            Some(Duration::ZERO),
        );
        let mut child_env = BTreeMap::new();
        child_env.insert("HOME".into(), self.home_dir.display().to_string());
        child_env.insert(
            "PATH".into(),
            format!("{}:/usr/bin:/bin", self.bin_dir.display()),
        );
        srv.set_test_provider_exec_env(Some(TestProviderExecEnv {
            bin_dir: self.bin_dir.clone(),
            home_dir: self.home_dir.clone(),
            child_env,
            stripped_env_prefixes: Vec::new(),
        }));
        self.srv = Some(srv);
    }

    async fn shutdown_server(&mut self) {
        if let Some(srv) = self.srv.take() {
            srv.shutdown().await;
        }
    }

    fn server(&self) -> &RunningServer {
        self.srv.as_ref().expect("running server")
    }
    async fn req(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.req_with_token(method, path, body, Some(TOKEN)).await
    }

    async fn req_with_token(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        token: Option<&str>,
    ) -> (StatusCode, Value) {
        let port = self.server().port();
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
        let payload = body
            .map(|v| serde_json::to_vec(&v).expect("encode json"))
            .unwrap_or_default();
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("content-type", "application/json");
        if let Some(tok) = token {
            builder = builder.header("authorization", format!("Bearer {tok}"));
        }
        let req = builder
            .body(Full::new(Bytes::from(payload)))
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

    async fn wait_update_idle(&self, provider: &str) -> Value {
        let deadline = Instant::now() + POLL_TIMEOUT;
        loop {
            let (st, body) = self
                .req(
                    Method::GET,
                    &format!("/api/providers/{provider}/update"),
                    None,
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{body}");
            if body["state"] == "idle" {
                return body;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {provider} update to become idle: {body}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    fn install_fake_provider(&self, name: &str, cfg: &FakeProviderConfig) -> FakeProviderHandles {
        let state_dir = self.root.join(format!("fake-state-{name}"));
        fs::create_dir_all(&state_dir).expect("mkdir state dir");
        let ver_file = state_dir.join("version.txt");
        let next_ver_file = state_dir.join("next_version.txt");
        let update_log = state_dir.join("update.log");
        let turn_log = state_dir.join("turn.log");
        let gate_file = state_dir.join("update.gate");
        let turn_gate_file = state_dir.join("turn.gate");
        let child_pid_file = state_dir.join("child.pid");
        let exit_code_file = state_dir.join("update_exit.txt");
        let version_fail_file = state_dir.join("version_fail.flag");
        let spawn_child_file = state_dir.join("spawn_child.flag");
        let secret_flag_file = state_dir.join("emit_secret.flag");

        fs::write(&ver_file, format!("{}\n", cfg.initial_version)).expect("write version");
        fs::write(&next_ver_file, format!("{}\n", cfg.next_version)).expect("write next version");
        fs::write(&exit_code_file, "0\n").expect("write exit code");

        let bin_path = self.bin_dir.join(name);
        let script = format!(
            r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
VER_FILE="{ver_file}"
NEXT_VER_FILE="{next_ver_file}"
UPDATE_LOG="{update_log}"
TURN_LOG="{turn_log}"
GATE_FILE="{gate_file}"
TURN_GATE_FILE="{turn_gate_file}"
CHILD_PID_FILE="{child_pid_file}"
EXIT_CODE_FILE="{exit_code_file}"
VERSION_FAIL_FILE="{version_fail_file}"
SPAWN_CHILD_FILE="{spawn_child_file}"
SECRET_FLAG_FILE="{secret_flag_file}"

if [ "${{1:-}}" = "--version" ]; then
  if [ -f "$VERSION_FAIL_FILE" ]; then
    exit 1
  fi
  /bin/cat "$VER_FILE"
  exit 0
fi

if [ "${{1:-}}" = "update" ]; then
  printf '%s\n' "$*" >> "$UPDATE_LOG"
  if [ -f "$SPAWN_CHILD_FILE" ]; then
    /bin/sleep 60 &
    printf '%s\n' "$!" > "$CHILD_PID_FILE"
  fi
  while [ -f "$GATE_FILE" ]; do
    /bin/sleep 0.05
  done
  if [ -f "$SECRET_FLAG_FILE" ]; then
    printf 'updated with token=sk-ant-api03-testsecretvalue0123456789abcdef\n'
  else
    printf 'updated ok\n'
  fi
  code="$(/bin/cat "$EXIT_CODE_FILE" 2>/dev/null || echo 0)"
  if [ "$code" = "0" ]; then
    /bin/cp "$NEXT_VER_FILE" "$VER_FILE"
  fi
  exit "$code"
fi

printf '%s\n' "$*" >> "$TURN_LOG"
while [ -f "$TURN_GATE_FILE" ]; do
  /bin/sleep 0.05
done

if [ "{name}" = "claude" ]; then
  printf '{{"type":"result","subtype":"success","session_id":"sess-fake","result":"ok"}}\n'
elif [ "{name}" = "codex" ]; then
  printf '{{"type":"thread.started","thread_id":"thr-fake"}}\n'
  printf '{{"type":"item.completed","item":{{"id":"i1","type":"agent_message","text":"ok"}}}}\n'
  printf '{{"type":"turn.completed","usage":{{"input_tokens":1,"output_tokens":1}}}}\n'
else
  printf '{{"result":"ok"}}\n'
fi
exit 0
"#,
            ver_file = ver_file.display(),
            next_ver_file = next_ver_file.display(),
            update_log = update_log.display(),
            turn_log = turn_log.display(),
            gate_file = gate_file.display(),
            turn_gate_file = turn_gate_file.display(),
            child_pid_file = child_pid_file.display(),
            exit_code_file = exit_code_file.display(),
            version_fail_file = version_fail_file.display(),
            spawn_child_file = spawn_child_file.display(),
            secret_flag_file = secret_flag_file.display(),
            name = name,
        );
        fs::write(&bin_path, script).expect("write fake provider");
        fs::set_permissions(&bin_path, fs::Permissions::from_mode(0o755))
            .expect("chmod fake provider");

        FakeProviderHandles {
            next_ver_file,
            update_log,
            turn_log,
            gate_file,
            turn_gate_file,
            child_pid_file,
            exit_code_file,
            version_fail_file,
            spawn_child_file,
            secret_flag_file,
        }
    }

    fn install_fake_af(&self, projects_json: &Path, list_fail_flag: &Path) -> FakeAfHandles {
        let state_dir = self.root.join("fake-af");
        fs::create_dir_all(&state_dir).expect("mkdir fake af");
        let install_log = state_dir.join("af-install.log");
        let start_log = state_dir.join("af-start.log");
        let af_bin = self.bin_dir.join("af");
        let script = format!(
            r#"#!/bin/sh
set -eu
PROJECTS_JSON="{projects_json}"
LIST_FAIL_FLAG="{list_fail_flag}"
INSTALL_LOG="{install_log}"
START_LOG="{start_log}"

if [ "${{1:-}}" = "state-root" ]; then
  printf '{{"resolved":"{state_root}","source":"env"}}\n'
  exit 0
fi

if [ "${{1:-}}" = "host" ] && [ "${{2:-}}" = "id" ]; then
  printf '11111111-1111-4111-8111-111111111111\n'
  exit 0
fi

if [ "${{1:-}}" = "project" ] && [ "${{2:-}}" = "list" ]; then
  if [ -f "$LIST_FAIL_FLAG" ]; then
    printf 'project list unavailable\n' >&2
    exit 1
  fi
  /bin/cat "$PROJECTS_JSON"
  exit 0
fi

if [ "${{1:-}}" = "install" ]; then
  printf '%s\n' "$*" >> "$INSTALL_LOG"
  printf '{{"ok":true}}\n'
  exit 0
fi

if [ "${{1:-}}" = "start" ]; then
  printf '%s\n' "$*" >> "$START_LOG"
  printf '{{"ok":true,"run":"run-1"}}\n'
  exit 0
fi

printf '{{"ok":true}}\n'
exit 0
"#,
            projects_json = projects_json.display(),
            list_fail_flag = list_fail_flag.display(),
            install_log = install_log.display(),
            start_log = start_log.display(),
            state_root = state_dir.display(),
        );
        fs::write(&af_bin, script).expect("write fake af");
        fs::set_permissions(&af_bin, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
        fs::write(
            self.data_dir.join("tools.lock.json"),
            json!({
                "schema": 1,
                "af": { "path": af_bin.display().to_string() }
            })
            .to_string(),
        )
        .expect("write tools.lock.json");
        FakeAfHandles {
            install_log,
            start_log,
        }
    }

    fn write_projection_db(&self, runs: &[(&str, &str, &str, &str)]) {
        let path = self.data_dir.join("projection.db");
        let _ = fs::remove_file(&path);
        let conn = Connection::open(&path).expect("open projection.db");
        conn.execute_batch(
            "CREATE TABLE projects (id TEXT PRIMARY KEY, path TEXT, kit_json TEXT);
             CREATE TABLE runs (project TEXT, run TEXT, origin TEXT, card_state TEXT, desired TEXT, row_json TEXT, PRIMARY KEY (project, run));
             CREATE TABLE cards (project TEXT, key TEXT, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, exec_args_json TEXT, PRIMARY KEY (project, key));
             CREATE TABLE meta (k TEXT PRIMARY KEY, v TEXT);",
        )
        .expect("create projection schema");
        for &(project, run, card_state, desired) in runs {
            let row_json = json!({
                "project": project,
                "run": run,
                "card_state": card_state,
                "desired": desired,
            })
            .to_string();
            conn.execute(
                "INSERT INTO runs (project, run, origin, card_state, desired, row_json) VALUES (?1, ?2, '', ?3, ?4, ?5)",
                af_desk_db::rusqlite::params![project, run, card_state, desired, row_json],
            )
            .expect("insert run");
        }
    }
}

impl Drop for UpdateFx {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct FakeProviderConfig<'a> {
    initial_version: &'a str,
    next_version: &'a str,
}

struct FakeProviderHandles {
    next_ver_file: PathBuf,
    update_log: PathBuf,
    turn_log: PathBuf,
    gate_file: PathBuf,
    turn_gate_file: PathBuf,
    child_pid_file: PathBuf,
    exit_code_file: PathBuf,
    version_fail_file: PathBuf,
    spawn_child_file: PathBuf,
    secret_flag_file: PathBuf,
}

impl FakeProviderHandles {
    fn update_lines(&self) -> Vec<String> {
        read_non_empty_lines(&self.update_log)
    }

    fn turn_lines(&self) -> Vec<String> {
        read_non_empty_lines(&self.turn_log)
    }
}

struct FakeAfHandles {
    install_log: PathBuf,
    start_log: PathBuf,
}

impl FakeAfHandles {
    fn install_count(&self) -> usize {
        read_non_empty_lines(&self.install_log).len()
    }

    fn start_count(&self) -> usize {
        read_non_empty_lines(&self.start_log).len()
    }
}

fn read_non_empty_lines(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .map(|raw| {
            raw.lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn is_pid_alive(pid: u32) -> bool {
    std::process::Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

async fn wait_for_file(path: &Path) -> String {
    let deadline = Instant::now() + POLL_TIMEOUT;
    loop {
        if let Ok(raw) = fs::read_to_string(path)
            && !raw.trim().is_empty()
        {
            return raw;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {}",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn wait_for_pid_dead(pid: u32) {
    let deadline = Instant::now() + POLL_TIMEOUT;
    while is_pid_alive(pid) {
        assert!(
            Instant::now() < deadline,
            "pid {pid} stayed alive past timeout"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn human_requested_updates_work_for_all_three_providers_and_never_auto_trigger() {
    let mut fx = UpdateFx::start(HostMode::Normal).await;
    let claude = fx.install_fake_provider(
        "claude",
        &FakeProviderConfig {
            initial_version: "1.0.0",
            next_version: "1.1.0",
        },
    );
    let codex = fx.install_fake_provider(
        "codex",
        &FakeProviderConfig {
            initial_version: "0.40.0",
            next_version: "0.41.0",
        },
    );
    let agy = fx.install_fake_provider(
        "agy",
        &FakeProviderConfig {
            initial_version: "0.8.0",
            next_version: "0.9.0",
        },
    );
    fs::write(&claude.secret_flag_file, "1").expect("set secret flag");

    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(claude.update_lines().len(), 0);
    assert_eq!(codex.update_lines().len(), 0);
    assert_eq!(agy.update_lines().len(), 0);

    let (st, snap) = fx.req(Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap}");
    assert_eq!(
        snap["capabilities"]["items"]["providers.cli_update"],
        json!({ "state": "available" })
    );

    let (st, unk_get) = fx
        .req(Method::GET, "/api/providers/unknown-cli/update", None)
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{unk_get}");
    assert_eq!(unk_get["error"]["code"], "not_found");
    assert!(unk_get["error"].get("reason").is_none());

    let (st, unk_post) = fx
        .req(Method::POST, "/api/providers/unknown-cli/update", None)
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{unk_post}");
    assert_eq!(unk_post["error"]["code"], "not_found");

    for (raw_id, canonical_id, handles, before_ver, after_ver) in [
        ("claude-code", "claude", &claude, "1.0.0", "1.1.0"),
        ("codex", "codex", &codex, "0.40.0", "0.41.0"),
        ("antigravity", "agy", &agy, "0.8.0", "0.9.0"),
    ] {
        let (st, initial) = fx
            .req(
                Method::GET,
                &format!("/api/providers/{raw_id}/update"),
                None,
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{initial}");
        assert_eq!(initial["provider"], canonical_id);
        assert_eq!(initial["installed"], true);
        assert_eq!(initial["currentVersion"], before_ver);
        assert!(initial["latestVersion"].is_null());
        assert!(initial["newVersionAvailable"].is_null());
        assert_eq!(initial["state"], "idle");
        assert!(initial["lastUpdate"].is_null());
        assert_eq!(initial["afReinstallNeeded"], false);
        assert_eq!(initial["afReinstallRoots"], json!([]));

        let (st, accepted) = fx
            .req(
                Method::POST,
                &format!("/api/providers/{raw_id}/update"),
                None,
            )
            .await;
        assert_eq!(st, StatusCode::ACCEPTED, "{accepted}");
        assert_eq!(accepted["provider"], canonical_id);
        assert_eq!(accepted["state"], "updating");

        let done = fx.wait_update_idle(canonical_id).await;
        assert_eq!(done["currentVersion"], after_ver);
        assert_eq!(done["lastUpdate"]["outcome"], "updated");
        assert_eq!(done["lastUpdate"]["beforeVersion"], before_ver);
        assert_eq!(done["lastUpdate"]["afterVersion"], after_ver);
        assert_eq!(done["lastUpdate"]["exitCode"], 0);
        assert!(done["lastUpdate"]["finishedAt"].is_string());
        assert_eq!(handles.update_lines(), vec!["update".to_string()]);
        if canonical_id == "claude" {
            let detail = done["lastUpdate"]["detail"].as_str().expect("detail");
            assert!(!detail.contains("sk-ant-api03-testsecretvalue"));
            assert!(detail.contains("REDACTED"));
        }
    }

    let (st, _) = fx
        .req(Method::POST, "/api/providers/codex/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let unchanged = fx.wait_update_idle("codex").await;
    assert_eq!(unchanged["lastUpdate"]["outcome"], "unchanged");
    assert_eq!(unchanged["lastUpdate"]["beforeVersion"], "0.41.0");
    assert_eq!(unchanged["lastUpdate"]["afterVersion"], "0.41.0");

    fs::write(&agy.version_fail_file, "1").expect("fail version");
    let (st, _) = fx
        .req(Method::POST, "/api/providers/agy/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let unknown = fx.wait_update_idle("agy").await;
    assert_eq!(unknown["lastUpdate"]["outcome"], "unknown");
    assert!(unknown["lastUpdate"]["beforeVersion"].is_null());
    assert!(unknown["lastUpdate"]["afterVersion"].is_null());

    fx.shutdown_server().await;
}

#[tokio::test]
async fn boot_hold_estop_disabled_missing_broken_and_mobile_scope_all_reject_with_zero_runs() {
    let mut boot_fx = UpdateFx::start(HostMode::BootHold).await;
    let boot_claude = boot_fx.install_fake_provider(
        "claude",
        &FakeProviderConfig {
            initial_version: "1.0.0",
            next_version: "1.1.0",
        },
    );
    let (st, get_hold) = boot_fx
        .req(Method::GET, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{get_hold}");
    let (st, post_hold) = boot_fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{post_hold}");
    assert_eq!(post_hold["error"]["code"], "host_boot_hold");
    assert!(post_hold["error"].get("reason").is_none());
    assert_eq!(boot_claude.update_lines().len(), 0);
    boot_fx.shutdown_server().await;

    let mut fx = UpdateFx::start(HostMode::Normal).await;
    let claude = fx.install_fake_provider(
        "claude",
        &FakeProviderConfig {
            initial_version: "1.0.0",
            next_version: "1.1.0",
        },
    );
    let codex = fx.install_fake_provider(
        "codex",
        &FakeProviderConfig {
            initial_version: "0.40.0",
            next_version: "0.41.0",
        },
    );

    let (st, _) = fx
        .req(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "active": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, estop_resp) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{estop_resp}");
    assert_eq!(estop_resp["error"]["code"], "estop_active");
    assert!(estop_resp["error"].get("reason").is_none());
    assert_eq!(claude.update_lines().len(), 0);

    let (st, _) = fx
        .req(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "active": false })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/providers/codex",
            Some(json!({ "enabled": false })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, dis_resp) = fx
        .req(Method::POST, "/api/providers/codex/update", None)
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{dis_resp}");
    assert_eq!(dis_resp["error"]["code"], "provider_disabled");
    assert!(dis_resp["error"].get("reason").is_none());
    assert_eq!(codex.update_lines().len(), 0);

    let (st, missing_get) = fx.req(Method::GET, "/api/providers/agy/update", None).await;
    assert_eq!(st, StatusCode::OK, "{missing_get}");
    assert_eq!(missing_get["installed"], false);
    assert!(missing_get["currentVersion"].is_null());
    let (st, missing_post) = fx
        .req(Method::POST, "/api/providers/agy/update", None)
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{missing_post}");
    assert_eq!(missing_post["error"]["code"], "provider_not_installed");
    assert!(missing_post["error"].get("reason").is_none());

    let broken_agy = fx.bin_dir.join("agy");
    std::os::unix::fs::symlink(fx.root.join("missing-target"), &broken_agy).expect("dangling link");
    let (st, broken_get) = fx.req(Method::GET, "/api/providers/agy/update", None).await;
    assert_eq!(st, StatusCode::OK, "{broken_get}");
    assert_eq!(broken_get["installed"], false);
    let (st, broken_post) = fx
        .req(Method::POST, "/api/providers/agy/update", None)
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{broken_post}");
    assert_eq!(broken_post["error"]["code"], "provider_not_installed");

    let (st, issued) = fx
        .req(
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({ "allowLoopback": true, "scope": "mobile:standard" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{issued}");
    let (st, exchanged) = fx
        .req_with_token(
            Method::POST,
            "/api/auth/pair/exchange",
            Some(json!({
                "code": issued["code"],
                "env": issued["environmentId"],
                "deviceId": "p6-mobile-1",
                "deviceName": "P6 Phone",
                "platform": "ios"
            })),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{exchanged}");
    let mobile_token = exchanged["sessionToken"].as_str().expect("sessionToken");
    let (st, mob_get) = fx
        .req_with_token(
            Method::GET,
            "/api/providers/claude/update",
            None,
            Some(mobile_token),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{mob_get}");
    let (st, mob_post) = fx
        .req_with_token(
            Method::POST,
            "/api/providers/claude/update",
            None,
            Some(mobile_token),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{mob_post}");
    assert_eq!(claude.update_lines().len(), 0);

    fx.shutdown_server().await;
}

#[tokio::test]
async fn defers_on_active_af_run_and_running_provider_turn_without_auto_retry() {
    let mut fx = UpdateFx::start(HostMode::Normal).await;
    let claude = fx.install_fake_provider(
        "claude",
        &FakeProviderConfig {
            initial_version: "1.0.0",
            next_version: "1.1.0",
        },
    );
    let _codex = fx.install_fake_provider(
        "codex",
        &FakeProviderConfig {
            initial_version: "0.40.0",
            next_version: "0.41.0",
        },
    );

    let projects_json = fx.root.join("af-projects.json");
    let list_fail = fx.root.join("af-list-fail.flag");
    fs::write(&projects_json, json!({ "projects": [] }).to_string()).expect("write projects");
    let _af = fx.install_fake_af(&projects_json, &list_fail);

    let (st, unknown_proj_resp) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{unknown_proj_resp}");
    assert_eq!(
        unknown_proj_resp["error"]["code"],
        "provider_update_deferred"
    );
    assert_eq!(unknown_proj_resp["error"]["deferReason"], "af_run_active");
    assert!(unknown_proj_resp["error"].get("reason").is_none());
    assert_eq!(claude.update_lines().len(), 0);

    fx.write_projection_db(&[("p1", "run-active-1", "WORKING", "running")]);
    let (st, active_af_resp) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{active_af_resp}");
    assert_eq!(active_af_resp["error"]["code"], "provider_update_deferred");
    assert_eq!(active_af_resp["error"]["deferReason"], "af_run_active");
    assert!(active_af_resp["error"].get("reason").is_none());
    assert_eq!(claude.update_lines().len(), 0);

    fx.write_projection_db(&[("p1", "run-done-1", "DONE", "done")]);
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(claude.update_lines().len(), 0);

    fs::write(&claude.turn_gate_file, "hold").expect("hold turn");
    let (st, created) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "text": "hold turn active",
                "cwd": fx.repo_dir.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let _ = wait_for_file(&claude.turn_log).await;

    let (st, turn_defer) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{turn_defer}");
    assert_eq!(turn_defer["error"]["code"], "provider_update_deferred");
    assert_eq!(turn_defer["error"]["deferReason"], "provider_turn_running");
    assert!(turn_defer["error"].get("reason").is_none());
    assert_eq!(claude.update_lines().len(), 0);

    let (st, other_ok) = fx
        .req(Method::POST, "/api/providers/codex/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{other_ok}");
    let codex_done = fx.wait_update_idle("codex").await;
    assert_eq!(codex_done["lastUpdate"]["outcome"], "updated");

    let _ = fs::remove_file(&claude.turn_gate_file);
    let deadline = Instant::now() + POLL_TIMEOUT;
    while fx.server().active_turn_count() > 0 {
        assert!(Instant::now() < deadline, "turn did not exit");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(claude.update_lines().len(), 0);

    fx.shutdown_server().await;
}

#[tokio::test]
async fn active_update_blocks_same_provider_turns_and_automations_but_allows_other_provider_and_af_start()
 {
    let mut fx = UpdateFx::start(HostMode::Normal).await;
    let claude = fx.install_fake_provider(
        "claude",
        &FakeProviderConfig {
            initial_version: "1.0.0",
            next_version: "1.1.0",
        },
    );
    let codex = fx.install_fake_provider(
        "codex",
        &FakeProviderConfig {
            initial_version: "0.40.0",
            next_version: "0.41.0",
        },
    );

    let projects_json = fx.root.join("af-projects.json");
    let list_fail = fx.root.join("af-list-fail.flag");
    fs::write(&projects_json, json!({ "projects": [] }).to_string()).expect("write projects");
    let af = fx.install_fake_af(&projects_json, &list_fail);
    fx.write_projection_db(&[]);

    let (st, auto_created) = fx
        .req(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "P6 Guarded Automation",
                "enabled": true,
                "trigger": { "type": "cron", "cron": "* * * * *" },
                "action": { "type": "start_session", "provider": "claude", "prompt": "run check" }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{auto_created}");
    let auto_id = auto_created["id"]
        .as_str()
        .or_else(|| auto_created["automation"]["id"].as_str())
        .expect("automation id")
        .to_string();

    let (st, _) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let first_done = fx.wait_update_idle("claude").await;
    assert_eq!(first_done["lastUpdate"]["outcome"], "updated");

    fs::write(&claude.next_ver_file, "1.2.0\n").expect("next ver");
    fs::write(&claude.gate_file, "hold").expect("gate update");
    let (st, updating_resp) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{updating_resp}");
    assert_eq!(updating_resp["state"], "updating");

    let (st, while_updating) = fx
        .req(Method::GET, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{while_updating}");
    assert_eq!(while_updating["state"], "updating");
    assert_eq!(while_updating["lastUpdate"], first_done["lastUpdate"]);

    let (st, dup_post) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{dup_post}");
    assert_eq!(dup_post["error"]["code"], "provider_update_in_progress");

    let (st, blocked_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "text": "must fail during update",
                "cwd": fx.repo_dir.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{blocked_sess}");
    assert_eq!(blocked_sess["error"]["code"], "provider_update_in_progress");

    let (st, blocked_auto) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{auto_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{blocked_auto}");
    assert_eq!(blocked_auto["error"]["code"], "provider_update_in_progress");

    let srv_state = fx.server().state();
    let rt = AutomationRuntime {
        db: Arc::clone(srv_state.db.as_ref().expect("db")),
        state: Arc::clone(&srv_state.batch3_state.session),
        realtime: Arc::clone(&srv_state.batch4_state),
        data_dir: srv_state.data_dir.clone().expect("data_dir"),
    };
    let awake_provider = FakePowerStateProvider::new(false, true, 1);
    let power_gate =
        PowerGate::from_provider(Arc::clone(&awake_provider) as Arc<dyn PowerStateProvider>);
    let cron_slot_ms = (chrono::Utc::now().timestamp_millis().div_euclid(60_000) + 3) * 60_000;
    let mut sched_state = AutomationSchedulerState::new(cron_slot_ms - 10_000);
    let scheduled =
        run_automation_scheduler_tick(&rt, &power_gate, &mut sched_state, cron_slot_ms + 5_000)
            .await;
    assert_eq!(scheduled.len(), 1, "{scheduled:?}");
    assert_eq!(scheduled[0].status, "failed");
    assert_eq!(
        scheduled[0]
            .error
            .as_ref()
            .and_then(|e| e.get("code"))
            .and_then(Value::as_str),
        Some("provider_update_in_progress")
    );
    assert_eq!(claude.turn_lines().len(), 0);

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/providers/claude",
            Some(json!({ "enabled": false })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, policy_first) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "text": "policy checked before update guard",
                "cwd": fx.repo_dir.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{policy_first}");
    assert_eq!(policy_first["error"]["code"], "provider_disabled");
    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/providers/claude",
            Some(json!({ "enabled": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, other_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "codex",
                "text": "codex unaffected by claude update",
                "cwd": fx.repo_dir.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{other_sess}");
    let _ = wait_for_file(&codex.turn_log).await;

    let (st, af_start) = fx
        .req(
            Method::POST,
            "/api/af/start",
            Some(json!({
                "project": fx.repo_dir.display().to_string(),
                "task": "af start not blocked by provider update",
                "provider": "claude",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{af_start}");
    assert_eq!(af.start_count(), 1);

    let _ = fs::remove_file(&claude.gate_file);
    let second_done = fx.wait_update_idle("claude").await;
    assert_eq!(second_done["lastUpdate"]["outcome"], "updated");
    assert_eq!(second_done["lastUpdate"]["afterVersion"], "1.2.0");

    fx.shutdown_server().await;
}

#[tokio::test]
async fn active_update_defers_pr_feedback_events_but_records_other_event_runs_as_failed() {
    let mut fx = UpdateFx::start(HostMode::Normal).await;
    let claude = fx.install_fake_provider(
        "claude",
        &FakeProviderConfig {
            initial_version: "1.0.0",
            next_version: "1.1.0",
        },
    );
    fs::write(&claude.gate_file, "hold").expect("gate update");
    let (st, updating) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{updating}");
    assert_eq!(updating["state"], "updating");

    let srv_state = fx.server().state();
    let rt = AutomationRuntime {
        db: Arc::clone(srv_state.db.as_ref().expect("db")),
        state: Arc::clone(&srv_state.batch3_state.session),
        realtime: Arc::clone(&srv_state.batch4_state),
        data_dir: srv_state.data_dir.clone().expect("data_dir"),
    };
    for event in ["inbox.created", "session.pr_feedback"] {
        let (st, created) = fx
            .req(
                Method::POST,
                "/api/automations",
                Some(json!({
                    "name": format!("P6 {event}"),
                    "enabled": true,
                    "trigger": { "type": "event", "event": event },
                    "action": { "type": "start_session", "provider": "claude", "prompt": "run check" }
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
    }
    let inbox_runs = dispatch_automation_event(&rt, "inbox.created", None, &json!({})).await;
    assert_eq!(inbox_runs.len(), 1, "{inbox_runs:?}");
    assert_eq!(inbox_runs[0].status, "failed");
    let pr_event = json!({
        "sessionId": "s-1",
        "repository": "acme/demo",
        "prNumber": 7,
        "headSha": "abc",
    });
    let pr_runs = dispatch_automation_event(&rt, "session.pr_feedback", None, &pr_event).await;
    assert!(pr_runs.is_empty(), "{pr_runs:?}");
    assert_eq!(claude.turn_lines().len(), 0);

    let _ = fs::remove_file(&claude.gate_file);
    let done = fx.wait_update_idle("claude").await;
    assert_eq!(done["lastUpdate"]["outcome"], "updated");
    let pr_runs = dispatch_automation_event(&rt, "session.pr_feedback", None, &pr_event).await;
    assert_eq!(pr_runs.len(), 1, "{pr_runs:?}");
    assert_eq!(pr_runs[0].status, "running");
    let _ = wait_for_file(&claude.turn_log).await;

    fx.shutdown_server().await;
}

#[tokio::test]
async fn estop_and_timeout_terminate_process_group_and_failed_update_leaves_turns_working() {
    let mut fx = UpdateFx::start(HostMode::Normal).await;
    let claude = fx.install_fake_provider(
        "claude",
        &FakeProviderConfig {
            initial_version: "1.0.0",
            next_version: "1.1.0",
        },
    );
    let codex = fx.install_fake_provider(
        "codex",
        &FakeProviderConfig {
            initial_version: "0.40.0",
            next_version: "0.41.0",
        },
    );

    fs::write(&claude.gate_file, "hold").expect("gate claude");
    fs::write(&claude.spawn_child_file, "1").expect("spawn child");
    let (st, _) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let claude_child_pid: u32 = wait_for_file(&claude.child_pid_file)
        .await
        .trim()
        .parse()
        .expect("parse child pid");
    assert!(is_pid_alive(claude_child_pid));

    let (st, _) = fx
        .req(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "active": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    wait_for_pid_dead(claude_child_pid).await;

    let estop_done = fx.wait_update_idle("claude").await;
    assert_eq!(estop_done["lastUpdate"]["outcome"], "failed");
    assert_eq!(estop_done["lastUpdate"]["detail"], "estop_active");
    assert!(estop_done["lastUpdate"]["exitCode"].is_null());
    assert!(estop_done["lastUpdate"]["afterVersion"].is_null());

    let _ = fs::remove_file(&claude.gate_file);
    let _ = fs::remove_file(&claude.spawn_child_file);
    let (st, _) = fx
        .req(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "active": false })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    af_desk_server::test_support::set_test_provider_update_timeout(
        fx.server(),
        Some(Duration::from_millis(350)),
    );
    fs::write(&codex.gate_file, "hold").expect("gate codex");
    fs::write(&codex.spawn_child_file, "1").expect("spawn codex child");
    let (st, _) = fx
        .req(Method::POST, "/api/providers/codex/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let codex_child_pid: u32 = wait_for_file(&codex.child_pid_file)
        .await
        .trim()
        .parse()
        .expect("parse codex child pid");
    let timeout_done = fx.wait_update_idle("codex").await;
    wait_for_pid_dead(codex_child_pid).await;
    assert_eq!(timeout_done["lastUpdate"]["outcome"], "failed");
    assert!(timeout_done["lastUpdate"]["exitCode"].is_null());
    let _ = fs::remove_file(&codex.gate_file);
    let _ = fs::remove_file(&codex.spawn_child_file);
    af_desk_server::test_support::set_test_provider_update_timeout(fx.server(), None);

    fs::write(&claude.exit_code_file, "1\n").expect("fail exit 1");
    let (st, _) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let fail_done = fx.wait_update_idle("claude").await;
    assert_eq!(fail_done["lastUpdate"]["outcome"], "failed");
    assert_eq!(fail_done["lastUpdate"]["exitCode"], 1);

    let (st, sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "text": "turn works after failed update",
                "cwd": fx.repo_dir.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    let _ = wait_for_file(&claude.turn_log).await;

    fx.shutdown_server().await;
}

#[tokio::test]
async fn restart_recovers_stale_active_update_once_and_does_not_overwrite_on_second_restart() {
    let mut fx = UpdateFx::start(HostMode::Normal).await;
    let claude = fx.install_fake_provider(
        "claude",
        &FakeProviderConfig {
            initial_version: "1.0.0",
            next_version: "1.1.0",
        },
    );

    fs::write(&claude.gate_file, "hold").expect("gate claude");
    let (st, _) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let _ = wait_for_file(&claude.update_log).await;

    fx.shutdown_server().await;
    let _ = fs::remove_file(&claude.gate_file);

    fx.boot_server(HostMode::Normal).await;
    let (st, recovered) = fx
        .req(Method::GET, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{recovered}");
    assert_eq!(recovered["state"], "idle");
    assert_eq!(recovered["lastUpdate"]["outcome"], "failed");
    assert_eq!(recovered["lastUpdate"]["beforeVersion"], "1.0.0");
    assert!(recovered["lastUpdate"]["afterVersion"].is_null());
    assert!(recovered["lastUpdate"]["exitCode"].is_null());
    assert_eq!(recovered["lastUpdate"]["detail"], "server_restarted");
    let first_finished = recovered["lastUpdate"]["finishedAt"]
        .as_str()
        .expect("finishedAt")
        .to_string();
    assert!(!first_finished.is_empty());

    let persisted: Value = serde_json::from_str(
        &fs::read_to_string(fx.data_dir.join("provider-updates.json")).expect("read json"),
    )
    .expect("parse json");
    assert!(persisted["providers"]["claude"]["activeUpdate"].is_null());

    fx.shutdown_server().await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    fx.boot_server(HostMode::Normal).await;
    let (st, second_boot) = fx
        .req(Method::GET, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{second_boot}");
    assert_eq!(second_boot["lastUpdate"]["finishedAt"], first_finished);
    assert_eq!(second_boot["lastUpdate"]["detail"], "server_restarted");

    let (st, next_post) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{next_post}");
    let done = fx.wait_update_idle("claude").await;
    assert_eq!(done["lastUpdate"]["outcome"], "updated");

    fx.shutdown_server().await;
}

#[tokio::test]
async fn af_reinstall_tracking_and_null_reload_canonicalize_symlinks_and_trailing_slashes() {
    let mut fx = UpdateFx::start(HostMode::Normal).await;
    let claude = fx.install_fake_provider(
        "claude",
        &FakeProviderConfig {
            initial_version: "1.0.0",
            next_version: "2.0.0",
        },
    );

    let repo_a = fx.root.join("repoA");
    let repo_b = fx.root.join("repoB");
    let link_a = fx.root.join("repoA-link");
    fs::create_dir_all(&repo_a).expect("mkdir repoA");
    fs::create_dir_all(&repo_b).expect("mkdir repoB");
    std::os::unix::fs::symlink(&repo_a, &link_a).expect("symlink repoA");
    let canon_a = canonicalize_root_path(&repo_a.display().to_string());
    let canon_b = canonicalize_root_path(&repo_b.display().to_string());

    let projects_json = fx.root.join("projects.json");
    let list_fail = fx.root.join("list-fail.flag");
    fs::write(
        &projects_json,
        json!({
            "projects": [
                { "id": "a", "path": format!("{}/", repo_a.display()) },
                { "id": "b", "path": format!("{}/", repo_b.display()) }
            ]
        })
        .to_string(),
    )
    .expect("write projects.json");
    let af = fx.install_fake_af(&projects_json, &list_fail);
    fx.write_projection_db(&[]);

    let (st, _) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let after_update = fx.wait_update_idle("claude").await;
    assert_eq!(after_update["lastUpdate"]["outcome"], "updated");
    assert_eq!(after_update["afReinstallNeeded"], true);
    assert_eq!(after_update["afReinstallRoots"], json!([canon_a, canon_b]));
    assert_eq!(af.install_count(), 0);

    let (st, install_a) = fx
        .req(
            Method::POST,
            "/api/af/install",
            Some(json!({ "path": repo_a.display().to_string() })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{install_a}");
    assert_eq!(af.install_count(), 1);

    let (st, after_a) = fx
        .req(Method::GET, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{after_a}");
    assert_eq!(after_a["afReinstallNeeded"], true);
    assert_eq!(after_a["afReinstallRoots"], json!([canon_b]));

    let (st, install_b) = fx
        .req(
            Method::POST,
            "/api/af/install",
            Some(json!({ "path": repo_b.display().to_string() })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{install_b}");
    assert_eq!(af.install_count(), 2);

    let (st, after_b) = fx
        .req(Method::GET, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{after_b}");
    assert_eq!(after_b["afReinstallNeeded"], false);
    assert_eq!(after_b["afReinstallRoots"], json!([]));

    fs::write(&claude.next_ver_file, "3.0.0\n").expect("next ver 3.0.0");
    fs::write(&list_fail, "1").expect("fail project list");
    let (st, _) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let null_state = fx.wait_update_idle("claude").await;
    assert_eq!(null_state["afReinstallNeeded"], true);
    assert!(null_state["afReinstallRoots"].is_null());

    let (st, install_link) = fx
        .req(
            Method::POST,
            "/api/af/install",
            Some(json!({ "path": format!("{}///", link_a.display()) })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{install_link}");

    let _ = fs::remove_file(&list_fail);
    let (st, reloaded) = fx
        .req(Method::GET, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{reloaded}");
    assert_eq!(reloaded["afReinstallNeeded"], true);
    assert_eq!(reloaded["afReinstallRoots"], json!([canon_b]));

    let (st, _) = fx
        .req(
            Method::POST,
            "/api/af/install",
            Some(json!({ "path": format!("{}/", repo_b.display()) })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, cleared) = fx
        .req(Method::GET, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{cleared}");
    assert_eq!(cleared["afReinstallNeeded"], false);
    assert_eq!(cleared["afReinstallRoots"], json!([]));

    fx.shutdown_server().await;
}

#[test]
fn auto_update_disable_env_comes_from_descriptor_table_for_agy_only() {
    assert_eq!(
        SupportedProvider::Agy
            .descriptor()
            .cli_update
            .disable_auto_update_env,
        Some(("AGY_CLI_DISABLE_AUTO_UPDATE", "true"))
    );
    assert_eq!(
        SupportedProvider::Claude
            .descriptor()
            .cli_update
            .disable_auto_update_env,
        None
    );
    assert_eq!(
        SupportedProvider::Codex
            .descriptor()
            .cli_update
            .disable_auto_update_env,
        None
    );

    let acc_env = AccountRuntimeEnv::default();
    let instructions = TurnInstructions::empty();
    let perm = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::WorkspaceAutoEdit,
        false,
    );
    let req = TurnRequest {
        prompt: "hello",
        model: None,
        effort: None,
        service_tier: None,
        resume_token: None,
        instructions: &instructions,
        handoff_context: None,
        permission: perm,
        isolation: IsolationScope::Session,
        account_env: &acc_env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: None,
    };

    let agy_transport = SupportedProvider::Agy.launch(&req);
    match agy_transport {
        TurnTransport::AcpSession { spawn, .. } => {
            assert_eq!(
                spawn
                    .env
                    .get("AGY_CLI_DISABLE_AUTO_UPDATE")
                    .map(String::as_str),
                Some("true")
            );
        }
        TurnTransport::OneShotCli { .. } => panic!("expected AcpSession for agy"),
    }

    for provider in [SupportedProvider::Claude, SupportedProvider::Codex] {
        match provider.launch(&req) {
            TurnTransport::OneShotCli { spawn, .. } => {
                assert!(
                    !spawn.env.contains_key("AGY_CLI_DISABLE_AUTO_UPDATE"),
                    "{} must not receive AGY_CLI_DISABLE_AUTO_UPDATE",
                    provider.id()
                );
            }
            TurnTransport::AcpSession { .. } => panic!("expected OneShotCli for {}", provider.id()),
        }
    }
}

struct MockRegistryRoute {
    status: u16,
    body: String,
    delay_ms: u64,
}

struct MockRegistryHit {
    path: String,
    headers: BTreeMap<String, String>,
}

struct MockLoopbackRegistry {
    base_url: String,
    routes: Arc<std::sync::Mutex<BTreeMap<String, MockRegistryRoute>>>,
    hits: Arc<std::sync::Mutex<Vec<MockRegistryHit>>>,
    shutdown_tx: Option<tokio::sync::oneshot::Sender<()>>,
}

impl MockLoopbackRegistry {
    async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock registry");
        let port = listener.local_addr().expect("mock registry addr").port();
        let routes: Arc<std::sync::Mutex<BTreeMap<String, MockRegistryRoute>>> =
            Arc::new(std::sync::Mutex::new(BTreeMap::new()));
        let hits: Arc<std::sync::Mutex<Vec<MockRegistryHit>>> =
            Arc::new(std::sync::Mutex::new(Vec::new()));
        let (shutdown_tx, mut shutdown_rx) = tokio::sync::oneshot::channel::<()>();

        let routes_bg = Arc::clone(&routes);
        let hits_bg = Arc::clone(&hits);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    accepted = listener.accept() => {
                        let Ok((stream, _)) = accepted else { break; };
                        let routes_conn = Arc::clone(&routes_bg);
                        let hits_conn = Arc::clone(&hits_bg);
                        tokio::spawn(async move {
                            let io = TokioIo::new(stream);
                            let svc = hyper::service::service_fn(move |req: Request<hyper::body::Incoming>| {
                                let routes_req = Arc::clone(&routes_conn);
                                let hits_req = Arc::clone(&hits_conn);
                                async move {
                                    let path = req.uri().path().to_string();
                                    let mut headers = BTreeMap::new();
                                    for (k, v) in req.headers() {
                                        if let Ok(s) = v.to_str() {
                                            headers.insert(k.as_str().to_ascii_lowercase(), s.to_string());
                                        }
                                    }
                                    hits_req
                                        .lock()
                                        .unwrap_or_else(|p| p.into_inner())
                                        .push(MockRegistryHit { path: path.clone(), headers });
                                    let route = routes_req
                                        .lock()
                                        .unwrap_or_else(|p| p.into_inner())
                                        .get(&path)
                                        .map(|r| (r.status, r.body.clone(), r.delay_ms));
                                    let (status, body, delay_ms) = route.unwrap_or((
                                        404,
                                        json!({ "error": "not_found" }).to_string(),
                                        0,
                                    ));
                                    if delay_ms > 0 {
                                        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                                    }
                                    let resp = hyper::Response::builder()
                                        .status(status)
                                        .header("content-type", "application/json")
                                        .body(Full::new(Bytes::from(body)))
                                        .expect("mock response");
                                    Ok::<_, std::convert::Infallible>(resp)
                                }
                            });
                            let _ = hyper::server::conn::http1::Builder::new()
                                .serve_connection(io, svc)
                                .await;
                        });
                    }
                }
            }
        });

        Self {
            base_url: format!("http://127.0.0.1:{port}"),
            routes,
            hits,
            shutdown_tx: Some(shutdown_tx),
        }
    }

    fn set_json(&self, path: &str, status: u16, body: Value, delay_ms: u64) {
        self.routes
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(
                path.to_string(),
                MockRegistryRoute {
                    status,
                    body: body.to_string(),
                    delay_ms,
                },
            );
    }

    fn hit_count(&self, path: &str) -> usize {
        self.hits
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|h| h.path == path)
            .count()
    }

    fn total_hits(&self) -> usize {
        self.hits.lock().unwrap_or_else(|p| p.into_inner()).len()
    }

    fn all_hits(&self) -> Vec<(String, BTreeMap<String, String>)> {
        self.hits
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|h| (h.path.clone(), h.headers.clone()))
            .collect()
    }

    fn clear_hits(&self) {
        self.hits.lock().unwrap_or_else(|p| p.into_inner()).clear();
    }

    fn stop(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

#[tokio::test]
async fn official_lookup_covers_all_three_providers_states_security_and_zero_update_runs() {
    let mut fx = UpdateFx::start(HostMode::Normal).await;
    let mock = MockLoopbackRegistry::start().await;
    let clock = Arc::new(ManualLookupClock::new(1_766_188_800_000));

    af_desk_server::test_support::set_test_provider_update_lookup_clock(fx.server(), clock.clone());
    af_desk_server::test_support::set_test_provider_update_lookup_cache_config(
        fx.server(),
        LookupCacheConfig {
            success_ttl_ms: 10_000,
            failure_backoff_base_ms: 5_000,
            failure_backoff_max_ms: 20_000,
        },
    );

    let claude = fx.install_fake_provider(
        "claude",
        &FakeProviderConfig {
            initial_version: "2.1.350",
            next_version: "2.1.353",
        },
    );
    let agy = fx.install_fake_provider(
        "agy",
        &FakeProviderConfig {
            initial_version: "1.6.0",
            next_version: "1.6.1",
        },
    );

    let npm_pkg_bin = fx
        .root
        .join("node/lib/node_modules/@openai/codex/bin/codex.js");
    fs::create_dir_all(npm_pkg_bin.parent().expect("parent")).expect("mkdir npm codex");
    let codex_update_log = fx.root.join("codex-npm-update.log");
    fs::write(
        &npm_pkg_bin,
        format!(
            "#!/bin/sh\nif [ \"${{1:-}}\" = \"--version\" ]; then\n  printf 'codex-cli 0.179.0\\n'\n  exit 0\nfi\nprintf '%s\\n' \"$*\" >> \"{}\"\nexit 0\n",
            codex_update_log.display()
        ),
    )
    .expect("write fake npm codex");
    fs::set_permissions(&npm_pkg_bin, fs::Permissions::from_mode(0o755)).expect("chmod npm codex");
    std::os::unix::fs::symlink(&npm_pkg_bin, fx.bin_dir.join("codex")).expect("symlink codex");

    mock.set_json(
        "/npm/@openai/codex/latest",
        200,
        json!({
            "name": "@openai/codex",
            "version": "0.180.0",
            "dist": {
                "integrity": "sha512-0123456789abcdef0123456789abcdef",
                "tarball": format!("{}/npm/@openai/codex/-/codex-0.180.0.tgz", mock.base_url),
                "signatures": [{ "keyid": "SHA256:test", "sig": "abcdef123456" }]
            }
        }),
        0,
    );
    mock.set_json(
        "/github/openai/codex/releases/latest",
        200,
        json!({
            "tag_name": "rust-v0.180.0",
            "published_at": "2026-12-19T00:00:00Z",
            "prerelease": false,
            "draft": false,
            "html_url": "https://github.com/openai/codex/releases/tag/rust-v0.180.0"
        }),
        0,
    );
    mock.set_json(
        "/github/anthropics/claude-code/releases/latest",
        200,
        json!({
            "tag_name": "v2.1.353",
            "published_at": "2026-12-18T20:34:55Z",
            "prerelease": false,
            "draft": false,
            "html_url": "https://github.com/anthropics/claude-code/releases/tag/v2.1.353"
        }),
        0,
    );

    af_desk_server::test_support::set_test_provider_update_registry(
        fx.server(),
        Some(TestRegistryOverride {
            base_url: mock.base_url.clone(),
            enable_unmapped_provider_endpoint: false,
        }),
    );

    let (st, codex_status) = fx
        .req(Method::GET, "/api/providers/codex/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{codex_status}");
    assert_eq!(codex_status["currentVersion"], "0.179.0");
    assert_eq!(codex_status["latestVersion"], "0.180.0");
    assert_eq!(codex_status["newVersionAvailable"], true);
    assert_eq!(codex_status["checkStatus"], "update_available");
    assert_eq!(codex_status["latestPublishedAt"], "2026-12-19T00:00:00Z");
    assert!(codex_status["checkedAt"].is_string());
    assert_eq!(codex_status["installMethod"], "npm");
    assert_eq!(
        codex_status["executablePath"],
        fs::canonicalize(&npm_pkg_bin)
            .expect("canon codex")
            .display()
            .to_string()
    );

    let (st, claude_status) = fx
        .req(Method::GET, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{claude_status}");
    assert_eq!(claude_status["currentVersion"], "2.1.350");
    assert_eq!(claude_status["latestVersion"], "2.1.353");
    assert_eq!(claude_status["newVersionAvailable"], true);
    assert_eq!(claude_status["checkStatus"], "update_available");
    assert_eq!(claude_status["latestPublishedAt"], "2026-12-18T20:34:55Z");
    assert_eq!(claude_status["installMethod"], "native");

    let (st, agy_unmapped) = fx.req(Method::GET, "/api/providers/agy/update", None).await;
    assert_eq!(st, StatusCode::OK, "{agy_unmapped}");
    assert_eq!(agy_unmapped["currentVersion"], "1.6.0");
    assert!(agy_unmapped["latestVersion"].is_null());
    assert!(agy_unmapped["newVersionAvailable"].is_null());
    assert_eq!(agy_unmapped["checkStatus"], "unavailable");
    assert_eq!(mock.hit_count("/provider/agy/latest"), 0);

    for (path, headers) in mock.all_hits() {
        assert!(
            !headers.contains_key("authorization") && !headers.contains_key("cookie"),
            "lookup to {path} must never include credentials: {headers:?}"
        );
    }

    clock.advance_ms(11_000);
    mock.set_json(
        "/github/google-antigravity/antigravity-cli/releases/latest",
        200,
        json!({
            "tag_name": "1.6.0",
            "published_at": "2026-12-18T00:00:00Z",
            "prerelease": false,
            "draft": false,
            "html_url": "https://github.com/google-antigravity/antigravity-cli/releases/tag/1.6.0"
        }),
        0,
    );
    af_desk_server::test_support::set_test_provider_update_registry(
        fx.server(),
        Some(TestRegistryOverride {
            base_url: mock.base_url.clone(),
            enable_unmapped_provider_endpoint: true,
        }),
    );

    let (st, agy_up_to_date) = fx.req(Method::GET, "/api/providers/agy/update", None).await;
    assert_eq!(st, StatusCode::OK, "{agy_up_to_date}");
    assert_eq!(agy_up_to_date["latestVersion"], "1.6.0");
    assert_eq!(agy_up_to_date["newVersionAvailable"], false);
    assert_eq!(agy_up_to_date["checkStatus"], "up_to_date");
    assert_eq!(agy_up_to_date["latestPublishedAt"], "2026-12-18T00:00:00Z");

    clock.advance_ms(11_000);
    mock.set_json(
        "/github/anthropics/claude-code/releases/latest",
        200,
        json!({
            "tag_name": "v2.2.0-beta.1",
            "published_at": "2026-12-19T00:00:00Z",
            "prerelease": true,
            "draft": false,
            "html_url": "https://github.com/anthropics/claude-code/releases/tag/v2.2.0-beta.1"
        }),
        0,
    );
    let (st, claude_pre) = fx
        .req(Method::GET, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{claude_pre}");
    assert!(claude_pre["latestVersion"].is_null());
    assert!(claude_pre["newVersionAvailable"].is_null());
    assert_eq!(claude_pre["checkStatus"], "unavailable");

    clock.advance_ms(21_000);
    mock.set_json(
        "/github/anthropics/claude-code/releases/latest",
        200,
        json!({
            "tag_name": "v0.9.0",
            "published_at": "2026-12-19T00:00:00Z",
            "prerelease": false,
            "draft": false,
            "html_url": "https://github.com/anthropics/claude-code/releases/tag/v0.9.0"
        }),
        0,
    );
    let (st, claude_incompat) = fx
        .req(Method::GET, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{claude_incompat}");
    assert!(claude_incompat["latestVersion"].is_null());
    assert_eq!(claude_incompat["checkStatus"], "unavailable");

    clock.advance_ms(21_000);
    mock.set_json(
        "/npm/@openai/codex/latest",
        200,
        json!({
            "name": "@openai/codex",
            "version": "0.181.0",
            "signatureValid": false,
            "dist": {
                "integrity": "sha512-0123456789abcdef0123456789abcdef",
                "tarball": format!("{}/npm/@openai/codex/-/codex-0.181.0.tgz", mock.base_url),
                "signatures": [{ "keyid": "SHA256:test", "sig": "abcdef123456" }]
            }
        }),
        0,
    );
    let (st, codex_bad_sig) = fx
        .req(Method::GET, "/api/providers/codex/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{codex_bad_sig}");
    assert!(codex_bad_sig["latestVersion"].is_null());
    assert_eq!(codex_bad_sig["checkStatus"], "unavailable");

    clock.advance_ms(21_000);
    mock.set_json(
        "/github/google-antigravity/antigravity-cli/releases/latest",
        503,
        json!({ "error": "offline" }),
        0,
    );
    let (st, agy_offline) = fx.req(Method::GET, "/api/providers/agy/update", None).await;
    assert_eq!(st, StatusCode::OK, "{agy_offline}");
    assert!(agy_offline["latestVersion"].is_null());
    assert_eq!(agy_offline["checkStatus"], "unavailable");

    assert_eq!(claude.update_lines().len(), 0);
    assert_eq!(agy.update_lines().len(), 0);
    assert_eq!(read_non_empty_lines(&codex_update_log).len(), 0);

    mock.stop();
    fx.shutdown_server().await;
}

#[tokio::test]
async fn mobile_reads_cached_five_field_cli_summary_via_updates_while_provider_update_stays_403() {
    let mut fx = UpdateFx::start(HostMode::Normal).await;
    let mock = MockLoopbackRegistry::start().await;
    let clock = Arc::new(ManualLookupClock::new(1_766_188_800_000));

    let claude = fx.install_fake_provider(
        "claude",
        &FakeProviderConfig {
            initial_version: "2.1.350",
            next_version: "2.1.353",
        },
    );
    af_desk_server::test_support::set_test_provider_update_lookup_clock(fx.server(), clock);
    mock.set_json(
        "/github/anthropics/claude-code/releases/latest",
        200,
        json!({
            "tag_name": "v2.1.353",
            "published_at": "2026-12-18T20:34:55Z",
            "prerelease": false,
            "draft": false,
            "html_url": "https://github.com/anthropics/claude-code/releases/tag/v2.1.353"
        }),
        0,
    );
    af_desk_server::test_support::set_test_provider_update_registry(
        fx.server(),
        Some(TestRegistryOverride {
            base_url: mock.base_url.clone(),
            enable_unmapped_provider_endpoint: false,
        }),
    );

    let (st, std_issued) = fx
        .req(
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({ "allowLoopback": true, "scope": "mobile:standard" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{std_issued}");
    let (st, std_exchanged) = fx
        .req_with_token(
            Method::POST,
            "/api/auth/pair/exchange",
            Some(json!({
                "code": std_issued["code"],
                "env": std_issued["environmentId"],
                "deviceId": "m-summary-std",
                "deviceName": "Std Phone",
                "platform": "ios"
            })),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{std_exchanged}");
    let std_token = std_exchanged["sessionToken"].as_str().expect("std token");

    let (st, ro_issued) = fx
        .req(
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({ "allowLoopback": true, "scope": "mobile:readonly" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{ro_issued}");
    let (st, ro_exchanged) = fx
        .req_with_token(
            Method::POST,
            "/api/auth/pair/exchange",
            Some(json!({
                "code": ro_issued["code"],
                "env": ro_issued["environmentId"],
                "deviceId": "m-summary-ro",
                "deviceName": "RO Phone",
                "platform": "android"
            })),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{ro_exchanged}");
    let ro_token = ro_exchanged["sessionToken"].as_str().expect("ro token");

    let (st, cold_mob) = fx
        .req_with_token(Method::GET, "/api/updates", None, Some(ro_token))
        .await;
    assert_eq!(st, StatusCode::OK, "{cold_mob}");
    assert_eq!(mock.total_hits(), 0);
    let cold_items = cold_mob["cliUpdateSummary"]
        .as_array()
        .expect("summary arr");
    assert!(
        cold_items.is_empty(),
        "cold cache omits unobserved CLIs: {cold_items:?}"
    );

    let (st, setup_status) = fx.req(Method::GET, "/api/setup/status", None).await;
    assert_eq!(st, StatusCode::OK, "{setup_status}");
    assert_eq!(mock.total_hits(), 0);
    let (st, setup_mob) = fx
        .req_with_token(Method::GET, "/api/updates", None, Some(ro_token))
        .await;
    assert_eq!(st, StatusCode::OK, "{setup_mob}");
    assert_eq!(mock.total_hits(), 0);
    let setup_items = setup_mob["cliUpdateSummary"]
        .as_array()
        .expect("setup summary arr");
    assert_eq!(setup_items.len(), 1);
    assert_eq!(setup_items[0]["provider"], "claude");
    assert_eq!(setup_items[0]["currentVersion"], "2.1.350");
    assert!(setup_items[0]["latestVersion"].is_null());
    assert_eq!(setup_items[0]["displayState"], "unavailable");
    assert!(setup_items[0]["checkedAt"].is_null());
    assert_eq!(setup_items[0].as_object().expect("obj").len(), 5);

    let (st, owner_get) = fx
        .req(Method::GET, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{owner_get}");
    assert_eq!(owner_get["latestVersion"], "2.1.353");
    let hits_after_owner = mock.total_hits();
    assert_eq!(hits_after_owner, 1);

    for tok in [std_token, ro_token] {
        let (st, mob_updates) = fx
            .req_with_token(Method::GET, "/api/updates", None, Some(tok))
            .await;
        assert_eq!(st, StatusCode::OK, "{mob_updates}");
        assert_eq!(mock.total_hits(), hits_after_owner);
        let items = mob_updates["cliUpdateSummary"]
            .as_array()
            .expect("summary arr");
        let claude_item = items
            .iter()
            .find(|item| item["provider"] == "claude")
            .expect("claude summary");
        assert_eq!(claude_item["currentVersion"], "2.1.350");
        assert_eq!(claude_item["latestVersion"], "2.1.353");
        assert_eq!(claude_item["displayState"], "update_available");
        assert!(claude_item["checkedAt"].is_string());
        assert_eq!(claude_item.as_object().expect("obj").len(), 5);

        let (st_get, _) = fx
            .req_with_token(Method::GET, "/api/providers/claude/update", None, Some(tok))
            .await;
        assert_eq!(st_get, StatusCode::FORBIDDEN);
        let (st_post, _) = fx
            .req_with_token(
                Method::POST,
                "/api/providers/claude/update",
                None,
                Some(tok),
            )
            .await;
        assert_eq!(st_post, StatusCode::FORBIDDEN);
    }

    fs::remove_file(fx.bin_dir.join("claude")).expect("remove claude");
    let (st, missing_owner) = fx
        .req(Method::GET, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{missing_owner}");
    assert_eq!(missing_owner["installed"], false);
    let (st, after_remove_mob) = fx
        .req_with_token(Method::GET, "/api/updates", None, Some(std_token))
        .await;
    assert_eq!(st, StatusCode::OK, "{after_remove_mob}");
    assert_eq!(after_remove_mob["cliUpdateSummary"], json!([]));
    assert_eq!(claude.update_lines().len(), 0);

    mock.stop();
    fx.shutdown_server().await;
}

#[tokio::test]
async fn concurrent_status_lookups_coalesce_and_respect_ttl_and_failure_backoff() {
    let mut fx = UpdateFx::start(HostMode::Normal).await;
    let mock = MockLoopbackRegistry::start().await;
    let clock = Arc::new(ManualLookupClock::new(1_766_188_800_000));

    let claude = fx.install_fake_provider(
        "claude",
        &FakeProviderConfig {
            initial_version: "2.1.350",
            next_version: "2.1.353",
        },
    );
    af_desk_server::test_support::set_test_provider_update_lookup_clock(fx.server(), clock.clone());
    af_desk_server::test_support::set_test_provider_update_lookup_cache_config(
        fx.server(),
        LookupCacheConfig {
            success_ttl_ms: 10_000,
            failure_backoff_base_ms: 5_000,
            failure_backoff_max_ms: 20_000,
        },
    );
    mock.set_json(
        "/github/anthropics/claude-code/releases/latest",
        200,
        json!({
            "tag_name": "v2.1.353",
            "published_at": "2026-12-18T20:34:55Z",
            "prerelease": false,
            "draft": false,
            "html_url": "https://github.com/anthropics/claude-code/releases/tag/v2.1.353"
        }),
        80,
    );
    af_desk_server::test_support::set_test_provider_update_registry(
        fx.server(),
        Some(TestRegistryOverride {
            base_url: mock.base_url.clone(),
            enable_unmapped_provider_endpoint: false,
        }),
    );

    let port = fx.server().port();
    let mut tasks = Vec::new();
    for _ in 0..8 {
        tasks.push(tokio::spawn(async move {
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
            let req = Request::builder()
                .method(Method::GET)
                .uri("/api/providers/claude/update")
                .header("host", format!("127.0.0.1:{port}"))
                .header("authorization", format!("Bearer {TOKEN}"))
                .body(Full::new(Bytes::new()))
                .expect("req");
            let resp = sender.send_request(req).await.expect("send");
            assert_eq!(resp.status(), StatusCode::OK);
            let bytes = resp.into_body().collect().await.expect("body").to_bytes();
            serde_json::from_slice::<Value>(&bytes).expect("json")
        }));
    }
    for task in tasks {
        let body = task.await.expect("join");
        assert_eq!(body["latestVersion"], "2.1.353");
        assert_eq!(body["checkStatus"], "update_available");
    }
    assert_eq!(
        mock.hit_count("/github/anthropics/claude-code/releases/latest"),
        1
    );

    clock.advance_ms(9_999);
    let (st, cached) = fx
        .req(Method::GET, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{cached}");
    assert_eq!(
        mock.hit_count("/github/anthropics/claude-code/releases/latest"),
        1
    );

    clock.advance_ms(1);
    mock.set_json(
        "/github/anthropics/claude-code/releases/latest",
        503,
        json!({ "error": "down" }),
        0,
    );
    let (st, failed) = fx
        .req(Method::GET, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{failed}");
    assert_eq!(failed["checkStatus"], "unavailable");
    assert_eq!(
        mock.hit_count("/github/anthropics/claude-code/releases/latest"),
        2
    );

    clock.advance_ms(4_999);
    let (st, backed_off) = fx
        .req(Method::GET, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{backed_off}");
    assert_eq!(
        mock.hit_count("/github/anthropics/claude-code/releases/latest"),
        2
    );

    clock.advance_ms(1);
    mock.set_json(
        "/github/anthropics/claude-code/releases/latest",
        200,
        json!({
            "tag_name": "v2.1.354",
            "published_at": "2026-12-19T12:00:00Z",
            "prerelease": false,
            "draft": false,
            "html_url": "https://github.com/anthropics/claude-code/releases/tag/v2.1.354"
        }),
        0,
    );
    let (st, refreshed) = fx
        .req(Method::GET, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{refreshed}");
    assert_eq!(refreshed["latestVersion"], "2.1.354");
    assert_eq!(
        mock.hit_count("/github/anthropics/claude-code/releases/latest"),
        3
    );
    assert_eq!(claude.update_lines().len(), 0);

    mock.clear_hits();
    assert_eq!(mock.total_hits(), 0);
    mock.stop();
    fx.shutdown_server().await;
}

#[tokio::test]
async fn update_verdicts_cover_semver_downgrade_format_preview_unparseable_and_path_swap() {
    let mut fx = UpdateFx::start(HostMode::Normal).await;
    let codex = fx.install_fake_provider(
        "codex",
        &FakeProviderConfig {
            initial_version: "1.9",
            next_version: "1.10",
        },
    );

    let (st, _) = fx
        .req(Method::POST, "/api/providers/codex/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let upgraded = fx.wait_update_idle("codex").await;
    assert_eq!(upgraded["lastUpdate"]["outcome"], "updated");
    assert_eq!(upgraded["lastUpdate"]["outcomeDetail"], "upgraded");
    assert!(upgraded["lastUpdate"]["failureClass"].is_null());

    fs::write(&codex.next_ver_file, "v1.10.0+build.9\n").expect("write equiv version");
    let (st, _) = fx
        .req(Method::POST, "/api/providers/codex/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let equiv = fx.wait_update_idle("codex").await;
    assert_eq!(equiv["lastUpdate"]["outcome"], "unchanged");
    assert_eq!(equiv["lastUpdate"]["outcomeDetail"], "unchanged");
    assert!(equiv["lastUpdate"]["failureClass"].is_null());

    fs::write(&codex.next_ver_file, "2.0.0\n").expect("write 2.0");
    let (st, _) = fx
        .req(Method::POST, "/api/providers/codex/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let to_two = fx.wait_update_idle("codex").await;
    assert_eq!(to_two["lastUpdate"]["outcome"], "updated");

    fs::write(&codex.next_ver_file, "1.9.0\n").expect("write downgrade");
    let (st, _) = fx
        .req(Method::POST, "/api/providers/codex/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let downgraded = fx.wait_update_idle("codex").await;
    assert_eq!(downgraded["lastUpdate"]["outcome"], "failed");
    assert_eq!(downgraded["lastUpdate"]["outcomeDetail"], "downgraded");
    assert_eq!(downgraded["lastUpdate"]["failureClass"], "permanent");

    fs::write(&codex.next_ver_file, "2.1.0-rc.1\n").expect("write preview");
    let (st, _) = fx
        .req(Method::POST, "/api/providers/codex/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let preview_up = fx.wait_update_idle("codex").await;
    assert_eq!(preview_up["lastUpdate"]["outcome"], "updated");
    assert_eq!(preview_up["lastUpdate"]["outcomeDetail"], "upgraded");

    fs::write(&codex.next_ver_file, "corrupted-non-semver\n").expect("write unparseable");
    let (st, _) = fx
        .req(Method::POST, "/api/providers/codex/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let unparseable = fx.wait_update_idle("codex").await;
    assert_eq!(unparseable["lastUpdate"]["outcome"], "unknown");
    assert_eq!(
        unparseable["lastUpdate"]["outcomeDetail"],
        "version_unparseable"
    );
    assert_eq!(unparseable["lastUpdate"]["failureClass"], "uncertain");

    let hijack_dir_a = fx.root.join("dir-a");
    let hijack_dir_b = fx.root.join("dir-b");
    fs::create_dir_all(&hijack_dir_a).expect("mkdir a");
    fs::create_dir_all(&hijack_dir_b).expect("mkdir b");
    let target_a = hijack_dir_a.join("agy");
    let target_b = hijack_dir_b.join("agy");
    let agy_link = fx.bin_dir.join("agy");
    fs::write(
        &target_b,
        "#!/bin/sh\nif [ \"${1:-}\" = \"--version\" ]; then\n  printf '9.9.9\\n'\n  exit 0\nfi\nexit 0\n",
    )
    .expect("write target b");
    fs::set_permissions(&target_b, fs::Permissions::from_mode(0o755)).expect("chmod b");
    fs::write(
        &target_a,
        format!(
            "#!/bin/sh\nif [ \"${{1:-}}\" = \"--version\" ]; then\n  printf '1.0.0\\n'\n  exit 0\nfi\nif [ \"${{1:-}}\" = \"update\" ]; then\n  /bin/ln -sfn \"{}\" \"{}\"\n  exit 0\nfi\nexit 0\n",
            target_b.display(),
            agy_link.display()
        ),
    )
    .expect("write target a");
    fs::set_permissions(&target_a, fs::Permissions::from_mode(0o755)).expect("chmod a");
    std::os::unix::fs::symlink(&target_a, &agy_link).expect("symlink agy");

    let (st, _) = fx
        .req(Method::POST, "/api/providers/agy/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let swapped = fx.wait_update_idle("agy").await;
    assert_eq!(swapped["lastUpdate"]["outcome"], "failed");
    assert_eq!(
        swapped["lastUpdate"]["outcomeDetail"],
        "binary_path_changed"
    );
    assert_eq!(swapped["lastUpdate"]["failureClass"], "permanent");

    let claude_versions = fx.root.join("home/.local/share/claude/versions");
    fs::create_dir_all(&claude_versions).expect("mkdir versions");
    let claude_v1 = claude_versions.join("2.1.353");
    let claude_v2 = claude_versions.join("2.1.354");
    let claude_link = fx.bin_dir.join("claude");
    fs::write(
        &claude_v2,
        "#!/bin/sh\nif [ \"${1:-}\" = \"--version\" ]; then\n  printf '2.1.354 (Claude Code)\\n'\n  exit 0\nfi\nexit 0\n",
    )
    .expect("write v2");
    fs::set_permissions(&claude_v2, fs::Permissions::from_mode(0o755)).expect("chmod v2");
    fs::write(
        &claude_v1,
        format!(
            "#!/bin/sh\nif [ \"${{1:-}}\" = \"--version\" ]; then\n  printf '2.1.353 (Claude Code)\\n'\n  exit 0\nfi\nif [ \"${{1:-}}\" = \"update\" ]; then\n  /bin/ln -sfn \"{}\" \"{}\"\n  exit 0\nfi\nexit 0\n",
            claude_v2.display(),
            claude_link.display()
        ),
    )
    .expect("write v1");
    fs::set_permissions(&claude_v1, fs::Permissions::from_mode(0o755)).expect("chmod v1");
    std::os::unix::fs::symlink(&claude_v1, &claude_link).expect("symlink claude");

    let (st, _) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let versioned_swap = fx.wait_update_idle("claude").await;
    assert_eq!(versioned_swap["lastUpdate"]["outcome"], "updated");
    assert_eq!(versioned_swap["lastUpdate"]["outcomeDetail"], "upgraded");
    assert!(versioned_swap["lastUpdate"]["failureClass"].is_null());

    fx.shutdown_server().await;
}

#[tokio::test]
async fn unsupported_install_methods_and_error_classification_reject_cleanly() {
    let mut fx = UpdateFx::start(HostMode::Normal).await;

    let nix_bin = fx.root.join("nix/store/hash-claude/bin/claude");
    fs::create_dir_all(nix_bin.parent().expect("nix parent")).expect("mkdir nix");
    let nix_log = fx.root.join("nix-update.log");
    fs::write(
        &nix_bin,
        format!(
            "#!/bin/sh\nif [ \"${{1:-}}\" = \"--version\" ]; then\n  printf '2.1.353\\n'\n  exit 0\nfi\nprintf '%s\\n' \"$*\" >> \"{}\"\nexit 0\n",
            nix_log.display()
        ),
    )
    .expect("write nix claude");
    fs::set_permissions(&nix_bin, fs::Permissions::from_mode(0o755)).expect("chmod nix");
    std::os::unix::fs::symlink(&nix_bin, fx.bin_dir.join("claude")).expect("symlink nix");

    let (st, nix_status) = fx
        .req(Method::GET, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{nix_status}");
    assert_eq!(nix_status["installMethod"], "nix");
    assert_eq!(nix_status["checkStatus"], "unsupported_install_method");

    let (st, nix_post) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{nix_post}");
    assert_eq!(nix_post["error"]["code"], "provider_update_unsupported");
    assert_eq!(read_non_empty_lines(&nix_log).len(), 0);

    let brew_bin = fx.root.join("opt/homebrew/Cellar/codex/0.179.0/bin/codex");
    fs::create_dir_all(brew_bin.parent().expect("brew parent")).expect("mkdir brew");
    let brew_log = fx.root.join("brew-update.log");
    fs::write(
        &brew_bin,
        format!(
            "#!/bin/sh\nif [ \"${{1:-}}\" = \"--version\" ]; then\n  printf '0.179.0\\n'\n  exit 0\nfi\nprintf '%s\\n' \"$*\" >> \"{}\"\nexit 0\n",
            brew_log.display()
        ),
    )
    .expect("write brew codex");
    fs::set_permissions(&brew_bin, fs::Permissions::from_mode(0o755)).expect("chmod brew");
    std::os::unix::fs::symlink(&brew_bin, fx.bin_dir.join("codex")).expect("symlink brew");

    let (st, brew_status) = fx
        .req(Method::GET, "/api/providers/codex/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{brew_status}");
    assert_eq!(brew_status["installMethod"], "homebrew");
    assert_eq!(brew_status["checkStatus"], "unsupported_install_method");

    let (st, brew_post) = fx
        .req(Method::POST, "/api/providers/codex/update", None)
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{brew_post}");
    assert_eq!(brew_post["error"]["code"], "provider_update_unsupported");
    assert_eq!(read_non_empty_lines(&brew_log).len(), 0);

    let brew_node_bin = fx
        .root
        .join("opt/homebrew/lib/node_modules/@openai/codex/bin/codex.js");
    fs::create_dir_all(brew_node_bin.parent().expect("brew node parent")).expect("mkdir brew node");
    let brew_node_ver = fx.root.join("brew-node-ver.txt");
    fs::write(&brew_node_ver, "0.179.0\n").expect("write brew node ver");
    fs::write(
        &brew_node_bin,
        format!(
            "#!/bin/sh\nif [ \"${{1:-}}\" = \"--version\" ]; then\n  /bin/cat \"{}\"\n  exit 0\nfi\nif [ \"${{1:-}}\" = \"update\" ]; then\n  printf '0.180.0\\n' > \"{}\"\n  exit 0\nfi\nexit 0\n",
            brew_node_ver.display(),
            brew_node_ver.display()
        ),
    )
    .expect("write brew node codex");
    fs::set_permissions(&brew_node_bin, fs::Permissions::from_mode(0o755))
        .expect("chmod brew node");
    let brew_bin_dir = fx.root.join("opt/homebrew/bin");
    fs::create_dir_all(&brew_bin_dir).expect("mkdir opt/homebrew/bin");
    std::os::unix::fs::symlink(&brew_node_bin, brew_bin_dir.join("codex"))
        .expect("symlink brew node");
    fx.server().set_test_setup_probe_env(
        Some(SetupProbeEnv::for_isolated_path(
            brew_bin_dir,
            fx.home_dir.clone(),
            Duration::from_secs(5),
        )),
        Some(Duration::ZERO),
    );
    let (st, brew_node_status) = fx
        .req(Method::GET, "/api/providers/codex/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{brew_node_status}");
    assert_eq!(brew_node_status["installMethod"], "npm");
    let (st, brew_node_post) = fx
        .req(Method::POST, "/api/providers/codex/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{brew_node_post}");
    let brew_node_done = fx.wait_update_idle("codex").await;
    assert_eq!(brew_node_done["lastUpdate"]["outcome"], "updated");
    assert_eq!(brew_node_done["lastUpdate"]["outcomeDetail"], "upgraded");
    let (st, updates_after_upd) = fx.req(Method::GET, "/api/updates", None).await;
    assert_eq!(st, StatusCode::OK, "{updates_after_upd}");
    let codex_summary = updates_after_upd["cliUpdateSummary"]
        .as_array()
        .expect("summary array")
        .iter()
        .find(|item| item["provider"] == "codex")
        .expect("codex summary after update");
    assert_eq!(codex_summary["currentVersion"], "0.180.0");
    assert!(codex_summary["latestVersion"].is_null());
    assert_eq!(codex_summary["displayState"], "unavailable");
    assert!(codex_summary["checkedAt"].is_null());

    fx.server().set_test_setup_probe_env(
        Some(SetupProbeEnv::for_isolated_path(
            fx.bin_dir.clone(),
            fx.home_dir.clone(),
            Duration::from_secs(5),
        )),
        Some(Duration::ZERO),
    );

    let agy_bin = fx.bin_dir.join("agy");
    let agy_err_file = fx.root.join("agy-err.txt");
    fs::write(&agy_err_file, "HTTP 503 Service Unavailable\n").expect("write err");
    fs::write(
        &agy_bin,
        format!(
            "#!/bin/sh\nif [ \"${{1:-}}\" = \"--version\" ]; then\n  printf '1.6.0\\n'\n  exit 0\nfi\n/bin/cat \"{}\" >&2\nexit 1\n",
            agy_err_file.display()
        ),
    )
    .expect("write agy fail");
    fs::set_permissions(&agy_bin, fs::Permissions::from_mode(0o755)).expect("chmod agy");

    let (st, _) = fx
        .req(Method::POST, "/api/providers/agy/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let transient = fx.wait_update_idle("agy").await;
    assert_eq!(transient["lastUpdate"]["outcome"], "failed");
    assert_eq!(
        transient["lastUpdate"]["outcomeDetail"],
        "transient_network"
    );
    assert_eq!(transient["lastUpdate"]["failureClass"], "transient");

    fs::write(&agy_err_file, "EACCES: permission denied\n").expect("write eacces");
    let (st, _) = fx
        .req(Method::POST, "/api/providers/agy/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let permanent = fx.wait_update_idle("agy").await;
    assert_eq!(permanent["lastUpdate"]["outcome"], "failed");
    assert_eq!(
        permanent["lastUpdate"]["outcomeDetail"],
        "auth_or_source_error"
    );
    assert_eq!(permanent["lastUpdate"]["failureClass"], "permanent");

    fs::write(&agy_err_file, "unexpected opaque crash\n").expect("write opaque");
    let (st, _) = fx
        .req(Method::POST, "/api/providers/agy/update", None)
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let uncertain = fx.wait_update_idle("agy").await;
    assert_eq!(uncertain["lastUpdate"]["outcome"], "failed");
    assert_eq!(uncertain["lastUpdate"]["outcomeDetail"], "nonzero_exit");
    assert_eq!(uncertain["lastUpdate"]["failureClass"], "uncertain");

    fx.shutdown_server().await;
}

#[tokio::test]
async fn extensible_registry_supports_future_cli_and_excludes_api_only_models() {
    static FUTURE_METHODS: &[CliInstallMethodSpec] = &[CliInstallMethodSpec {
        method: CliInstallMethod::Native,
        version_source: OfficialVersionSource::GithubReleases {
            owner: "example",
            repo: "future-cli",
            tag_prefixes: &["v"],
        },
        channel: "stable",
        self_update_supported: true,
        update_argv: &["self-update"],
        min_compatible_version: Some("1.0.0"),
        max_compatible_major: None,
    }];

    let root =
        std::env::temp_dir().join(format!("af-future-cli-registry-{}", uuid::Uuid::new_v4()));
    let bin_dir = root.join("bin");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let future_bin = bin_dir.join("future-cli");
    fs::write(
        &future_bin,
        "#!/bin/sh\nif [ \"${1:-}\" = \"--version\" ]; then\n  printf '1.2.0\\n'\n  exit 0\nfi\nexit 0\n",
    )
    .expect("write future cli");
    fs::set_permissions(&future_bin, fs::Permissions::from_mode(0o755)).expect("chmod future");

    let mut reg = CliUpdateRegistry::for_supported_providers();
    reg.register(CliUpdateDescriptor {
        id: "future-cli".to_string(),
        binary_name: "future-cli".to_string(),
        spec: CliUpdateSpec {
            managed_local_cli: true,
            latest_version_check: true,
            opt_in_auto_update: false,
            update_argv: &["self-update"],
            disable_auto_update_env: None,
            latest_version_source: None,
            install_methods: FUTURE_METHODS,
        },
    });
    reg.register(CliUpdateDescriptor {
        id: "local-ollama".to_string(),
        binary_name: "future-cli".to_string(),
        spec: CliUpdateSpec {
            managed_local_cli: false,
            latest_version_check: false,
            opt_in_auto_update: false,
            update_argv: &[],
            disable_auto_update_env: None,
            latest_version_source: None,
            install_methods: &[],
        },
    });

    let probe_env = SetupProbeEnv::for_isolated_path(bin_dir, root.clone(), Duration::from_secs(5));
    let mock = MockLoopbackRegistry::start().await;
    mock.set_json(
        "/github/example/future-cli/releases/latest",
        200,
        json!({
            "tag_name": "v1.3.0",
            "published_at": "2026-12-19T00:00:00Z",
            "prerelease": false,
            "draft": false,
            "html_url": "https://github.com/example/future-cli/releases/tag/v1.3.0"
        }),
        0,
    );

    let mgr = af_desk_server::provider_update::ProviderUpdateManager::new();
    let future_desc = reg.get("future-cli").expect("future desc");
    let local_desc = reg.get("local-ollama").expect("local desc");

    let local_snap = mgr
        .lookup_latest_version_for_descriptor(local_desc, &probe_env, true)
        .await;
    assert!(!local_snap.installed);
    assert_eq!(
        local_snap.check_status,
        ProviderCliUpdateCheckStatus::UnsupportedInstallMethod
    );
    assert_eq!(mock.total_hits(), 0);

    let fut_snap_offline = mgr
        .lookup_latest_version_for_descriptor(future_desc, &probe_env, true)
        .await;
    assert!(fut_snap_offline.installed);
    assert_eq!(fut_snap_offline.current_version.as_deref(), Some("1.2.0"));
    assert_eq!(
        fut_snap_offline.check_status,
        ProviderCliUpdateCheckStatus::Unavailable
    );

    mgr.set_registry_override_for_test(Some(TestRegistryOverride {
        base_url: mock.base_url.clone(),
        enable_unmapped_provider_endpoint: false,
    }));
    let fut_snap_online = mgr
        .lookup_latest_version_for_descriptor(future_desc, &probe_env, true)
        .await;
    assert!(fut_snap_online.installed);
    assert_eq!(fut_snap_online.latest_version.as_deref(), Some("1.3.0"));
    assert_eq!(fut_snap_online.new_version_available, Some(true));
    assert_eq!(
        fut_snap_online.latest_published_at.as_deref(),
        Some("2026-12-19T00:00:00Z")
    );
    assert_eq!(
        fut_snap_online.check_status,
        ProviderCliUpdateCheckStatus::UpdateAvailable
    );
    assert_eq!(
        mock.hit_count("/github/example/future-cli/releases/latest"),
        1
    );

    let _ = fs::remove_dir_all(&root);
    mock.stop();
}

#[tokio::test]
async fn grok_descriptor_cli_check_json_covers_up_to_date_update_available_error_and_timeout() {
    struct AllowGuard;
    impl Drop for AllowGuard {
        fn drop(&mut self) {
            af_desk_server::provider_update::set_test_allow_cli_check(false);
        }
    }
    let _allow_guard = AllowGuard;
    af_desk_server::provider_update::set_test_allow_cli_check(true);

    let mut fx = UpdateFx::start(HostMode::Normal).await;
    let clock = Arc::new(ManualLookupClock::new(1_766_188_800_000));
    af_desk_server::test_support::set_test_provider_update_lookup_clock(fx.server(), clock.clone());
    af_desk_server::test_support::set_test_provider_update_lookup_cache_config(
        fx.server(),
        LookupCacheConfig {
            success_ttl_ms: 10_000,
            failure_backoff_base_ms: 5_000,
            failure_backoff_max_ms: 20_000,
        },
    );

    let mode_file = fx.root.join("grok-mode");
    let grok_bin = fx.bin_dir.join("grok");
    fs::write(
        &grok_bin,
        format!(
            r#"#!/bin/sh
mode=$(/bin/cat "{mode}" 2>/dev/null || echo up_to_date)
if [ "$1" = "--version" ]; then
  if [ "$mode" = "update_available" ]; then
    echo "grok 2.0.30 (demo, public 1.0.121) [unified]"
  else
    echo "grok 2.0.31 (demo, public 1.0.122) [unified]"
  fi
  exit 0
fi
if [ "$1" = "update" ] && [ "$2" = "--check" ] && [ "$3" = "--json" ]; then
  case "$mode" in
    up_to_date)
      printf '{{"currentVersion":"2.0.31","installedVersion":"2.0.31","latestVersion":"2.0.31","updateAvailable":false}}\n'
      exit 0 ;;
    update_available)
      printf '{{"currentVersion":"2.0.31","installedVersion":"2.0.31","latestVersion":"2.0.32","updateAvailable":true}}\n'
      exit 0 ;;
    error)
      echo "not json"
      exit 1 ;;
    timeout)
      /bin/sleep 10
      exit 0 ;;
  esac
fi
exit 1
"#,
            mode = mode_file.display()
        ),
    )
    .expect("write fake grok");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&grok_bin, fs::Permissions::from_mode(0o755)).expect("chmod grok");
    }

    fs::write(&mode_file, "up_to_date").expect("mode");
    let (st, up_to_date) = fx
        .req(Method::GET, "/api/providers/grok/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{up_to_date}");
    assert_eq!(up_to_date["currentVersion"], "2.0.31");
    assert_eq!(up_to_date["latestVersion"], "2.0.31");
    assert_eq!(up_to_date["newVersionAvailable"], false);
    assert_eq!(up_to_date["checkStatus"], "up_to_date");

    clock.advance_ms(11_000);
    fs::write(&mode_file, "update_available").expect("mode");
    let (st, avail) = fx
        .req(Method::GET, "/api/providers/grok/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{avail}");
    assert_eq!(avail["currentVersion"], "2.0.30");
    assert_eq!(avail["latestVersion"], "2.0.32");
    assert_eq!(avail["newVersionAvailable"], true);
    assert_eq!(avail["checkStatus"], "update_available");

    clock.advance_ms(11_000);
    fs::write(&mode_file, "error").expect("mode");
    let (st, errored) = fx
        .req(Method::GET, "/api/providers/grok/update", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{errored}");
    assert!(errored["latestVersion"].is_null());
    assert!(errored["newVersionAvailable"].is_null());
    assert_eq!(errored["checkStatus"], "unavailable");

    clock.advance_ms(21_000);
    let mgr = fx.server().provider_update_manager();
    let probe_env = af_desk_server::setup_status::SetupProbeEnv::for_isolated_path(
        fx.bin_dir.clone(),
        fx.home_dir.clone(),
        Duration::from_millis(150),
    );
    fs::write(&mode_file, "timeout").expect("mode");
    let desc = af_desk_server::providers::SupportedProvider::Grok.descriptor();
    let timed = mgr
        .lookup_latest_version_for_descriptor(
            &af_desk_server::provider_update::CliUpdateDescriptor {
                id: desc.id.to_string(),
                binary_name: desc.binary_name.to_string(),
                spec: desc.cli_update,
            },
            &probe_env,
            true,
        )
        .await;
    assert_eq!(
        timed.check_status,
        ProviderCliUpdateCheckStatus::Unavailable
    );
    assert_eq!(timed.latest_version, None);
    assert_eq!(timed.new_version_available, None);
    assert_eq!(timed.source_error.as_deref(), Some("cli_check_timeout"));

    fx.shutdown_server().await;
}
