#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
#[cfg(feature = "skills-sync")]
use std::process::{Command, Stdio};
#[cfg(feature = "skills-sync")]
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
use af_desk_db::estop_retirement::{
    LiveExecutionFence, retire_legacy_estop_in_staged_db, retire_legacy_estop_on_boot,
};
use af_desk_db::rusqlite::{Connection, OpenFlags, params};
use af_desk_server::boot_hold::{
    BOOT_HOLD_ALLOWED_STARTUP_STEPS, NORMAL_ONLY_STARTUP_STEPS, StartupStep,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::host_adopt::{
    AdoptGlobalHold, AdoptRestoredHostOptions, HostAdoptErrorCode, adopt_restored_host,
};
use af_desk_server::lock::DeskServerLock;
#[cfg(not(feature = "skills-sync"))]
use af_desk_server::server::{RunningServer, spawn_server};
#[cfg(feature = "skills-sync")]
use af_desk_server::server::{RunningServer, spawn_server_with_trust_anchors};
#[cfg(feature = "skills-sync")]
use af_skill_bundle::store::keys::VerifyingKey;
#[cfg(feature = "skills-sync")]
use af_skills_sync::TrustAnchors;
use bytes::Bytes;
use chrono::{Duration as ChronoDuration, SecondsFormat, Utc};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "boot-hold-adopt-test-token-0123456789abcdef";
#[cfg(feature = "skills-sync")]
const CHANNEL: &str = "stable";
static SEQ: AtomicU64 = AtomicU64::new(0);

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

#[cfg(feature = "skills-sync")]
fn desk_skills_bin() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
        let output = Command::new(cargo)
            .args([
                "build",
                "-p",
                "af-skills-mcp",
                "--bin",
                "desk-skills",
                "--message-format=json",
            ])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .expect("cargo build desk-skills");
        assert!(output.status.success());
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|m| m["reason"] == "compiler-artifact" && m["target"]["name"] == "desk-skills")
            .find_map(|m| m["executable"].as_str().map(PathBuf::from))
            .expect("desk-skills executable")
    })
}

#[cfg(feature = "skills-sync")]
fn run_desk_skills(args: &[&str]) {
    let output = Command::new(desk_skills_bin())
        .args(args)
        .env_clear()
        .stdin(Stdio::null())
        .output()
        .expect("run desk-skills");
    assert!(
        output.status.success(),
        "desk-skills {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn path_str(path: &Path) -> &str {
    path.to_str().expect("utf-8 path")
}

fn sha256_file(path: &Path) -> String {
    let bytes = fs::read(path).expect("read file for sha256");
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn sha256_hex(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    format!("{:x}", hasher.finalize())
}

const FAKE_AF: &str = r#"#!/bin/sh
dir=$(dirname "$0")
printf 'ARGV %s\n' "$*" >> "$dir/calls.log"
if [ "$1" = "state-root" ]; then
  printf '{"resolved":"%s/state-root"}\n' "$dir"
  exit 0
fi
if [ -f "$dir/empty-caps" ]; then
  case "$*" in
    "capabilities --json") printf '{}\n'; exit 0 ;;
    "--help") printf 'usage: af [COMMAND]\n'; exit 0 ;;
    "review set --help") printf 'usage: af review set\n'; exit 0 ;;
    "start --help") printf 'usage: af start\n'; exit 0 ;;
  esac
fi
case "$3" in
  put)
    mkdir -p "$dir/applied"
    rm -rf "$dir/applied/$4"
    cp -R "$6" "$dir/applied/$4"
    cp "$8" "$dir/applied/$4.signature.json"
    printf '{"change":"skill_user","verb":"put","name":"%s","status":"put"}\n' "$4"
    ;;
  remove)
    rm -rf "$dir/applied/$4"
    printf '{"change":"skill_user","verb":"remove","name":"%s","status":"removed"}\n' "$4"
    ;;
  trust-key)
    cp "$5" "$dir/trusted.pub"
    printf '{"change":"skill_user","verb":"trust-key add","status":"added"}\n'
    ;;
esac
"#;

struct TestEnv {
    root: PathBuf,
    home: PathBuf,
    lock_home: PathBuf,
    #[cfg(feature = "skills-sync")]
    store: PathBuf,
    fake_af: PathBuf,
    #[cfg(feature = "skills-sync")]
    private_key: PathBuf,
    #[cfg(feature = "skills-sync")]
    public_key: VerifyingKey,
}

impl TestEnv {
    fn new(label: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "af-desk-cd3-test-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let home = root.join("home");
        let lock_home = root.join("lock");
        let fake_dir = root.join("fake");
        fs::create_dir_all(&home).expect("create home");
        fs::create_dir_all(&lock_home).expect("create lock_home");
        fs::create_dir_all(&fake_dir).expect("create fake_dir");

        let fake_af = fake_dir.join("af");
        fs::write(&fake_af, FAKE_AF).expect("write fake af");
        fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
        fs::write(
            home.join("tools.lock.json"),
            json!({"schema": 1, "af": {"path": path_str(&fake_af)}}).to_string(),
        )
        .expect("write tools.lock.json");

        #[cfg(feature = "skills-sync")]
        let (store, private_key, public_key) = {
            let private_key = root.join("dev.key");
            let public_file = root.join("dev.pub");
            run_desk_skills(&[
                "key",
                "generate",
                "--out-private",
                path_str(&private_key),
                "--out-public",
                path_str(&public_file),
            ]);
            (
                root.join("store"),
                private_key,
                VerifyingKey::read(&public_file).expect("read public key"),
            )
        };

        Self {
            #[cfg(feature = "skills-sync")]
            store,
            #[cfg(feature = "skills-sync")]
            public_key,
            root,
            home,
            lock_home,
            fake_af,
            #[cfg(feature = "skills-sync")]
            private_key,
        }
    }

    fn calls_log(&self) -> String {
        let log_path = self.fake_af.parent().expect("fake dir").join("calls.log");
        fs::read_to_string(log_path).unwrap_or_default()
    }

    #[cfg(feature = "skills-sync")]
    fn publish_and_activate_skill(&self, name: &str, version: &str) {
        let dir = self.root.join(format!("src-{name}-{version}")).join(name);
        fs::create_dir_all(&dir).expect("skill dir");
        fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: Skill {name}\n---\n# {name} {version}\n"),
        )
        .expect("SKILL.md");
        run_desk_skills(&[
            "release",
            "add",
            "--store",
            path_str(&self.store),
            "--from",
            path_str(&dir),
            "--version",
            version,
        ]);
        run_desk_skills(&[
            "release",
            "sign",
            "--store",
            path_str(&self.store),
            "--skill",
            name,
            "--version",
            version,
            "--key",
            path_str(&self.private_key),
        ]);
        run_desk_skills(&[
            "channel",
            "set",
            "--store",
            path_str(&self.store),
            "--channel",
            CHANNEL,
            "--set",
            &format!("{name}@{version}"),
            "--expect-revision",
            "0",
            "--key",
            path_str(&self.private_key),
        ]);
        let sync_cfg = json!({
            "transport": "stdio",
            "command": path_str(desk_skills_bin()),
            "args": ["--store", path_str(&self.store), "--channel", CHANNEL],
            "channel": CHANNEL,
        });
        fs::write(self.home.join("skills-sync.json"), sync_cfg.to_string())
            .expect("write skills-sync.json");
    }

    fn seed_mobile_session(&self) {
        let exp =
            (Utc::now() + ChronoDuration::hours(24)).to_rfc3339_opts(SecondsFormat::Millis, true);
        let token_hash = sha256_hex("cds_mobile_boot_hold_test_token_0123456789abcdef");
        let payload = json!({
            "enabled": true,
            "port": 4317,
            "hasPassword": false,
            "devices": [
                {
                    "id": "dev-mobile-1",
                    "label": "Owner iPhone",
                    "tokenHash": token_hash,
                    "scope": "mobile:standard",
                    "boundHost": "vm.tail.ts.net",
                    "expiresAt": exp,
                }
            ]
        });
        fs::write(
            self.home.join("remote-access.json"),
            serde_json::to_string_pretty(&payload).expect("serialize remote-access.json"),
        )
        .expect("write remote-access.json");
    }

    fn seed_queued_session_and_due_routine(&self) {
        let db = DeskDb::open(&self.home.join("agentflow.db"), Some(&migrations_dir()))
            .expect("open db");
        let now_ms = Utc::now().timestamp_millis();
        let now_iso = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sessions (
                    id, role, started_by, purpose, work_key, scope, title, provider,
                    autonomy, status, cwd, root_thread_id, created_at, updated_at
                 ) VALUES (
                    'sess-queued-1', 'worker', 'user', 'test', 'wk-1', 'local', 'Queued Session',
                    'claude', 'balanced', 'queued', ?1, 'thread-1', ?2, ?2
                 )",
                params![path_str(&self.home), now_iso],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at)
                 VALUES ('sess-queued-1', 'turn-queued-1', 'thread-1', 'queued', ?1)",
                params![now_iso],
            )?;
            conn.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, policy_epoch, created_at, updated_at)
                 VALUES ('bot-sched-1', 'sched-bot', 'Sched Bot', 'specialist', 'ops', ?1, 1, ?2, ?2)",
                params!["f".repeat(64), now_ms],
            )?;
            conn.execute(
                "INSERT INTO trigger_routine_state (routine_id, state)
                 VALUES ('rt-due-1', 'enabled')",
                [],
            )?;
            Ok(())
        })
        .expect("seed queued session and due routine");
        db.close().expect("close db");
    }

    async fn spawn(&self, headless_host: bool, host_mode: HostMode) -> RunningServer {
        let config = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TEST_TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home: self.lock_home.clone(),
            data_dir: Some(self.home.clone()),
            web_dir: None,
            migrations_dir: Some(migrations_dir()),
            version: "0.7.10-test".to_string(),
            instance_id: format!("inst-{:?}", host_mode),
            headless_host,
            enable_ssh_attach: false,
            host_mode,
            resume_cmd: None,
            attach_port: None,
        };
        #[cfg(feature = "skills-sync")]
        {
            spawn_server_with_trust_anchors(
                config,
                None,
                TrustAnchors::from_keys(vec![self.public_key.clone()]),
            )
            .await
            .expect("spawn server")
        }
        #[cfg(not(feature = "skills-sync"))]
        {
            spawn_server(config, None).await.expect("spawn server")
        }
    }
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

async fn send_json_request(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect server");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("http1 handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"))
        .header("accept", "application/json");
    let payload = if let Some(val) = body {
        builder = builder.header("content-type", "application/json");
        Bytes::from(serde_json::to_vec(&val).expect("encode body"))
    } else {
        Bytes::new()
    };
    let req = builder.body(Full::new(payload)).expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let parsed: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, parsed)
}

fn seed_adopt_home(home_dir: &Path) -> (String, String, String) {
    fs::create_dir_all(home_dir.join("runner")).expect("create runner dir");
    let old_install_token = "old-install-token-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let token_path = home_dir.join("install-token");
    fs::write(&token_path, format!("{old_install_token}\n")).expect("write old token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod token");

    let old_runner_token = "old-runner-token-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let runner_lock_path = home_dir.join("runner").join("runner.json");
    fs::write(
        &runner_lock_path,
        serde_json::to_string_pretty(&json!({
            "pid": 999_999,
            "port": 4999,
            "token": old_runner_token,
            "version": "0.7.10",
            "protocolVersion": 1,
            "runnerId": "old-runner-id",
            "startedAt": "2026-11-26T00:00:00.000Z",
            "providers": [],
        }))
        .expect("encode runner lock"),
    )
    .expect("write runner lock");

    let future_exp =
        (Utc::now() + ChronoDuration::days(30)).to_rfc3339_opts(SecondsFormat::Millis, true);
    fs::write(
        home_dir.join("remote-access.json"),
        serde_json::to_string_pretty(&json!({
            "enabled": true,
            "port": 4317,
            "hasPassword": false,
            "devices": [
                {
                    "id": "dev-1",
                    "label": "iPhone",
                    "tokenHash": sha256_hex("cds_mobile_old_1"),
                    "scope": "mobile:standard",
                    "boundHost": "vm.tail.ts.net",
                    "expiresAt": future_exp,
                }
            ],
            "sessions": [
                {
                    "id": "sess-1",
                    "label": "Desktop Attach",
                    "tokenHash": sha256_hex("cds_desktop_old_1"),
                    "scope": "desktop:attach",
                    "boundHost": "127.0.0.1:4327",
                    "expiresAt": future_exp,
                },
                {
                    "id": "sess-2",
                    "label": "QA Mac",
                    "tokenHash": sha256_hex("cds_qa_old_1"),
                    "scope": "qa:node",
                    "boundHost": "vm.tail.ts.net",
                    "expiresAt": future_exp,
                }
            ]
        }))
        .expect("encode remote-access"),
    )
    .expect("write remote-access");

    let db_path = home_dir.join("agentflow.db");
    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open adopt db");
    let bot_id = "bot-adopt-1".to_string();
    let now_ms = Utc::now().timestamp_millis();
    let now_iso = "2026-11-26T00:00:00.000Z";
    let payload_sha = "a".repeat(64);
    let commit_sha = "b".repeat(40);

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, policy_epoch, created_at, updated_at)
             VALUES (?1, 'adopt-bot', 'Adopt Bot', 'specialist', 'qa-assistant', ?2, 7, ?3, ?3)",
            params![bot_id, "f".repeat(64), now_ms],
        )?;
        conn.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop', '1', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![now_ms],
        )?;
        conn.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop_epoch', '5', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![now_ms],
        )?;
        conn.execute(
            "INSERT INTO bot_approvals (
                approval_id, bot_id, run_id, action_id, action_class, reversible, tainted,
                payload_sha256, policy_epoch, status, created_at, expires_at
             ) VALUES (
                'app-pending-1', ?1, 'run-adopt-1', 'act-1', 'write_scoped', 0, 1,
                ?2, 7, 'pending', ?3, ?4
             )",
            params![bot_id, payload_sha, now_ms, now_ms + 60_000],
        )?;
        conn.execute(
            "INSERT INTO trigger_routine_state (routine_id, state)
             VALUES ('rt-adopt-1', 'enabled')",
            [],
        )?;

        conn.execute(
            "INSERT INTO qa_requests (
                request_id, project_id, af_run, card_key, commit_sha, suite_id, suite_version,
                required_platforms_json, payload_sha256, state, created_at, updated_at
             ) VALUES (
                'qa-req-draft', 'proj-1', 'run-1', 'card:1', ?1, 'p0-smoke', 'v1',
                '[\"android\"]', ?2, 'draft', ?3, ?3
             )",
            params![commit_sha, payload_sha, now_iso],
        )?;
        conn.execute(
            "INSERT INTO qa_requests (
                request_id, project_id, af_run, card_key, commit_sha, suite_id, suite_version,
                required_platforms_json, payload_sha256, state, approved_by, approved_at, created_at, updated_at
             ) VALUES (
                'qa-req-running', 'proj-1', 'run-2', 'card:2', ?1, 'p0-smoke', 'v1',
                '[\"android\",\"ios\"]', ?2, 'approved', 'desktop_owner:local', ?3, ?3, ?3
             )",
            params![commit_sha, payload_sha, now_iso],
        )?;
        conn.execute(
            "INSERT INTO qa_requests (
                request_id, project_id, af_run, card_key, commit_sha, suite_id, suite_version,
                required_platforms_json, payload_sha256, state, approved_by, approved_at, created_at, updated_at
             ) VALUES (
                'qa-req-finished', 'proj-1', 'run-3', 'card:3', ?1, 'p0-smoke', 'v1',
                '[\"android\"]', ?2, 'approved', 'desktop_owner:local', ?3, ?3, ?3
             )",
            params![commit_sha, payload_sha, now_iso],
        )?;

        conn.execute(
            "INSERT INTO qa_attempts (
                request_id, platform, attempt, cause, state, lease_id, leased_by_node_id,
                lease_granted_at, lease_expires_mono_ms, created_at, updated_at
             ) VALUES (
                'qa-req-running', 'android', 1, 'initial', 'running', 'lease-active-1', 'node-1',
                ?1, 123456, ?1, ?1
             )",
            params![now_iso],
        )?;
        conn.execute(
            "INSERT INTO qa_attempts (
                request_id, platform, attempt, cause, state, lease_id, leased_by_node_id,
                lease_granted_at, lease_expires_mono_ms, created_at, updated_at
             ) VALUES (
                'qa-req-running', 'ios', 1, 'initial', 'leased', 'lease-active-2', 'node-1',
                ?1, 123456, ?1, ?1
             )",
            params![now_iso],
        )?;
        conn.execute(
            "INSERT INTO qa_attempts (
                request_id, platform, attempt, cause, state, verdict, created_at, updated_at
             ) VALUES (
                'qa-req-finished', 'android', 1, 'initial', 'reported', 'PASS', ?1, ?1
             )",
            params![now_iso],
        )?;
        conn.execute(
            "INSERT INTO qa_job_leases (
                lease_id, request_id, platform, attempt, node_id, granted_at,
                expires_mono_ms, last_heartbeat_at, state
             ) VALUES (
                'lease-active-1', 'qa-req-running', 'android', 1, 'node-1', ?1,
                123456, ?1, 'active'
             )",
            params![now_iso],
        )?;
        conn.execute(
            "INSERT INTO qa_nodes (
                node_id, session_id, label, platforms_json, project_ids_json, state, created_at, updated_at
             ) VALUES (
                'node-1', 'sess-qa-node', 'QA Mac', '[\"android\",\"ios\"]', '[\"proj-1\"]', 'active', ?1, ?1
             )",
            params![now_iso],
        )?;
        Ok(())
    })
    .expect("seed adopt db");
    db.close().expect("close adopt db");

    (
        bot_id,
        old_install_token.to_string(),
        old_runner_token.to_string(),
    )
}

fn unexpected_boot_hold_af_calls(calls_log: &str) -> Vec<&str> {
    calls_log
        .lines()
        .filter(|line| !line.is_empty())
        .filter(|line| {
            !matches!(
                *line,
                "ARGV state-root"
                    | "ARGV --version"
                    | "ARGV capabilities --json"
                    | "ARGV --help"
                    | "ARGV review set --help"
                    | "ARGV start --help"
            )
        })
        .collect()
}

async fn wait_for_logged_af_calls(env: &TestEnv, required: &[&str], timeout: Duration) -> String {
    let deadline = Instant::now() + timeout;
    loop {
        let log = env.calls_log();
        if required
            .iter()
            .all(|needle| log.lines().any(|line| line == *needle))
            || Instant::now() >= deadline
        {
            return log;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn boot_hold_startup_matches_allowlist_suppresses_background_tasks_and_normal_resumes_sync() {
    let env = TestEnv::new("boot-hold-allowlist");
    #[cfg(feature = "skills-sync")]
    env.publish_and_activate_skill("alpha", "1.0.0");
    env.seed_mobile_session();
    env.seed_queued_session_and_due_routine();

    let server = env.spawn(true, HostMode::BootHold).await;

    assert_eq!(
        server.executed_startup_steps(),
        BOOT_HOLD_ALLOWED_STARTUP_STEPS,
        "boot-hold executed steps must equal exact allowlist"
    );
    for forbidden in NORMAL_ONLY_STARTUP_STEPS {
        assert!(
            !server.executed_startup_steps().contains(forbidden),
            "boot-hold must not run {forbidden:?}"
        );
    }
    assert!(
        !server.has_qa_browser(),
        "QaBrowserManager must not start in boot-hold"
    );
    assert_eq!(
        server.mobile_session_count(),
        1,
        "mobile sessions must still load in boot-hold"
    );
    assert!(
        env.home.join("server.json").is_file(),
        "server.json must be written in boot-hold"
    );

    let boot_hold_calls = wait_for_logged_af_calls(
        &env,
        &["ARGV --version", "ARGV capabilities --json"],
        Duration::from_secs(5),
    )
    .await;
    let unexpected_boot_hold_calls = unexpected_boot_hold_af_calls(&boot_hold_calls);
    assert!(
        unexpected_boot_hold_calls.is_empty(),
        "boot-hold must only allow read-only af capability probes (state-root, --version, capabilities --json, --help fallbacks); unexpected={unexpected_boot_hold_calls:?} all={boot_hold_calls}"
    );
    assert_eq!(
        unexpected_boot_hold_af_calls(
            "ARGV state-root\nARGV --version\nARGV capabilities --json\nARGV --help\nARGV review set --help\nARGV start --help\nARGV skill user put alpha\nARGV start --provider claude\n"
        ),
        vec!["ARGV skill user put alpha", "ARGV start --provider claude"]
    );
    assert_eq!(
        server.active_turn_count(),
        0,
        "queued sessions must not auto-start in boot-hold"
    );

    #[cfg(feature = "skills-sync")]
    {
        let (status_code, status_body) =
            send_json_request(server.port(), Method::GET, "/api/skills/sync/status", None).await;
        assert_eq!(status_code, StatusCode::OK);
        assert_eq!(status_body["channel"], CHANNEL);

        let (prop_code, _prop_body) = send_json_request(
            server.port(),
            Method::GET,
            "/api/skills/sync/proposals",
            None,
        )
        .await;
        assert_eq!(prop_code, StatusCode::OK);

        let (run_code, run_body) =
            send_json_request(server.port(), Method::POST, "/api/skills/sync/run", None).await;
        assert_eq!(run_code, StatusCode::CONFLICT);
        assert_eq!(run_body["error"]["code"], "host_boot_hold");

        let (trust_code, trust_body) = send_json_request(
            server.port(),
            Method::POST,
            "/api/skills/sync/trust-key",
            Some(json!({"keyId": "k1", "human": true})),
        )
        .await;
        assert_eq!(trust_code, StatusCode::CONFLICT);
        assert_eq!(trust_body["error"]["code"], "host_boot_hold");
    }

    #[cfg(not(feature = "skills-sync"))]
    {
        for (method, path, body) in [
            (Method::GET, "/api/skills/sync/status", None),
            (Method::GET, "/api/skills/sync/proposals", None),
            (Method::POST, "/api/skills/sync/run", None),
            (
                Method::POST,
                "/api/skills/sync/trust-key",
                Some(json!({"keyId": "k1", "human": true})),
            ),
        ] {
            let (code, resp) = send_json_request(server.port(), method, path, body).await;
            assert_eq!(code, StatusCode::NOT_FOUND, "path={path}");
            assert_eq!(resp["error"]["code"], "feature_disabled", "path={path}");
        }
    }

    let (host_code, host_body) =
        send_json_request(server.port(), Method::GET, "/api/host/status", None).await;
    assert_eq!(host_code, StatusCode::OK);
    assert_eq!(host_body["mode"], "boot-hold");
    assert_eq!(host_body["canResume"], true);
    assert_eq!(host_body["headlessHost"], true);

    let (snap_code, snap_body) =
        send_json_request(server.port(), Method::GET, "/api/snapshot", None).await;
    assert_eq!(snap_code, StatusCode::OK);
    assert!(snap_body.get("capabilities").is_some(), "{snap_body}");
    let after_snap_calls = wait_for_logged_af_calls(
        &env,
        &["ARGV --version", "ARGV capabilities --json"],
        Duration::from_secs(5),
    )
    .await;
    let unexpected_after_snap = unexpected_boot_hold_af_calls(&after_snap_calls);
    assert!(
        unexpected_after_snap.is_empty(),
        "GET /api/snapshot in boot-hold must only invoke read-only probes; unexpected={unexpected_after_snap:?} all={after_snap_calls}"
    );
    assert!(
        after_snap_calls
            .lines()
            .any(|line| line == "ARGV --version")
            && after_snap_calls
                .lines()
                .any(|line| line == "ARGV capabilities --json"),
        "fake af must log read-only probes without suppressing them; all={after_snap_calls}"
    );

    server.shutdown().await;

    let after_shutdown_calls = env.calls_log();
    let unexpected_after_shutdown = unexpected_boot_hold_af_calls(&after_shutdown_calls);
    assert!(
        unexpected_after_shutdown.is_empty(),
        "boot-hold must not invoke any other af command before shutdown completes; unexpected={unexpected_after_shutdown:?} all={after_shutdown_calls}"
    );

    let db_check = Connection::open_with_flags(
        env.home.join("agentflow.db"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .expect("open db readonly");
    let turn_status: String = db_check
        .query_row(
            "SELECT status FROM turns WHERE session_id = 'sess-queued-1' AND id = 'turn-queued-1'",
            [],
            |r| r.get(0),
        )
        .expect("read queued turn");
    assert_eq!(turn_status, "queued");
    let run_count: i64 = db_check
        .query_row("SELECT COUNT(*) FROM bot_runs", [], |r| r.get(0))
        .expect("count bot_runs");
    assert_eq!(
        run_count, 0,
        "routine scheduler must not create runs in boot-hold"
    );
    drop(db_check);

    let normal_server = env.spawn(true, HostMode::Normal).await;
    assert!(normal_server.has_qa_browser());
    #[cfg(feature = "skills-sync")]
    assert!(
        normal_server
            .executed_startup_steps()
            .contains(&StartupStep::SpawnSkillsSyncLoop)
    );
    assert!(
        normal_server
            .executed_startup_steps()
            .contains(&StartupStep::SpawnRoutineScheduler)
    );
    assert!(
        normal_server
            .executed_startup_steps()
            .contains(&StartupStep::StartQaBrowser)
    );

    #[cfg(feature = "skills-sync")]
    {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if env.calls_log().contains("skill user put alpha") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            env.calls_log().contains("skill user put alpha"),
            "normal mode must spawn skills_sync loop and apply alpha; calls={}",
            env.calls_log()
        );
    }
    #[cfg(not(feature = "skills-sync"))]
    assert!(
        unexpected_boot_hold_af_calls(&env.calls_log()).is_empty(),
        "unexpected af calls without skills-sync feature: {}",
        env.calls_log()
    );
    normal_server.shutdown().await;
}

#[tokio::test]
async fn boot_hold_capability_help_fallback_runs_only_readonly_probes() {
    let env = TestEnv::new("boot-hold-help-fallback");
    fs::write(
        env.fake_af.parent().expect("fake dir").join("empty-caps"),
        "1",
    )
    .expect("enable empty-caps");
    let server = env.spawn(true, HostMode::BootHold).await;

    let logged = wait_for_logged_af_calls(
        &env,
        &[
            "ARGV --version",
            "ARGV capabilities --json",
            "ARGV --help",
            "ARGV review set --help",
            "ARGV start --help",
        ],
        Duration::from_secs(5),
    )
    .await;
    for required in [
        "ARGV --version",
        "ARGV capabilities --json",
        "ARGV --help",
        "ARGV review set --help",
        "ARGV start --help",
    ] {
        assert!(
            logged.lines().any(|line| line == required),
            "expected read-only fallback probe {required:?}; all={logged}"
        );
    }
    let unexpected = unexpected_boot_hold_af_calls(&logged);
    assert!(
        unexpected.is_empty(),
        "boot-hold fallback must only invoke read-only probes; unexpected={unexpected:?} all={logged}"
    );

    let (snap_code, snap_body) =
        send_json_request(server.port(), Method::GET, "/api/snapshot", None).await;
    assert_eq!(snap_code, StatusCode::OK);
    assert!(snap_body.get("capabilities").is_some(), "{snap_body}");
    server.shutdown().await;
}

#[tokio::test]
async fn non_headless_local_mac_normal_startup_behavior_unchanged() {
    let env = TestEnv::new("local-mac-normal");
    let server = env.spawn(false, HostMode::Normal).await;
    assert_eq!(server.current_host_mode(), HostMode::Normal);
    assert!(server.has_qa_browser());
    for required in [
        StartupStep::WriteServerJson,
        StartupStep::LoadMobileSessions,
        StartupStep::ReconcileTailscaleServe,
        StartupStep::StartQaBrowser,
        StartupStep::SpawnRoutineScheduler,
    ] {
        assert!(
            server.executed_startup_steps().contains(&required),
            "local mac normal startup missing {required:?}"
        );
    }
    #[cfg(feature = "skills-sync")]
    for required in [
        StartupStep::BuildSkillsSync,
        StartupStep::SpawnSkillsSyncLoop,
    ] {
        assert!(
            server.executed_startup_steps().contains(&required),
            "skills-sync normal startup missing {required:?}"
        );
    }
    #[cfg(not(feature = "skills-sync"))]
    for omitted in [
        StartupStep::BuildSkillsSync,
        StartupStep::SpawnSkillsSyncLoop,
    ] {
        assert!(
            !server.executed_startup_steps().contains(&omitted),
            "default startup must not run {omitted:?}"
        );
    }
    server.shutdown().await;
}

#[test]
fn adopt_refuses_when_server_lock_held() {
    let env = TestEnv::new("adopt-lock-held");
    seed_adopt_home(&env.home);
    let _lock = DeskServerLock::acquire(&env.home).expect("acquire server lock");

    let err = adopt_restored_host(AdoptRestoredHostOptions::new(
        env.home.clone(),
        Some(AdoptGlobalHold {
            mode: Some("pause".to_string()),
            drained: Some(true),
        }),
    ))
    .expect_err("must refuse when server lock is held");
    assert_eq!(err.code, HostAdoptErrorCode::ServerLockHeld);
}

#[test]
fn adopt_refuses_when_global_hold_not_drained() {
    let env = TestEnv::new("adopt-hold-not-drained");
    seed_adopt_home(&env.home);

    let invalid_holds = [
        None,
        Some(AdoptGlobalHold {
            mode: None,
            drained: None,
        }),
        Some(AdoptGlobalHold {
            mode: Some("pause".to_string()),
            drained: Some(false),
        }),
        Some(AdoptGlobalHold {
            mode: Some("cancel".to_string()),
            drained: Some(true),
        }),
        Some(AdoptGlobalHold {
            mode: Some("pause".to_string()),
            drained: None,
        }),
    ];

    for hold in invalid_holds {
        let err = adopt_restored_host(AdoptRestoredHostOptions::new(env.home.clone(), hold))
            .expect_err("must refuse invalid global hold");
        assert_eq!(err.code, HostAdoptErrorCode::GlobalHoldNotDrained);
    }
}

#[test]
fn adopt_enospc_leaves_adopting_and_db_intact_and_retry_succeeds_idempotently() {
    let env = TestEnv::new("adopt-enospc-retry");
    let mode_file = env.root.join("mode");
    fs::write(&mode_file, "adopting\n").expect("write mode adopting");
    let (bot_id, old_install_token, old_runner_token) = seed_adopt_home(&env.home);
    let db_path = env.home.join("agentflow.db");
    let original_db_hash = sha256_file(&db_path);

    let mut failing_opts = AdoptRestoredHostOptions::new(
        env.home.clone(),
        Some(AdoptGlobalHold {
            mode: Some("pause".to_string()),
            drained: Some(true),
        }),
    );
    failing_opts.mode_file = Some(mode_file.clone());
    failing_opts.on_before_stage_commit = Some(Box::new(|_| {
        Err("ENOSPC: no space left on device".to_string())
    }));

    let err = adopt_restored_host(failing_opts).expect_err("must fail on simulated ENOSPC");
    assert_eq!(err.code, HostAdoptErrorCode::AdoptStagingFailed);
    assert!(err.message.contains("ENOSPC"));

    assert_eq!(
        fs::read_to_string(&mode_file).expect("read mode").trim(),
        "adopting"
    );
    assert_eq!(sha256_file(&db_path), original_db_hash);
    assert_eq!(
        fs::read_to_string(env.home.join("install-token"))
            .expect("read token")
            .trim(),
        old_install_token
    );
    assert!(!env.home.join("desk.server.lock").exists());

    let mut retry_opts = AdoptRestoredHostOptions::new(
        env.home.clone(),
        Some(AdoptGlobalHold {
            mode: Some("pause".to_string()),
            drained: Some(true),
        }),
    );
    retry_opts.mode_file = Some(mode_file.clone());
    retry_opts.min_policy_epochs.insert(bot_id.clone(), 12);
    retry_opts.min_estop_active = true;
    retry_opts.min_estop_epoch = 9;

    let res = adopt_restored_host(retry_opts).expect("retry adopt must succeed");
    assert!(res.ok);
    assert_eq!(res.mode, HostMode::BootHold);
    assert!(res.install_token_reissued);
    assert!(res.runner_token_reissued);
    assert_eq!(res.sessions_wiped, 3);
    assert_eq!(
        fs::read_to_string(&mode_file).expect("read mode").trim(),
        "boot-hold"
    );

    let new_install_token = fs::read_to_string(env.home.join("install-token"))
        .expect("read new token")
        .trim()
        .to_string();
    assert_ne!(new_install_token, old_install_token);
    assert!(new_install_token.len() >= 32);
    assert!(!new_install_token.starts_with("cds_"));

    let runner_json: Value = serde_json::from_str(
        &fs::read_to_string(env.home.join("runner").join("runner.json")).expect("read runner"),
    )
    .expect("parse runner");
    let new_runner_token = runner_json["token"].as_str().expect("runner token");
    assert_ne!(new_runner_token, old_runner_token);
    assert!(new_runner_token.len() >= 32);

    let remote_json: Value = serde_json::from_str(
        &fs::read_to_string(env.home.join("remote-access.json")).expect("read remote-access"),
    )
    .expect("parse remote-access");
    assert_eq!(remote_json["devices"].as_array().expect("devices").len(), 0);
    assert_eq!(
        remote_json["sessions"].as_array().expect("sessions").len(),
        0
    );

    let verify = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("open sanitized db");
    let policy_epoch: i64 = verify
        .query_row(
            "SELECT policy_epoch FROM bots WHERE bot_id = ?1",
            [&bot_id],
            |r| r.get(0),
        )
        .expect("read bot epoch");
    assert!(policy_epoch > 12, "expected > 12, got {policy_epoch}");

    let estop_val: String = verify
        .query_row(
            "SELECT value FROM desk_flags WHERE key = 'estop'",
            [],
            |r| r.get(0),
        )
        .expect("read estop");
    assert_eq!(estop_val, "1");

    let estop_epoch: i64 = verify
        .query_row(
            "SELECT value FROM desk_flags WHERE key = 'estop_epoch'",
            [],
            |r| r.get::<_, String>(0),
        )
        .expect("read estop_epoch")
        .parse()
        .expect("parse estop_epoch");
    assert!(estop_epoch > 9, "expected > 9, got {estop_epoch}");

    let (android_state, android_verdict, android_lease): (String, Option<String>, Option<String>) =
        verify
            .query_row(
                "SELECT state, verdict, lease_id FROM qa_attempts WHERE request_id = 'qa-req-running' AND platform = 'android' AND attempt = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .expect("read android attempt");
    assert_eq!(android_state, "unknown");
    assert_eq!(android_verdict.as_deref(), Some("unknown"));
    assert!(android_lease.is_none());

    let (finished_state, finished_verdict): (String, Option<String>) = verify
        .query_row(
            "SELECT state, verdict FROM qa_attempts WHERE request_id = 'qa-req-finished' AND platform = 'android' AND attempt = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("read finished attempt");
    assert_eq!(finished_state, "reported");
    assert_eq!(finished_verdict.as_deref(), Some("PASS"));

    let lease_state: String = verify
        .query_row(
            "SELECT state FROM qa_job_leases WHERE lease_id = 'lease-active-1'",
            [],
            |r| r.get(0),
        )
        .expect("read lease");
    assert_eq!(lease_state, "released");

    let draft_state: String = verify
        .query_row(
            "SELECT state FROM qa_requests WHERE request_id = 'qa-req-draft'",
            [],
            |r| r.get(0),
        )
        .expect("read draft req");
    assert_eq!(draft_state, "closed");

    let node_state: String = verify
        .query_row(
            "SELECT state FROM qa_nodes WHERE node_id = 'node-1'",
            [],
            |r| r.get(0),
        )
        .expect("read qa node");
    assert_eq!(node_state, "revoked");

    let approval_status: String = verify
        .query_row(
            "SELECT status FROM bot_approvals WHERE approval_id = 'app-pending-1'",
            [],
            |r| r.get(0),
        )
        .expect("read bot approval");
    assert_eq!(approval_status, "void");

    let routine_state: String = verify
        .query_row(
            "SELECT state FROM trigger_routine_state WHERE routine_id = 'rt-adopt-1'",
            [],
            |r| r.get(0),
        )
        .expect("read routine");
    assert_eq!(routine_state, "paused");
    drop(verify);

    fs::write(&mode_file, "adopting\n").expect("reset adopting");
    let mut second_opts = AdoptRestoredHostOptions::new(
        env.home.clone(),
        Some(AdoptGlobalHold {
            mode: Some("pause".to_string()),
            drained: Some(true),
        }),
    );
    second_opts.mode_file = Some(mode_file.clone());
    let second_res = adopt_restored_host(second_opts).expect("idempotent second adopt");
    assert_eq!(second_res.mode, HostMode::BootHold);
    assert_eq!(
        fs::read_to_string(&mode_file).expect("read mode").trim(),
        "boot-hold"
    );
}

#[test]
fn adopt_preserves_estop_and_monotonic_policy_epoch_and_sanitizes_runtime_state() {
    let env = TestEnv::new("adopt-monotonic");
    let (bot_id, _, _) = seed_adopt_home(&env.home);
    Connection::open(env.home.join("agentflow.db"))
        .expect("open db")
        .execute(
            "INSERT INTO af_attach_worker_sessions \
             (run_id, owner_session_id, provider, state, supervisor_pid, supervisor_pgid, created_at, updated_at) \
             VALUES ('run-1', 'session-1', 'claude', 'ended', 4242, 4242, 't', 't')",
            [],
        )
        .expect("seed finished attach worker");
    let runtime_state_path = env.home.join("bot-runtime-state.json");
    fs::write(
        &runtime_state_path,
        serde_json::to_string_pretty(&json!({
            "bots": [{ "botId": bot_id, "policyEpoch": 4 }],
            "approvals": [{ "approvalId": "a1", "status": "pending" }],
            "tickets": [{ "ticketId": "t1", "status": "pending" }],
            "vaultUses": [{ "useId": "v1", "status": "claimed" }],
            "routines": [{ "routineId": "r1", "status": "active" }],
        }))
        .expect("encode runtime state"),
    )
    .expect("write runtime state");

    let mut min_epochs = BTreeMap::new();
    min_epochs.insert(bot_id.clone(), 15);
    let mut opts = AdoptRestoredHostOptions::new(
        env.home.clone(),
        Some(AdoptGlobalHold {
            mode: Some("pause".to_string()),
            drained: Some(true),
        }),
    );
    opts.min_policy_epochs = min_epochs;
    opts.min_estop_active = false;
    opts.min_estop_epoch = 2;

    let res = adopt_restored_host(opts).expect("adopt must succeed");
    assert!(res.ok);

    let sanitized: Value =
        serde_json::from_str(&fs::read_to_string(&runtime_state_path).expect("read runtime state"))
            .expect("parse runtime state");
    assert_eq!(sanitized["bots"][0]["policyEpoch"], 16);
    assert_eq!(sanitized["approvals"][0]["status"], "void");
    assert_eq!(sanitized["tickets"][0]["status"], "void");
    assert_eq!(sanitized["vaultUses"][0]["status"], "uncertain");
    assert_eq!(sanitized["routines"][0]["status"], "paused");

    let verify = Connection::open_with_flags(
        env.home.join("agentflow.db"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .expect("open db");
    let estop_val: String = verify
        .query_row(
            "SELECT value FROM desk_flags WHERE key = 'estop'",
            [],
            |r| r.get(0),
        )
        .expect("read estop");
    assert_eq!(estop_val, "1", "estop must never be lowered");
    let estop_epoch: i64 = verify
        .query_row(
            "SELECT value FROM desk_flags WHERE key = 'estop_epoch'",
            [],
            |r| r.get::<_, String>(0),
        )
        .expect("read estop_epoch")
        .parse()
        .expect("parse estop_epoch");
    assert!(estop_epoch >= 6, "estop_epoch must never decrease");
    let attach_workers: i64 = verify
        .query_row("SELECT COUNT(*) FROM af_attach_worker_sessions", [], |r| {
            r.get(0)
        })
        .expect("count attach workers");
    assert_eq!(
        attach_workers, 0,
        "another host's finished workers must not survive"
    );
}

#[test]
fn adopt_removes_stale_server_json_when_no_exclusive_lock() {
    let env = TestEnv::new("adopt-stale-server-json");
    let mode_file = env.root.join("mode");
    fs::write(&mode_file, "adopting\n").expect("write mode");
    seed_adopt_home(&env.home);
    let server_json = env.home.join("server.json");
    fs::write(
        &server_json,
        json!({"pid": 999_999_999, "port": 4317, "version": "0.7.10"}).to_string(),
    )
    .expect("write stale server.json");

    let mut opts = AdoptRestoredHostOptions::new(
        env.home.clone(),
        Some(AdoptGlobalHold {
            mode: Some("pause".to_string()),
            drained: Some(true),
        }),
    );
    opts.mode_file = Some(mode_file.clone());

    let res = adopt_restored_host(opts).expect("adopt must succeed");
    assert_eq!(res.mode, HostMode::BootHold);
    assert!(!server_json.exists(), "stale server.json must be removed");
}

#[test]
fn adopt_refuses_when_separate_lock_home_is_held() {
    let env = TestEnv::new("adopt-separate-lock-home");
    seed_adopt_home(&env.home);
    let _server_lock = DeskServerLock::acquire(&env.lock_home).expect("acquire lock_home lock");

    let mut opts = AdoptRestoredHostOptions::new(
        env.home.clone(),
        Some(AdoptGlobalHold {
            mode: Some("pause".to_string()),
            drained: Some(true),
        }),
    );
    opts.lock_home = Some(env.lock_home.clone());

    let err = adopt_restored_host(opts)
        .expect_err("must refuse adopt when separate lock_home is held by live server");
    assert_eq!(err.code, HostAdoptErrorCode::ServerLockHeld);
}

#[test]
fn adopt_wal_uncheckpointed_frames_are_captured_sanitized_and_cleared_before_commit() {
    let env = TestEnv::new("adopt-wal-sidecars");
    let mode_file = env.root.join("mode");
    fs::write(&mode_file, "adopting\n").expect("write mode");
    let (bot_id, _, _) = seed_adopt_home(&env.home);
    let db_path = env.home.join("agentflow.db");

    {
        let conn = Connection::open(&db_path).expect("open wal db");
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA wal_autocheckpoint = 0;",
        )
        .expect("enable wal without autocheckpoint");
        let now_ms = Utc::now().timestamp_millis();
        conn.execute(
            "UPDATE bots SET policy_epoch = 20 WHERE bot_id = ?1",
            params![bot_id],
        )
        .expect("bump epoch in wal");
        conn.execute(
            "INSERT INTO bot_approvals (
                approval_id, bot_id, run_id, action_id, action_class, reversible, tainted,
                payload_sha256, policy_epoch, status, created_at, expires_at
             ) VALUES (
                'app-wal-only', ?1, 'run-wal', 'act-wal', 'write_scoped', 0, 1,
                ?2, 20, 'pending', ?3, ?4
             )",
            params![bot_id, "c".repeat(64), now_ms, now_ms + 60_000],
        )
        .expect("insert wal-only pending approval");

        let wal_path = env.home.join("agentflow.db-wal");
        assert!(wal_path.is_file(), "WAL file must exist before adopt");
        let wal_bytes = fs::read(&wal_path).expect("read wal bytes");
        assert!(
            !wal_bytes.is_empty(),
            "WAL must contain uncheckpointed frames"
        );

        drop(conn);
        fs::write(&wal_path, &wal_bytes).expect("preserve uncheckpointed WAL frames");
    }

    let mut opts = AdoptRestoredHostOptions::new(
        env.home.clone(),
        Some(AdoptGlobalHold {
            mode: Some("pause".to_string()),
            drained: Some(true),
        }),
    );
    opts.mode_file = Some(mode_file.clone());

    let res = adopt_restored_host(opts).expect("adopt WAL db must succeed");
    assert_eq!(res.mode, HostMode::BootHold);
    assert!(!env.home.join("agentflow.db-wal").exists());
    assert!(!env.home.join("agentflow.db-shm").exists());
    assert!(!env.home.join("agentflow.db-journal").exists());

    let verify =
        Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY).expect("open db");
    let epoch: i64 = verify
        .query_row(
            "SELECT policy_epoch FROM bots WHERE bot_id = ?1",
            [&bot_id],
            |r| r.get(0),
        )
        .expect("read policy_epoch");
    assert!(
        epoch >= 21,
        "WAL epoch 20 must be preserved and bumped, got {epoch}"
    );
    let open_approvals: i64 = verify
        .query_row(
            "SELECT COUNT(*) FROM bot_approvals WHERE status IN ('pending', 'approved')",
            [],
            |r| r.get(0),
        )
        .expect("count open approvals");
    assert_eq!(open_approvals, 0, "WAL approval must be sanitized to void");
}

#[test]
fn adopt_preserves_corrupt_remote_access_backup_and_fails_on_corrupt_runner_lock() {
    let env = TestEnv::new("adopt-corrupt-files");
    seed_adopt_home(&env.home);
    let corrupt_remote = b"{not valid json!!!";
    fs::write(env.home.join("remote-access.json"), corrupt_remote).expect("write corrupt remote");

    let mut opts = AdoptRestoredHostOptions::new(
        env.home.clone(),
        Some(AdoptGlobalHold {
            mode: Some("pause".to_string()),
            drained: Some(true),
        }),
    );
    opts.now_ms = Some(1_796_000_000_000);

    let res = adopt_restored_host(opts).expect("adopt must preserve corrupt remote-access backup");
    let backup_path = res
        .remote_access_reset_backup
        .expect("must report backup path for corrupt remote-access.json");
    assert!(backup_path.is_file());
    assert_eq!(fs::read(&backup_path).expect("read backup"), corrupt_remote);
    let mode = fs::metadata(&backup_path)
        .expect("backup metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);

    let reset_remote: Value = serde_json::from_str(
        &fs::read_to_string(env.home.join("remote-access.json")).expect("read reset remote"),
    )
    .expect("parse reset remote");
    assert_eq!(reset_remote["enabled"], false);
    assert_eq!(
        reset_remote["devices"].as_array().expect("devices").len(),
        0
    );
    assert_eq!(
        reset_remote["sessions"].as_array().expect("sessions").len(),
        0
    );

    fs::write(
        env.home.join("runner").join("runner.json"),
        "{corrupt runner",
    )
    .expect("write corrupt runner");
    let err = adopt_restored_host(AdoptRestoredHostOptions::new(
        env.home.clone(),
        Some(AdoptGlobalHold {
            mode: Some("pause".to_string()),
            drained: Some(true),
        }),
    ))
    .expect_err("corrupt runner.json must fail fast instead of being silently swallowed");
    assert_eq!(err.code, HostAdoptErrorCode::AdoptStagingFailed);
}

fn seed_d2_recovery_rows(db_path: &Path, bot_id: &str, old_ts: i64) {
    let conn = Connection::open(db_path).expect("open d2 db");
    let sha = "d".repeat(64);
    conn.execute(
        "INSERT INTO bot_runs (
            run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling,
            policy_epoch, state, token_budget, created_at, updated_at
         ) VALUES (
            'run-d2-1', ?1, 'research', 'chain-d2-1', 'owner', 0, 1,
            7, 'RUNNING', 1000, ?2, ?2
         )",
        params![bot_id, old_ts],
    )
    .expect("insert bot_run");
    conn.execute(
        "INSERT INTO bot_runs (
            run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling,
            policy_epoch, state, token_budget, created_at, updated_at
         ) VALUES (
            'run-d2-2', ?1, 'research', 'chain-d2-2', 'owner', 0, 1,
            7, 'RUNNING', 1000, ?2, ?2
         )",
        params![bot_id, old_ts],
    )
    .expect("insert second bot_run");
    conn.execute(
        "INSERT INTO p4_rooms (
            room_id, name, mode, state, turn_owner, turn_seq, turn_deadline, policy_epoch,
            max_hops, chain_token_budget, active_chain_id, active_turn_body,
            active_turn_envelope_xml, pending_bot_id, pending_from_bot_id,
            pending_delivery_body, pending_delivery_envelope_xml, pending_is_lease_retry,
            pending_pipeline_targets_json, pending_pipeline_index, standup_next_index,
            lease_retry_count, interrupt_requested, ingress_queue_json,
            recent_route_timestamps_json
         ) VALUES (
            'room-d2-1', 'D2 Room', 'pipeline', 'TURN_ACTIVE', ?1, 3, ?2, 4,
            5, 2000, 'chain-room-1', 'SECRET_BODY_SENTINEL_9911',
            '<env>SECRET_BODY_SENTINEL_9911</env>', ?1, 'bot-sender-1',
            'SECRET_PENDING_BODY_9911', '<env>SECRET_PENDING_BODY_9911</env>', 0,
            '[\"bot-next\"]', 1, 0,
            0, 0, '[{\"body\":\"SECRET_QUEUE_BODY_9911\"}]',
            '[]'
         )",
        params![bot_id, old_ts + 60_000],
    )
    .expect("insert p4_room");
    conn.execute(
        "INSERT INTO bot_external_effects (
            effect_id, bot_id, run_id, slot_index, kind, state, account_id, target_channel,
            approved_intent_sha256, artifact_sha256, estimated_cost_micros,
            pending_cost_micros, confirmed_cost_micros, updated_at
         ) VALUES (
            'eff-res-1', ?1, 'run-d2-1', 0, 'publish', 'reserved', 'acc-1', 'chan-1',
            ?2, ?2, 500, 300, 200, ?3
         )",
        params![bot_id, sha, old_ts],
    )
    .expect("insert reserved effect");
    conn.execute(
        "INSERT INTO bot_external_effects (
            effect_id, bot_id, run_id, slot_index, kind, state, account_id, target_channel,
            approved_intent_sha256, artifact_sha256, estimated_cost_micros,
            pending_cost_micros, confirmed_cost_micros, updated_at
         ) VALUES (
            'eff-sub-1', ?1, 'run-d2-1', 1, 'publish', 'submitted', 'acc-1', 'chan-1',
            ?2, ?2, 500, 400, 0, ?3
         )",
        params![bot_id, sha, old_ts],
    )
    .expect("insert submitted effect");
    conn.execute(
        "INSERT INTO bot_occurrences (
            occurrence_id, bot_id, routine_id, routine_rev, source, external_key,
            taint, authority_ceiling, run_id, state, payload_json, created_at, updated_at
         ) VALUES (
            'occ-d2-1', ?1, 'rt-adopt-1', 1, 'schedule', 'ext-1',
            0, 1, 'run-d2-1', 'claimed', '{\"secret\":\"OCC_SECRET_9911\"}', ?2, ?2
         )",
        params![bot_id, old_ts],
    )
    .expect("insert claimed occurrence");
    conn.execute(
        "INSERT INTO bot_occurrences (
            occurrence_id, bot_id, routine_id, routine_rev, source, external_key,
            taint, authority_ceiling, run_id, state, payload_json, created_at, updated_at
         ) VALUES (
            'occ-d2-2', ?1, 'rt-adopt-1', 1, 'schedule', 'ext-2',
            0, 1, 'run-d2-2', 'failed', '{}', ?2, ?2
         )",
        params![bot_id, old_ts],
    )
    .expect("insert failed occurrence");
    conn.execute(
        "INSERT INTO bot_outbox_deliveries (
            delivery_id, occurrence_id, consumer_lease_owner, lease_until,
            state, created_at, updated_at
         ) VALUES (
            'del-d2-1', 'occ-d2-1', 'worker-a', ?1, 'claimed', ?2, ?2
         )",
        params![old_ts + 30_000, old_ts],
    )
    .expect("insert claimed delivery");
    conn.execute(
        "INSERT INTO bot_outbox_deliveries (
            delivery_id, occurrence_id, consumer_lease_owner, lease_until,
            state, created_at, updated_at
         ) VALUES (
            'del-d2-2', 'occ-d2-2', 'worker-stale', ?1, 'failed', ?2, ?2
         )",
        params![old_ts + 30_000, old_ts],
    )
    .expect("insert stale failed delivery");
    conn.execute(
        "INSERT INTO bot_mcp_tasks (
            server_id, task_id, bot_id, run_id, step_id, tool_name, route_mode,
            protocol_version, status, effective_poll_interval_ms, next_poll_at,
            send_intent_state, created_at, updated_at
         ) VALUES (
            'srv-1', 'task-d2-1', ?1, 'run-d2-1', 'step-1', 'tool-1', 'native',
            '2025-11-25', 'working', 500, ?2, 'pending', ?2, ?2
         )",
        params![bot_id, old_ts],
    )
    .expect("insert bot_mcp_task");
}

type RestoredRoomRow = (
    String,
    i64,
    Option<String>,
    Option<i64>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
    i64,
    String,
);

#[test]
fn adopt_sanitizes_and_verifies_d2_tables_zero_replay_and_atomic_rollback() {
    let old_ts = 1_700_000_000_000i64;
    let now_ms = 1_796_000_000_000i64;

    let env_ok = TestEnv::new("adopt-d2-ok");
    let (bot_id, _, _) = seed_adopt_home(&env_ok.home);
    let db_ok = env_ok.home.join("agentflow.db");
    seed_d2_recovery_rows(&db_ok, &bot_id, old_ts);

    let mut opts_ok = AdoptRestoredHostOptions::new(
        env_ok.home.clone(),
        Some(AdoptGlobalHold {
            mode: Some("pause".to_string()),
            drained: Some(true),
        }),
    );
    opts_ok.now_ms = Some(now_ms);
    let res = adopt_restored_host(opts_ok).expect("d2 adopt must succeed");
    assert!(res.ok);

    let verify =
        Connection::open_with_flags(&db_ok, OpenFlags::SQLITE_OPEN_READ_ONLY).expect("open db");
    let (
        room_state,
        room_epoch,
        turn_owner,
        turn_deadline,
        active_chain_id,
        active_turn_body,
        active_turn_envelope_xml,
        pending_bot_id,
        pending_from_bot_id,
        pending_delivery_body,
        pending_delivery_envelope_xml,
        pending_pipeline_targets_json,
        pending_pipeline_index,
        ingress_queue_json,
    ): RestoredRoomRow = verify
        .query_row(
            "SELECT state, policy_epoch, turn_owner, turn_deadline, active_chain_id,
                    active_turn_body, active_turn_envelope_xml, pending_bot_id,
                    pending_from_bot_id, pending_delivery_body, pending_delivery_envelope_xml,
                    pending_pipeline_targets_json, pending_pipeline_index, ingress_queue_json
             FROM p4_rooms WHERE room_id = 'room-d2-1'",
            [],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                    r.get(10)?,
                    r.get(11)?,
                    r.get(12)?,
                    r.get(13)?,
                ))
            },
        )
        .expect("query p4_rooms");
    assert_eq!(room_state, "ESTOPPED");
    assert_eq!(room_epoch, 5);
    assert!(turn_owner.is_none());
    assert!(turn_deadline.is_none());
    assert!(active_chain_id.is_none());
    assert!(active_turn_body.is_none());
    assert!(active_turn_envelope_xml.is_none());
    assert!(pending_bot_id.is_none());
    assert!(pending_from_bot_id.is_none());
    assert!(pending_delivery_body.is_none());
    assert!(pending_delivery_envelope_xml.is_none());
    assert_eq!(pending_pipeline_targets_json, "[]");
    assert_eq!(pending_pipeline_index, 0);
    assert_eq!(ingress_queue_json, "[]");

    let (eff_state, pending_cost, confirmed_cost, eff_updated): (String, i64, i64, i64) = verify
        .query_row(
            "SELECT state, pending_cost_micros, confirmed_cost_micros, updated_at
             FROM bot_external_effects WHERE effect_id = 'eff-res-1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .expect("query eff-res-1");
    assert_eq!(eff_state, "released");
    assert_eq!(pending_cost, 0);
    assert_eq!(confirmed_cost, 0);
    assert_eq!(eff_updated, now_ms);

    let (sub_state, sub_updated): (String, i64) = verify
        .query_row(
            "SELECT state, updated_at FROM bot_external_effects WHERE effect_id = 'eff-sub-1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("query eff-sub-1");
    assert_eq!(sub_state, "uncertain");
    assert_eq!(sub_updated, now_ms);

    let (occ_state, occ_updated): (String, i64) = verify
        .query_row(
            "SELECT state, updated_at FROM bot_occurrences WHERE occurrence_id = 'occ-d2-1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("query occ-d2-1");
    assert_eq!(occ_state, "failed");
    assert_eq!(occ_updated, now_ms);

    for del_id in ["del-d2-1", "del-d2-2"] {
        let (owner, until, state, updated): (Option<String>, Option<i64>, String, i64) = verify
            .query_row(
                "SELECT consumer_lease_owner, lease_until, state, updated_at
                 FROM bot_outbox_deliveries WHERE delivery_id = ?1",
                params![del_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .expect("query delivery");
        assert!(owner.is_none(), "{del_id} lease owner must be cleared");
        assert!(until.is_none(), "{del_id} lease_until must be cleared");
        assert_eq!(state, "failed");
        assert_eq!(updated, now_ms);
    }

    let (intent_state, task_updated): (String, i64) = verify
        .query_row(
            "SELECT send_intent_state, updated_at FROM bot_mcp_tasks WHERE task_id = 'task-d2-1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("query bot_mcp_tasks");
    assert_eq!(intent_state, "reconcile_required");
    assert_eq!(task_updated, now_ms);

    let env_count = TestEnv::new("adopt-d2-verify-count");
    let (bot_id_c, _, _) = seed_adopt_home(&env_count.home);
    let db_count = env_count.home.join("agentflow.db");
    seed_d2_recovery_rows(&db_count, &bot_id_c, old_ts);
    {
        let conn = Connection::open(&db_count).expect("open count db");
        conn.execute_batch(
            "CREATE TRIGGER block_room_reset BEFORE UPDATE ON p4_rooms
             BEGIN
               SELECT RAISE(IGNORE);
             END;",
        )
        .expect("create ignore trigger");
    }
    let mut opts_count = AdoptRestoredHostOptions::new(
        env_count.home.clone(),
        Some(AdoptGlobalHold {
            mode: Some("pause".to_string()),
            drained: Some(true),
        }),
    );
    opts_count.now_ms = Some(now_ms);
    let count_err =
        adopt_restored_host(opts_count).expect_err("leftover room body must fail verification");
    assert_eq!(count_err.code, HostAdoptErrorCode::AdoptVerificationFailed);
    assert!(
        count_err.message.contains("(violations=1)"),
        "expected violation count only, got: {}",
        count_err.message
    );
    assert!(
        !count_err.message.contains("SECRET_BODY_SENTINEL_9911"),
        "error message must never leak raw room body"
    );
    assert!(
        !count_err.message.contains("SECRET_PENDING_BODY_9911"),
        "error message must never leak pending delivery body"
    );
    assert!(
        !count_err.message.contains("SECRET_QUEUE_BODY_9911"),
        "error message must never leak ingress queue body"
    );

    let env_rb = TestEnv::new("adopt-d2-rollback");
    let (bot_id_r, _, _) = seed_adopt_home(&env_rb.home);
    let db_rb = env_rb.home.join("agentflow.db");
    seed_d2_recovery_rows(&db_rb, &bot_id_r, old_ts);
    {
        let conn = Connection::open(&db_rb).expect("open rb db");
        conn.execute_batch(
            "CREATE TRIGGER abort_outbox_reset BEFORE UPDATE ON bot_outbox_deliveries
             BEGIN
               SELECT RAISE(ABORT, 'simulated outbox failure');
             END;",
        )
        .expect("create abort trigger");
    }
    let mut opts_rb = AdoptRestoredHostOptions::new(
        env_rb.home.clone(),
        Some(AdoptGlobalHold {
            mode: Some("pause".to_string()),
            drained: Some(true),
        }),
    );
    opts_rb.now_ms = Some(now_ms);
    let rb_err = adopt_restored_host(opts_rb).expect_err("mid-tx abort must fail adopt");
    assert_eq!(rb_err.code, HostAdoptErrorCode::AdoptStagingFailed);

    let rb_verify =
        Connection::open_with_flags(&db_rb, OpenFlags::SQLITE_OPEN_READ_ONLY).expect("open rb db");
    let rb_room_state: String = rb_verify
        .query_row(
            "SELECT state FROM p4_rooms WHERE room_id = 'room-d2-1'",
            [],
            |r| r.get(0),
        )
        .expect("read room state");
    assert_eq!(
        rb_room_state, "TURN_ACTIVE",
        "failed adopt must leave original room state intact"
    );
    let (rb_eff_state, rb_pending, rb_confirmed): (String, i64, i64) = rb_verify
        .query_row(
            "SELECT state, pending_cost_micros, confirmed_cost_micros
             FROM bot_external_effects WHERE effect_id = 'eff-res-1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("read effect state");
    assert_eq!(rb_eff_state, "reserved");
    assert_eq!(rb_pending, 300);
    assert_eq!(rb_confirmed, 200);
}

const LEGACY_ESTOP_SETTINGS: &str =
    r#"{"automations":{"enabled":true,"keep":"yes"},"language":"ko"}"#;

const LEGACY_ESTOP_TABLES: [&str; 17] = [
    "desk_flags",
    "bots",
    "bot_runs",
    "projects",
    "factory_loops",
    "automation_schedules",
    "sessions",
    "turns",
    "session_limit_resumes",
    "session_restart_continues",
    "completion_check_chains",
    "pm_swarm_slices",
    "workflow_runs",
    "workflow_handoffs",
    "bot_approvals",
    "p4_rooms",
    "events",
];

fn seed_legacy_estop_home(home: &Path, estop: &str) -> Connection {
    fs::create_dir_all(home).expect("create legacy home");
    fs::write(home.join("settings.json"), LEGACY_ESTOP_SETTINGS).expect("write settings");
    let db_path = home.join("agentflow.db");
    DeskDb::open(&db_path, Some(&migrations_dir()))
        .expect("open legacy db")
        .close()
        .expect("close legacy db");
    let conn = Connection::open(&db_path).expect("open legacy rows");
    let hex = "a".repeat(64);
    let at = "2026-11-26T00:00:00.000Z";
    conn.execute_batch(&format!(
        r#"
        INSERT INTO desk_flags (key, value, updated_at) VALUES
            ('estop', '{estop}', 1), ('estop_epoch', '5', 1)
            ON CONFLICT(key) DO UPDATE SET value = excluded.value;
        INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, state, created_at, updated_at) VALUES
            ('b-active', 'b-active', 'A', 'specialist', 'qa', '{hex}', 'active', 1, 1),
            ('b-stopped', 'b-stopped', 'B', 'specialist', 'qa', '{hex}', 'estopped', 1, 1),
            ('b-archived', 'b-archived', 'C', 'specialist', 'qa', '{hex}', 'archived', 1, 1);
        INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) VALUES
            ('run-1', 'b-active', 'research', 'chain-1', 'owner', 0, 1, 1, 'RUNNING', 1000, 1, 1);
        INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at) VALUES
            ('app-1', 'b-active', 'run-1', 'act-1', 'write_scoped', 0, 1, '{hex}', 1, 'pending', 1, 9999999999999);
        INSERT INTO projects (id, kind, name, slug, path, autonomy_mode, kill_switch, created_at, updated_at, archived_at) VALUES
            ('p-factory', 'git', 'F', 'p-factory', '/nonexistent/f', 'software_factory', 0, '{at}', '{at}', NULL),
            ('p-manual', 'git', 'M', 'p-manual', '/nonexistent/m', 'manual', 0, '{at}', '{at}', NULL),
            ('p-archived', 'git', 'R', 'p-archived', '/nonexistent/r', 'dark_factory', 0, '{at}', '{at}', '{at}');
        INSERT INTO factory_loops (project_id, state, loop, updated_at) VALUES
            ('p-factory', 'idle', '{{"mode":"software_factory","factoryEnabledAt":1}}', '{at}');
        INSERT INTO automation_schedules (automation_id, project_id, enabled_override, updated_at) VALUES
            ('auto-on', 'p-manual', 1, '{at}'),
            ('auto-off', 'p-manual', 0, '{at}'),
            ('auto-unset', 'p-manual', NULL, '{at}');
        INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at) VALUES
            ('s-running', 'p-manual', 'worker', '{{"kind":"user"}}', 'test', 'k1', '{{}}', 'claude', 'supervised', 'running', '/nonexistent/m', '{at}', '{at}'),
            ('s-recovery', 'p-manual', 'worker', '{{"kind":"user"}}', 'test', 'k2', '{{}}', 'claude', 'supervised', 'queued', '/nonexistent/m', '{at}', '{at}'),
            ('s-limited', 'p-manual', 'worker', '{{"kind":"user"}}', 'test', 'k3', '{{}}', 'claude', 'supervised', 'idle', '/nonexistent/m', '{at}', '{at}'),
            ('af:p-manual:card:coding', 'p-manual', 'worker', '{{"kind":"user"}}', 'test', 'k4', '{{}}', 'claude', 'supervised', 'running', '/nonexistent/m', '{at}', '{at}');
        INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) VALUES
            ('af:p-manual:card:coding', 't-coding', 'th', 'running', '{at}', NULL),
            ('s-running', 't-running', 'th', 'running', '{at}', NULL),
            ('s-recovery', 't-recovery', 'th', 'queued', '{at}', 'resume_recovery');
        INSERT INTO session_restart_continues (session_id, cut_turn_id, turn_id, state, provider, estop_epoch, created_at) VALUES
            ('s-recovery', 't-cut', NULL, 'pending', 'claude', 5, '{at}');
        INSERT INTO session_limit_resumes (session_id, failed_turn_id, resume_at, estop_epoch, provider, provenance) VALUES
            ('s-limited', 't-failed', '2099-01-01T00:00:00.000Z', 5, 'claude', 'user');
        INSERT INTO completion_check_chains (id, project_id, session_id, origin_turn_id, state, commands_hash, estop_epoch, origin_elevation_grant, origin_autonomy, created_at, updated_at) VALUES
            ('chain-1', 'p-manual', 's-limited', 't-done', 'check_pending', 'hash', 5, 'absent', 'supervised', '{at}', '{at}');
        INSERT INTO pm_swarm_slices (slice_id, project_id, mode, state, provenance, declared_owned_paths_json, authorized_estop_epoch, request_id, pinned_provider, pinned_model, created_at, updated_at) VALUES
            ('slice-approved', 'p-manual', 'single', 'approved', 'user', '[]', 5, 'req-1', 'claude', 'm', '{at}', '{at}'),
            ('slice-submitted', 'p-manual', 'single', 'submitted', 'user', '[]', 5, 'req-2', 'claude', 'm', '{at}', '{at}');
        INSERT INTO pm_swarm_slices (slice_id, project_id, mode, state, provenance, declared_owned_paths_json, authorized_estop_epoch, request_id, pinned_provider, pinned_model, created_at, updated_at, executor, completion_kind, parent_session_id) VALUES
            ('work-approved', 'p-manual', 'plan', 'approved', 'user', '[]', 5, 'req-3', 'claude', 'm', '{at}', '{at}', 'desk_session', 'human_choice', 's-limited'),
            ('work-coding', 'p-manual', 'plan', 'submitted', 'user', '[]', 5, 'req-4', 'claude', 'm', '{at}', '{at}', 'af_run', 'checks', 's-limited'),
            ('work-submitted', 'p-manual', 'plan', 'submitted', 'user', '[]', 5, 'req-5', 'claude', 'm', '{at}', '{at}', 'desk_session', 'human_choice', 's-limited');
        INSERT INTO workflow_runs (workflow_run_id, workflow_id, definition_sha256, bot_id, status, step_count, state_json, state_sha256, created_at, updated_at) VALUES
            ('wf-1', 'wf', '{hex}', 'b-active', 'WAITING_HANDOFF', 2, '{{}}', '{hex}', 1, 1);
        INSERT INTO workflow_handoffs (handoff_id, workflow_run_id, step_index, generation, kind, token_sha256, goal_json, deadline_at, state, created_at, updated_at) VALUES
            ('ho-1', 'wf-1', 0, 1, 'model', '{hex}', '{{}}', 9999999999999, 'queued', 1, 1);
        INSERT INTO p4_rooms (room_id, name, mode, state, turn_seq, policy_epoch, max_hops, chain_token_budget, pending_is_lease_retry, pending_pipeline_targets_json, pending_pipeline_index, standup_next_index, lease_retry_count, interrupt_requested, ingress_queue_json, recent_route_timestamps_json, archived_at) VALUES
            ('room-stopped', 'S', 'pipeline', 'ESTOPPED', 3, 1, 5, 2000, 0, '[]', 0, 0, 0, 0, '[]', '[]', NULL),
            ('room-archived', 'R', 'pipeline', 'ESTOPPED', 3, 1, 5, 2000, 0, '[]', 0, 0, 0, 0, '[]', '[]', 1),
            ('room-idle', 'I', 'pipeline', 'IDLE', 3, 1, 5, 2000, 0, '[]', 0, 0, 0, 0, '[]', '[]', NULL);
        "#
    ))
    .expect("seed legacy rows");
    conn
}

fn dump_rows(conn: &Connection, tables: &[&str]) -> Vec<String> {
    let mut rows = Vec::new();
    for table in tables {
        let mut stmt = conn
            .prepare(&format!("SELECT * FROM {table} ORDER BY 1, 2"))
            .expect("prepare dump");
        let columns = stmt.column_count();
        let found = stmt
            .query_map([], |r| {
                (0..columns)
                    .map(|i| r.get_ref(i).map(|v| format!("{v:?}")))
                    .collect::<Result<Vec<_>, _>>()
            })
            .expect("dump rows")
            .collect::<Result<Vec<_>, _>>()
            .expect("read dump");
        rows.extend(
            found
                .into_iter()
                .map(|row| format!("{table}|{}", row.join("|"))),
        );
    }
    rows
}

fn lookup(conn: &Connection, sql: &str) -> Vec<String> {
    conn.prepare(sql)
        .expect("prepare lookup")
        .query_map([], |r| r.get(0))
        .expect("run lookup")
        .collect::<Result<_, _>>()
        .expect("read lookup")
}

fn assert_legacy_stop_retired(conn: &Connection, generation: &str) {
    for (sql, expected) in [
        (
            "SELECT key || '=' || value FROM desk_flags WHERE key IN ('estop', 'estop_epoch')",
            vec![format!("estop_epoch={generation}")],
        ),
        (
            "SELECT bot_id || '=' || state FROM bots ORDER BY 1",
            strings(&["b-active=paused", "b-archived=archived", "b-stopped=paused"]),
        ),
        (
            "SELECT status FROM bot_approvals UNION ALL SELECT state FROM bot_runs",
            strings(&["void", "ESTOPPED"]),
        ),
        (
            "SELECT id || '=' || autonomy_mode || ':' || kill_switch FROM projects ORDER BY 1",
            strings(&[
                "p-archived=assisted:0",
                "p-factory=assisted:0",
                "p-manual=manual:0",
            ]),
        ),
        (
            "SELECT json_extract(loop, '$.mode') || ':' || (json_extract(loop, '$.factoryEnabledAt') IS NULL) \
             FROM factory_loops WHERE project_id = 'p-factory'",
            strings(&["assisted:1"]),
        ),
        (
            "SELECT automation_id || '=' || COALESCE(enabled_override, 'null') \
             FROM automation_schedules ORDER BY 1",
            strings(&["auto-off=0", "auto-on=null", "auto-unset=null"]),
        ),
        (
            "SELECT id || '=' || COALESCE(NULLIF(stop_reason, 'server_restart'), 'null') FROM turns ORDER BY 1",
            strings(&[
                "t-coding=null",
                "t-recovery=policy_stop",
                "t-running=policy_stop",
            ]),
        ),
        (
            "SELECT session_id FROM session_restart_continues WHERE state <> 'closed'",
            Vec::new(),
        ),
        (
            "SELECT session_id || '=' || reason FROM session_limit_resumes",
            strings(&["s-limited=stopped"]),
        ),
        (
            "SELECT stopped_by FROM completion_check_chains",
            strings(&["estop"]),
        ),
        (
            "SELECT slice_id || '=' || state || ':' || COALESCE(stop_reason, 'null') || ':' || (stopped_at IS NOT NULL) \
             FROM pm_swarm_slices ORDER BY 1",
            strings(&[
                "slice-approved=withdrawn:null:0",
                "slice-submitted=submitted:null:0",
                "work-approved=approved:user:1",
                "work-coding=submitted:null:0",
                "work-submitted=submitted:user:1",
            ]),
        ),
        (
            "SELECT status FROM workflow_runs UNION ALL SELECT state FROM workflow_handoffs",
            strings(&["NEEDS_YOU", "expired"]),
        ),
    ] {
        assert_eq!(lookup(conn, sql), expected, "{sql}");
    }
    assert_rooms_unlocked(conn);
}

fn assert_rooms_unlocked(conn: &Connection) {
    assert_eq!(
        lookup(
            conn,
            "SELECT room_id || '=' || state FROM p4_rooms ORDER BY 1"
        ),
        strings(&[
            "room-archived=ARCHIVED",
            "room-idle=IDLE",
            "room-stopped=HALTED_LOOP"
        ])
    );
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

fn read_settings(home: &Path) -> String {
    fs::read_to_string(home.join("settings.json")).expect("read settings")
}

#[test]
fn legacy_estop_retirement_stops_old_work_once_and_leaves_clean_homes_alone() {
    let env = TestEnv::new("legacy-estop-boot");
    let untouched: Vec<&str> = LEGACY_ESTOP_TABLES
        .into_iter()
        .filter(|table| !matches!(*table, "p4_rooms" | "events"))
        .collect();

    for (index, raw) in ["1", " TRUE ", "On"].into_iter().enumerate() {
        let home = env.home.join(format!("active-{index}"));
        let conn = seed_legacy_estop_home(&home, raw);

        fs::write(home.join("settings.json"), "{broken").expect("break settings");
        let before = dump_rows(&conn, &LEGACY_ESTOP_TABLES);
        retire_legacy_estop_on_boot(&conn, &home)
            .expect_err("unsaved settings must keep the old stop");
        assert_eq!(dump_rows(&conn, &LEGACY_ESTOP_TABLES), before);
        fs::write(home.join("settings.json"), LEGACY_ESTOP_SETTINGS).expect("repair settings");

        let first = retire_legacy_estop_on_boot(&conn, &home).expect("retire active stop");
        assert!(first.was_active);
        assert_eq!((first.unlocked_rooms, first.execution_generation), (2, 6));
        let settings: Value = serde_json::from_str(&read_settings(&home)).expect("parse settings");
        assert_eq!(
            settings,
            json!({"automations": {"enabled": false, "keep": "yes"}, "language": "ko"})
        );
        assert_legacy_stop_retired(&conn, "6");

        let settled = dump_rows(&conn, &LEGACY_ESTOP_TABLES);
        let second = retire_legacy_estop_on_boot(&conn, &home).expect("repeat retirement");
        assert!(!second.was_active);
        assert_eq!((second.unlocked_rooms, second.execution_generation), (0, 6));
        assert_eq!(dump_rows(&conn, &LEGACY_ESTOP_TABLES), settled);
        drop(conn);

        DeskDb::open(&home.join("agentflow.db"), Some(&migrations_dir()))
            .expect("boot after retirement")
            .close()
            .expect("close booted db");
        let booted = Connection::open(home.join("agentflow.db")).expect("reopen booted db");
        assert_legacy_stop_retired(&booted, "6");
    }

    let home = env.home.join("clean");
    let conn = seed_legacy_estop_home(&home, "0");
    let before = dump_rows(&conn, &untouched);
    let clean = retire_legacy_estop_on_boot(&conn, &home).expect("clean boot");
    assert!(!clean.was_active);
    assert_eq!((clean.unlocked_rooms, clean.execution_generation), (2, 5));
    assert_eq!(dump_rows(&conn, &untouched), before);
    assert_eq!(read_settings(&home), LEGACY_ESTOP_SETTINGS);
    assert_rooms_unlocked(&conn);
}

#[test]
fn restored_db_retires_legacy_estop_in_staging_and_always_advances_the_generation() {
    let env = TestEnv::new("legacy-estop-restore");
    for (label, live_active, live_generation, backup, expected) in [
        ("backup-active", false, 2, "on", "6"),
        ("live-active", true, 9, "0", "10"),
        ("both-clean", false, 9, "0", "10"),
    ] {
        let home = env.home.join(label);
        let conn = seed_legacy_estop_home(&home, backup);
        let kept: Vec<&str> = LEGACY_ESTOP_TABLES
            .into_iter()
            .filter(|table| !matches!(*table, "desk_flags" | "p4_rooms" | "events"))
            .collect();
        let before = dump_rows(&conn, &kept);
        drop(conn);

        let result = retire_legacy_estop_in_staged_db(
            &home.join("agentflow.db"),
            LiveExecutionFence {
                estop_active: live_active,
                execution_generation: live_generation,
            },
        )
        .expect("retire staged stop");
        assert_eq!(result.execution_generation.to_string(), expected, "{label}");
        assert_eq!(result.was_active, label != "both-clean", "{label}");
        assert_eq!(read_settings(&home), LEGACY_ESTOP_SETTINGS, "{label}");

        let conn = Connection::open(home.join("agentflow.db")).expect("reopen staged db");
        assert_eq!(
            lookup(&conn, "PRAGMA journal_mode"),
            strings(&["delete"]),
            "{label}"
        );
        if result.was_active {
            assert_legacy_stop_retired(&conn, expected);
        } else {
            assert_eq!(dump_rows(&conn, &kept), before);
            assert_rooms_unlocked(&conn);
            assert_eq!(
                lookup(
                    &conn,
                    "SELECT key || '=' || value FROM desk_flags \
                     WHERE key IN ('estop', 'estop_epoch') ORDER BY 1"
                ),
                strings(&["estop=0", "estop_epoch=10"])
            );
        }
    }

    seed_adopt_home(&env.home);
    let db_path = env.home.join("agentflow.db");
    Connection::open(&db_path)
        .expect("open adopt db")
        .execute("UPDATE desk_flags SET value = '0' WHERE key = 'estop'", [])
        .expect("clear backup stop");
    let mut opts = AdoptRestoredHostOptions::new(
        env.home.clone(),
        Some(AdoptGlobalHold {
            mode: Some("pause".to_string()),
            drained: Some(true),
        }),
    );
    opts.min_estop_epoch = 8;
    adopt_restored_host(opts).expect("adopt clean backup");
    assert_eq!(
        lookup(
            &Connection::open(&db_path).expect("open adopted db"),
            "SELECT key || '=' || value FROM desk_flags \
             WHERE key IN ('estop', 'estop_epoch') ORDER BY 1"
        ),
        strings(&["estop=0", "estop_epoch=9"])
    );
}
