#![forbid(unsafe_code)]
#![cfg(unix)]

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    DeskClient, DeskConfig, DeskError, Item, StartSessionOutcome, StartThinkSessionRequest,
    TurnStatus,
};
use http::StatusCode;
use reqwest::Client;
use serde_json::{Value, json};
use tokio::sync::oneshot;
use tokio::time::timeout;
use url::{Host, Url};

const TEST_TOKEN: &str = "think-real-server-token-0123456789abcdef0123456789abcdef012345";
const POSIX_UTILITY_ALLOWLIST: &str =
    "sh cat sed sleep env mkdir rmdir rm dirname basename kill printf";
const ALLOWED_PASSTHROUGH_ENV_KEYS: [&str; 3] = ["TMPDIR", "LANG", "LC_ALL"];
const FIXED_SERVER_ENV: &str = "AFDESK_TEST=1 AFDESK_DISABLE_LIVE_MODEL_DISCOVERY=1 AFDESK_DISABLE_ROUTINE_SCHEDULER=1 AFDESK_DISABLE_STORAGE_MAINTENANCE=1 NO_PROXY=127.0.0.1,localhost,::1 no_proxy=127.0.0.1,localhost,::1";
const PROXY_KEYS: &str = "HTTP_PROXY HTTPS_PROXY ALL_PROXY http_proxy https_proxy all_proxy";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempRootGuard(PathBuf);

impl Drop for TempRootGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct RealServerSubprocess {
    root: PathBuf,
    port: u16,
    base_url: String,
    child: Option<Child>,
}

impl RealServerSubprocess {
    fn prepare_root() -> (PathBuf, TempRootGuard) {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "af-desk-think-e2e-{}-{seq}-{nanos}",
            std::process::id()
        ));
        for sub in [
            "afdesk-home",
            "home/.config",
            "home/.cache",
            "home/.local/share",
            "data",
            "lock",
            "bin",
            "logs",
            "code-proj",
        ] {
            fs::create_dir_all(root.join(sub)).expect("create isolated server dir");
        }
        let guard = TempRootGuard(root.clone());

        let bin_dir = root.join("bin");
        for util in POSIX_UTILITY_ALLOWLIST.split_ascii_whitespace() {
            let src = ["/bin", "/usr/bin"]
                .into_iter()
                .map(|d| Path::new(d).join(util))
                .find(|p| p.is_file())
                .unwrap_or_else(|| panic!("missing POSIX utility '{util}'"));
            symlink(src, bin_dir.join(util)).expect("symlink POSIX utility");
        }

        let claude_bin = bin_dir.join("claude");
        fs::write(&claude_bin, build_fake_claude_script(&root)).expect("write fake claude CLI");
        fs::set_permissions(&claude_bin, fs::Permissions::from_mode(0o755))
            .expect("chmod fake claude CLI");

        let token_file = root.join("install-token");
        fs::write(&token_file, format!("{TEST_TOKEN}\n")).expect("write token file");
        fs::set_permissions(&token_file, fs::Permissions::from_mode(0o600))
            .expect("chmod token file");

        fs::write(
            root.join("data/settings.json"),
            serde_json::to_vec_pretty(&json!({
                "providers": {
                    "default": "claude",
                    "accountFailover": {
                        "claude": {
                            "autoSwitchOnLimit": true,
                            "backupAccountIds": ["acc-c2"]
                        }
                    }
                }
            }))
            .expect("encode settings.json"),
        )
        .expect("write settings.json");

        (root, guard)
    }

    async fn spawn_at(root: &Path, instance_tag: &str) -> Self {
        let token_file = root.join("install-token");
        let env = build_sanitized_env(root);
        let (server_bin, migrations_dir) = resolve_server_and_migrations();
        let stderr_path = root.join(format!("server-{instance_tag}.stderr"));
        let stderr_file = File::create(&stderr_path).expect("create stderr log");

        let mut cmd = Command::new(&server_bin);
        cmd.env_clear()
            .envs(&env)
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                "0",
                "--version",
                "0.1.0-think-e2e",
            ])
            .arg("--token-file")
            .arg(&token_file)
            .arg("--lock-home")
            .arg(root.join("lock"))
            .arg("--data-dir")
            .arg(root.join("data"))
            .arg("--migrations-dir")
            .arg(&migrations_dir)
            .arg("--instance-id")
            .arg(format!("think-e2e-{instance_tag}"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(stderr_file));

        let mut child = cmd.spawn().expect("spawn af-desk-server");
        let stdout = child.stdout.take().expect("capture server stdout");
        let (tx, rx) = oneshot::channel::<Result<(u16, String), String>>();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut tx = Some(tx);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) => {
                        if let Some(sender) = tx.take() {
                            let _ = sender
                                .send(Err("af-desk-server exited before readiness".to_string()));
                        }
                        break;
                    }
                    Ok(_) => {
                        if tx.is_some()
                            && let Ok(v) = serde_json::from_str::<Value>(line.trim())
                            && v["ready"] == true
                            && let Some(p) = v["port"].as_u64().and_then(|n| u16::try_from(n).ok())
                            && p > 0
                            && let Some(u) = v["url"].as_str()
                            && let Some(sender) = tx.take()
                        {
                            let _ = sender.send(Ok((p, u.to_string())));
                        }
                    }
                    Err(err) => {
                        if let Some(sender) = tx.take() {
                            let _ = sender.send(Err(format!("stdout read error: {err}")));
                        }
                        break;
                    }
                }
            }
        });

        let (port, base_url) = match timeout(Duration::from_secs(15), rx).await {
            Ok(Ok(Ok(pair))) => pair,
            other => {
                let _ = child.kill();
                let _ = child.wait();
                let err_log = fs::read_to_string(&stderr_path).unwrap_or_default();
                panic!("af-desk-server startup failed ({other:?}): {err_log}");
            }
        };

        let server = Self {
            root: root.to_path_buf(),
            port,
            base_url,
            child: Some(child),
        };
        assert_loopback_url(&server.base_url);
        server
    }

    fn port(&self) -> u16 {
        self.port
    }

    fn base_url(&self) -> &str {
        &self.base_url
    }

    fn shutdown(mut self) {
        self.stop_child();
    }

    fn stop_child(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        let pid = child.id();
        if pid > 1 {
            let _ = Command::new(self.root.join("bin/kill"))
                .args(["-TERM", &pid.to_string()])
                .output();
        }
        if !wait_child_bounded(&mut child, 3000) {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for RealServerSubprocess {
    fn drop(&mut self) {
        self.stop_child();
    }
}

fn wait_child_bounded(child: &mut Child, max_ms: u64) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(max_ms) {
        if matches!(child.try_wait(), Ok(Some(_)) | Err(_)) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    matches!(child.try_wait(), Ok(Some(_)) | Err(_))
}

fn build_sanitized_env(root: &Path) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for (k, v) in std::env::vars() {
        if ALLOWED_PASSTHROUGH_ENV_KEYS.contains(&k.as_str()) {
            env.insert(k, v);
        }
    }
    let r = root.display();
    for (k, v) in [
        ("PATH", format!("{r}/bin")),
        ("HOME", format!("{r}/home")),
        ("AFDESK_HOME", format!("{r}/afdesk-home")),
        ("AFDESK_DATA_DIR", format!("{r}/data")),
        ("AFDESK_LOCK_HOME", format!("{r}/lock")),
        ("AFDESK_ISOLATED_BIN_DIR", format!("{r}/bin")),
        ("XDG_CONFIG_HOME", format!("{r}/home/.config")),
        ("XDG_CACHE_HOME", format!("{r}/home/.cache")),
        ("XDG_DATA_HOME", format!("{r}/home/.local/share")),
    ] {
        env.insert(k.to_string(), v);
    }
    for pair in FIXED_SERVER_ENV.split_ascii_whitespace() {
        if let Some((k, v)) = pair.split_once('=') {
            env.insert(k.to_string(), v.to_string());
        }
    }
    for k in PROXY_KEYS.split_ascii_whitespace() {
        env.insert(k.to_string(), "http://127.0.0.1:1".to_string());
    }
    env
}

fn assert_loopback_url(raw_url: &str) {
    let parsed = Url::parse(raw_url).expect("valid ready url");
    assert_eq!(parsed.scheme(), "http");
    let is_loopback = match parsed.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        None => false,
    };
    assert!(is_loopback, "expected loopback url, got {raw_url}");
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

fn resolve_explicit_path(raw: &Path, repo_root: &Path) -> PathBuf {
    if raw.is_absolute() {
        return raw.to_path_buf();
    }
    let repo_candidate = repo_root.join(raw);
    if repo_candidate.exists() {
        return repo_candidate;
    }
    if raw.exists()
        && let Ok(cwd) = std::env::current_dir()
    {
        return cwd.join(raw);
    }
    repo_candidate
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
                        let p = resolve_explicit_path(Path::new(trimmed), &repo_root);
                        assert!(p.is_file(), "{key} does not exist: {}", p.display());
                        return p;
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

fn make_http_client() -> Client {
    Client::builder()
        .gzip(false)
        .no_proxy()
        .build()
        .expect("build reqwest client")
}

async fn send_request(
    http: &Client,
    port: u16,
    method: reqwest::Method,
    path: &str,
    json_body: Option<&Value>,
) -> (StatusCode, Value) {
    let url = format!("http://127.0.0.1:{port}{path}");
    let mut req = http.request(method, url).bearer_auth(TEST_TOKEN);
    if let Some(body) = json_body {
        req = req.json(body);
    }
    let resp = req.send().await.expect("send HTTP request");
    let status = StatusCode::from_u16(resp.status().as_u16()).expect("valid HTTP status");
    let bytes = resp.bytes().await.expect("read HTTP body");
    let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, parsed)
}

async fn wait_for_completed_turn(
    client: &DeskClient,
    session_id: &str,
) -> desk_protocol::SessionSnapshot {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let snap = client
            .get_session_snapshot(session_id, None)
            .await
            .expect("get_session_snapshot");
        if snap.turns.iter().any(|t| t.status == TurnStatus::Failed) {
            panic!("session {session_id} turn failed unexpectedly: {snap:?}");
        }
        let completed = snap.turns.iter().any(|t| t.status == TurnStatus::Completed);
        if completed && matches!(snap.session.status, desk_protocol::SessionStatus::Idle) {
            return snap;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for completed idle turn on {session_id}: {snap:?}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

async fn wait_for_latest_turn_terminal(
    client: &DeskClient,
    session_id: &str,
    min_turns: usize,
) -> desk_protocol::SessionSnapshot {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let snap = client
            .get_session_snapshot(session_id, None)
            .await
            .expect("get_session_snapshot");
        if snap.turns.len() >= min_turns
            && matches!(snap.session.status, desk_protocol::SessionStatus::Idle)
            && snap
                .turns
                .last()
                .is_some_and(|t| t.status != TurnStatus::Running)
        {
            return snap;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for terminal turn >= {min_turns} on {session_id}: {snap:?}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

fn read_call_log(root: &Path, call_index: usize) -> String {
    let path = root.join(format!("logs/call-{call_index}.log"));
    let deadline = Instant::now() + Duration::from_secs(5);
    while !path.exists() {
        assert!(
            Instant::now() < deadline,
            "missing fake-claude log {}",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    fs::read_to_string(&path).expect("read fake-claude call log")
}

fn build_fake_claude_script(root: &Path) -> String {
    let r = root.display();
    format!(
        "#!/bin/sh\n\
         set -eu\n\
         COUNT_FILE=\"{r}/logs/count.txt\"\n\
         LOG_DIR=\"{r}/logs\"\n\
         FAIL_MARKER=\"{r}/logs/fail_acc_c1_once\"\n\
         MCP_SEEN=0\n\
         SECRET_MCP_SEEN=0\n\
         STRICT_MCP=0\n\
         APPEND_PROMPT=\"\"\n\
         while [ \"$#\" -gt 0 ]; do\n\
           case \"$1\" in\n\
             --mcp-config)\n\
               shift\n\
               if [ \"$#\" -gt 0 ]; then\n\
                 CFG_PATH=\"$1\"\n\
                 CFG_MATCH=\"\"\n\
                 CFG_LINES=\"\"\n\
                 case \"$CFG_PATH\" in\n\
                   */afdesk-secret-request-mcp-*.json)\n\
                     if [ -f \"$CFG_PATH\" ]; then\n\
                       CFG_MATCH=$(sed -n 's/^{{\"mcpServers\":{{\"afdesk_secret\":{{\"headers\":{{\"Authorization\":\"Bearer [0-9a-f][0-9a-f]*\"}},\"type\":\"http\",\"url\":\"http:\\/\\/127\\.0\\.0\\.1:[0-9][0-9]*\\/[^\",\\{{}}]*\"}}}}}}$/SECRET_ONLY/p' \"$CFG_PATH\")\n\
                       CFG_LINES=$(sed -n '$=' \"$CFG_PATH\")\n\
                     fi\n\
                     ;;\n\
                 esac\n\
                 if [ \"$CFG_LINES\" = \"1\" ] && [ \"$CFG_MATCH\" = \"SECRET_ONLY\" ]; then\n\
                   SECRET_MCP_SEEN=1\n\
                 else\n\
                   MCP_SEEN=1\n\
                 fi\n\
                 shift\n\
               else\n\
                 MCP_SEEN=1\n\
               fi\n\
               ;;\n\
             --strict-mcp-config)\n\
               STRICT_MCP=1\n\
               shift\n\
               ;;\n\
             --append-system-prompt)\n\
               shift\n\
               if [ \"$#\" -gt 0 ]; then\n\
                 APPEND_PROMPT=\"$1\"\n\
                 shift\n\
               fi\n\
               ;;\n\
             *)\n\
               shift\n\
               ;;\n\
           esac\n\
         done\n\
         N=0\n\
         if [ -f \"$COUNT_FILE\" ]; then\n\
           N=$(cat \"$COUNT_FILE\")\n\
         fi\n\
         N=$((N + 1))\n\
         printf '%s' \"$N\" > \"$COUNT_FILE\"\n\
         printf 'MCP_SEEN=%s\\nSECRET_MCP_SEEN=%s\\nSTRICT_MCP=%s\\nCLAUDE_CONFIG_DIR=%s\\n%s\\n' \"$MCP_SEEN\" \"$SECRET_MCP_SEEN\" \"$STRICT_MCP\" \"${{CLAUDE_CONFIG_DIR:-}}\" \"$APPEND_PROMPT\" > \"$LOG_DIR/call-$N.log\"\n\
         if [ -f \"$FAIL_MARKER\" ]; then\n\
           case \"${{CLAUDE_CONFIG_DIR:-}}\" in\n\
             *acc-c1*)\n\
               rm -f \"$FAIL_MARKER\"\n\
               printf '%s\\n' \"You've hit your usage limit\" >&2\n\
               exit 1\n\
               ;;\n\
           esac\n\
         fi\n\
         if [ \"$MCP_SEEN\" = \"1\" ]; then\n\
           printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"session_id\":\"cl-code-real-1\",\"result\":\"CODE_MCP_FAKE_CLAUDE_OK\"}}'\n\
         else\n\
           printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"session_id\":\"cl-think-real-1\",\"result\":\"THINK_FAKE_CLAUDE_OK\"}}'\n\
         fi\n"
    )
}

#[tokio::test]
async fn think_session_real_server_subprocesses_deliver_instructions_reload_and_preserve_failover_and_mcp_safety()
 {
    let (probe_root, _probe_guard) = RealServerSubprocess::prepare_root();

    let srv1 = RealServerSubprocess::spawn_at(&probe_root, "boot1").await;
    let http = make_http_client();
    for acc_id in ["acc-c1", "acc-c2"] {
        let (st, resp) = send_request(
            &http,
            srv1.port(),
            reqwest::Method::POST,
            "/api/provider-accounts",
            Some(&json!({
                "id": acc_id,
                "providerKind": "claude",
                "label": acc_id,
                "enabled": true,
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir",
                "profileDir": format!("profiles/{acc_id}")
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "create account {acc_id} -> {resp}");
    }

    let client1 =
        DeskClient::new(DeskConfig::new(srv1.base_url(), TEST_TOKEN).expect("DeskConfig"))
            .expect("DeskClient");

    let bad_mode = client1
        .start_think_session(&StartThinkSessionRequest {
            session_mode: "not_a_mode".to_string(),
            lens: "decision_2x2".to_string(),
            text: "Should fail closed on client".to_string(),
        })
        .await;
    assert!(matches!(bad_mode, Err(DeskError::InvalidConfig(_))));

    let bad_lens = client1
        .start_think_session(&StartThinkSessionRequest {
            session_mode: "ideation".to_string(),
            lens: "not_a_lens".to_string(),
            text: "Should fail closed on client".to_string(),
        })
        .await;
    assert!(matches!(bad_lens, Err(DeskError::InvalidConfig(_))));

    let outcome = client1
        .start_think_session(&StartThinkSessionRequest {
            session_mode: "ideation".to_string(),
            lens: "decision_2x2".to_string(),
            text: "Compare splitting services vs modular core".to_string(),
        })
        .await
        .expect("start_think_session");
    let sid1 = match outcome {
        StartSessionOutcome::Started { session_id, .. }
        | StartSessionOutcome::Queued { session_id, .. }
        | StartSessionOutcome::Joined { session_id } => session_id,
        other => panic!("unexpected StartSessionOutcome: {other:?}"),
    };

    let snap1 = wait_for_completed_turn(&client1, &sid1).await;
    assert_eq!(snap1.session.session_mode.as_deref(), Some("ideation"));
    assert!(
        snap1.items.iter().any(|rec| {
            matches!(
                &rec.item,
                Item::AssistantMessage(msg) if msg.text.contains("THINK_FAKE_CLAUDE_OK")
            )
        }),
        "assistant reply missing in session snapshot: {snap1:?}"
    );

    let call1 = read_call_log(&probe_root, 1);
    assert!(
        call1.lines().any(|line| line == "MCP_SEEN=0"),
        "call1={call1}"
    );
    assert!(
        call1.lines().any(|line| line == "SECRET_MCP_SEEN=1"),
        "call1={call1}"
    );
    assert!(call1.contains("STRICT_MCP=1"), "call1={call1}");
    assert!(call1.contains("Everyday Thinking Studio"), "call1={call1}");
    assert!(call1.contains("Session mode: ideation."), "call1={call1}");
    assert!(
        call1.contains("## Active lens: Decision 2x2"),
        "call1={call1}"
    );

    let (raw_st1, raw_snap1) = send_request(
        &http,
        srv1.port(),
        reqwest::Method::GET,
        &format!("/api/sessions/{sid1}/snapshot"),
        None,
    )
    .await;
    assert_eq!(raw_st1, StatusCode::OK, "raw_snap1={raw_snap1}");
    assert_eq!(raw_snap1["session"]["sessionMode"], json!("ideation"));
    assert_eq!(raw_snap1["session"]["lens"], json!("decision_2x2"));

    srv1.shutdown();

    let srv2 = RealServerSubprocess::spawn_at(&probe_root, "boot2").await;
    let client2 =
        DeskClient::new(DeskConfig::new(srv2.base_url(), TEST_TOKEN).expect("DeskConfig"))
            .expect("DeskClient");

    let global_snap2 = client2.get_snapshot().await.expect("get_snapshot");
    let reloaded_global = global_snap2
        .sessions
        .iter()
        .find(|s| s.id == sid1)
        .expect("session survives server restart in get_snapshot");
    assert_eq!(reloaded_global.session_mode.as_deref(), Some("ideation"));

    let reloaded_snap = client2
        .get_session_snapshot(&sid1, None)
        .await
        .expect("get_session_snapshot after restart");
    assert_eq!(
        reloaded_snap.session.session_mode.as_deref(),
        Some("ideation")
    );
    assert!(reloaded_snap.items.iter().any(|rec| {
        matches!(
            &rec.item,
            Item::AssistantMessage(msg) if msg.text.contains("THINK_FAKE_CLAUDE_OK")
        )
    }));

    let (raw_st2, raw_snap2) = send_request(
        &http,
        srv2.port(),
        reqwest::Method::GET,
        &format!("/api/sessions/{sid1}/snapshot"),
        None,
    )
    .await;
    assert_eq!(raw_st2, StatusCode::OK, "raw_snap2={raw_snap2}");
    assert_eq!(raw_snap2["session"]["sessionMode"], json!("ideation"));
    assert_eq!(raw_snap2["session"]["lens"], json!("decision_2x2"));

    fs::write(probe_root.join("logs/fail_acc_c1_once"), "1").expect("arm failover marker");
    let fo_outcome = client2
        .start_think_session(&StartThinkSessionRequest {
            session_mode: "doc".to_string(),
            lens: "writing_planning".to_string(),
            text: "Draft architecture brief".to_string(),
        })
        .await
        .expect("start failover think session");
    let sid_fo = match fo_outcome {
        StartSessionOutcome::Started { session_id, .. }
        | StartSessionOutcome::Queued { session_id, .. }
        | StartSessionOutcome::Joined { session_id } => session_id,
        other => panic!("unexpected StartSessionOutcome: {other:?}"),
    };
    let snap_fo_failed = wait_for_latest_turn_terminal(&client2, &sid_fo, 1).await;
    assert_eq!(snap_fo_failed.session.session_mode.as_deref(), Some("doc"));
    assert_eq!(snap_fo_failed.session.account_id.as_deref(), Some("acc-c1"));
    let failed_turn = snap_fo_failed
        .turns
        .last()
        .expect("usage limit turn exists");
    assert_eq!(
        failed_turn.status,
        TurnStatus::Failed,
        "expected failed turn without auto-failover: {snap_fo_failed:?}"
    );
    assert_eq!(
        failed_turn.error.as_ref().and_then(|e| e.code.as_deref()),
        Some("usage_limit_reached"),
        "expected usage_limit_reached error code: {failed_turn:?}"
    );

    let call2 = read_call_log(&probe_root, 2);
    assert!(call2.contains("acc-c1"), "call2={call2}");
    assert!(
        !probe_root.join("logs/call-3.log").exists(),
        "automatic failover must not invoke acc-c2"
    );

    let (sw_st, sw_body) = send_request(
        &http,
        srv2.port(),
        reqwest::Method::POST,
        &format!("/api/sessions/{sid_fo}/switch-account"),
        Some(&json!({ "accountId": "acc-c2" })),
    )
    .await;
    assert_eq!(sw_st, StatusCode::OK, "switch-account failed: {sw_body}");
    assert_eq!(sw_body["accountId"], json!("acc-c2"));
    assert_eq!(sw_body["autoSwitchOnLimit"], json!(false));

    let (msg_st, msg_body) = send_request(
        &http,
        srv2.port(),
        reqwest::Method::POST,
        &format!("/api/sessions/{sid_fo}/messages"),
        Some(&json!({ "text": "Continue architecture brief on backup account" })),
    )
    .await;
    assert_eq!(
        msg_st,
        StatusCode::OK,
        "manual follow-up failed: {msg_body}"
    );

    let snap_fo = wait_for_latest_turn_terminal(&client2, &sid_fo, 2).await;
    assert_eq!(snap_fo.session.session_mode.as_deref(), Some("doc"));
    assert_eq!(snap_fo.session.account_id.as_deref(), Some("acc-c2"));
    assert_eq!(
        snap_fo.turns.last().map(|t| t.status),
        Some(TurnStatus::Completed),
        "manual follow-up turn did not complete: {snap_fo:?}"
    );
    assert!(snap_fo.items.iter().any(|rec| {
        matches!(
            &rec.item,
            Item::AssistantMessage(msg) if msg.text.contains("THINK_FAKE_CLAUDE_OK")
        )
    }));

    let call3 = read_call_log(&probe_root, 3);
    assert!(call3.contains("acc-c2"), "call3={call3}");
    for log in [&call2, &call3] {
        assert!(log.lines().any(|line| line == "MCP_SEEN=0"), "log={log}");
        assert!(
            log.lines().any(|line| line == "SECRET_MCP_SEEN=1"),
            "log={log}"
        );
        assert!(log.contains("STRICT_MCP=1"), "log={log}");
        assert!(log.contains("Everyday Thinking Studio"), "log={log}");
        assert!(log.contains("Session mode: doc."), "log={log}");
        assert!(
            log.contains("## Active lens: Writing / Planning"),
            "log={log}"
        );
    }

    let (proj_st, proj_resp) = send_request(
        &http,
        srv2.port(),
        reqwest::Method::POST,
        "/api/projects",
        Some(&json!({
            "name": "code-safety-proj",
            "path": probe_root.join("code-proj").to_string_lossy()
        })),
    )
    .await;
    assert_eq!(proj_st, StatusCode::CREATED, "proj_resp={proj_resp}");
    let proj_id = proj_resp["project"]["id"]
        .as_str()
        .expect("proj id")
        .to_string();

    let (code_st, code_resp) = send_request(
        &http,
        srv2.port(),
        reqwest::Method::POST,
        "/api/sessions",
        Some(&json!({
            "projectId": proj_id,
            "role": "agent",
            "provider": "claude",
            "cwd": probe_root.join("code-proj").to_string_lossy(),
            "input": { "text": "Run code mode check" }
        })),
    )
    .await;
    assert_eq!(code_st, StatusCode::CREATED, "code_resp={code_resp}");
    let code_sid = code_resp["sessionId"]
        .as_str()
        .or_else(|| code_resp["session"]["id"].as_str())
        .expect("code session id")
        .to_string();
    let code_snap = wait_for_completed_turn(&client2, &code_sid).await;
    assert!(code_snap.items.iter().any(|rec| {
        matches!(
            &rec.item,
            Item::AssistantMessage(msg) if msg.text.contains("CODE_MCP_FAKE_CLAUDE_OK")
        )
    }));
    let call4 = read_call_log(&probe_root, 4);
    assert!(
        call4.lines().any(|line| line == "MCP_SEEN=1"),
        "call4={call4}"
    );
    assert!(!call4.contains("Everyday Thinking Studio"), "call4={call4}");

    let (bad_srv_st, _) = send_request(
        &http,
        srv2.port(),
        reqwest::Method::POST,
        "/api/sessions",
        Some(&json!({
            "projectId": proj_id,
            "role": "agent",
            "provider": "claude",
            "sessionMode": "code",
            "lens": "decision_2x2"
        })),
    )
    .await;
    assert_eq!(bad_srv_st, StatusCode::BAD_REQUEST);

    srv2.shutdown();
}

#[tokio::test]
async fn owner_auto_rotate_and_proactive_pct_roundtrip_real_server() {
    let (probe_root, _guard) = RealServerSubprocess::prepare_root();
    let srv = RealServerSubprocess::spawn_at(&probe_root, "owner-rotate").await;
    let client = DeskClient::new(
        DeskConfig::new(format!("http://127.0.0.1:{}", srv.port()), TEST_TOKEN).expect("config"),
    )
    .expect("client");

    let initial: desk_protocol::SettingsDocument = client
        .get_settings_document()
        .await
        .expect("get initial settings");
    assert!(!initial.providers.owner_auto_rotate_for("claude"));
    assert_eq!(
        initial
            .providers
            .proactive_switch_remaining_pct_for("claude"),
        None
    );

    let patch_on =
        desk_protocol::build_account_failover_settings_patch(None, "claude", true, Some(15))
            .expect("patch on");
    let updated_on = client
        .patch_settings_document(&patch_on)
        .await
        .expect("patch ownerAutoRotate on");
    assert!(updated_on.providers.owner_auto_rotate_for("claude"));
    assert_eq!(
        updated_on
            .providers
            .proactive_switch_remaining_pct_for("claude"),
        Some(15)
    );

    let patch_null =
        desk_protocol::build_account_failover_settings_patch(None, "claude", true, None)
            .expect("patch null");
    let updated_null = client
        .patch_settings_document(&patch_null)
        .await
        .expect("patch proactiveSwitchRemainingPct null");
    assert!(updated_null.providers.owner_auto_rotate_for("claude"));
    assert_eq!(
        updated_null
            .providers
            .proactive_switch_remaining_pct_for("claude"),
        None
    );

    let patch_off =
        desk_protocol::build_account_failover_settings_patch(None, "claude", false, None)
            .expect("patch off");
    let updated_off = client
        .patch_settings_document(&patch_off)
        .await
        .expect("patch ownerAutoRotate off");
    assert!(!updated_off.providers.owner_auto_rotate_for("claude"));
    assert_eq!(
        updated_off
            .providers
            .proactive_switch_remaining_pct_for("claude"),
        None
    );

    let nth_on =
        desk_protocol::build_account_failover_settings_patch(None, "fourth_cli", true, Some(20))
            .expect("nth patch on");
    let nth_updated_on = client
        .patch_settings_document(&nth_on)
        .await
        .expect("patch fourth_cli ownerAutoRotate on");
    assert!(nth_updated_on.providers.owner_auto_rotate_for("fourth_cli"));
    assert_eq!(
        nth_updated_on
            .providers
            .proactive_switch_remaining_pct_for("fourth_cli"),
        Some(20)
    );

    let nth_pct_only =
        desk_protocol::build_account_failover_proactive_pct_patch("fourth_cli", Some(10))
            .expect("nth pct-only patch");
    let nth_updated_pct = client
        .patch_settings_document(&nth_pct_only)
        .await
        .expect("patch fourth_cli proactiveSwitchRemainingPct only");
    assert!(
        nth_updated_pct
            .providers
            .owner_auto_rotate_for("fourth_cli")
    );
    assert_eq!(
        nth_updated_pct
            .providers
            .proactive_switch_remaining_pct_for("fourth_cli"),
        Some(10)
    );

    let nth_off =
        desk_protocol::build_account_failover_settings_patch(None, "fourth_cli", false, None)
            .expect("nth patch off");
    let nth_updated_off = client
        .patch_settings_document(&nth_off)
        .await
        .expect("patch fourth_cli ownerAutoRotate off");
    assert!(
        !nth_updated_off
            .providers
            .owner_auto_rotate_for("fourth_cli")
    );
    assert_eq!(
        nth_updated_off
            .providers
            .proactive_switch_remaining_pct_for("fourth_cli"),
        None
    );

    srv.shutdown();
}

#[tokio::test]
async fn live_surface_rest_and_ws_match_real_server_contract() {
    use desk_protocol::live_surface::{
        CreateLiveSurfaceRequest, LiveSurfaceApiErrorKind, LiveSurfaceKind,
        LiveSurfaceServerMessage, LiveSurfaceStream, LiveSurfaceStreamEvent, LiveSurfaceViewerMode,
        classify_live_surface_error, live_surface_error_message_ko,
    };

    let (probe_root, _probe_guard) = RealServerSubprocess::prepare_root();
    let fake_adb = probe_root.join("bin/adb");
    fs::write(&fake_adb, "#!/bin/sh\nexit 1\n").expect("write fake adb");
    fs::set_permissions(&fake_adb, fs::Permissions::from_mode(0o755)).expect("chmod fake adb");
    let srv = RealServerSubprocess::spawn_at(&probe_root, "live-surface").await;
    let http = make_http_client();
    let client = DeskClient::new(DeskConfig::new(srv.base_url(), TEST_TOKEN).expect("DeskConfig"))
        .expect("DeskClient");

    let (proj_st, proj_resp) = send_request(
        &http,
        srv.port(),
        reqwest::Method::POST,
        "/api/projects",
        Some(&json!({
            "name": "live-surface-proj",
            "path": probe_root.join("code-proj").to_string_lossy()
        })),
    )
    .await;
    assert_eq!(proj_st, StatusCode::CREATED, "proj_resp={proj_resp}");
    let proj_id = proj_resp["project"]["id"]
        .as_str()
        .expect("proj id")
        .to_string();

    let (s1_st, s1_resp) = send_request(
        &http,
        srv.port(),
        reqwest::Method::POST,
        "/api/sessions",
        Some(&json!({
            "projectId": proj_id,
            "role": "agent",
            "provider": "claude",
            "cwd": probe_root.join("code-proj").to_string_lossy(),
            "input": { "text": "live surface session 1" }
        })),
    )
    .await;
    assert_eq!(s1_st, StatusCode::CREATED, "s1_resp={s1_resp}");
    let sid1 = s1_resp["sessionId"]
        .as_str()
        .or_else(|| s1_resp["session"]["id"].as_str())
        .expect("session 1 id")
        .to_string();

    let (s2_st, s2_resp) = send_request(
        &http,
        srv.port(),
        reqwest::Method::POST,
        "/api/sessions",
        Some(&json!({
            "projectId": proj_id,
            "role": "agent",
            "provider": "claude",
            "cwd": probe_root.join("code-proj").to_string_lossy(),
            "input": { "text": "live surface session 2" }
        })),
    )
    .await;
    assert_eq!(s2_st, StatusCode::CREATED, "s2_resp={s2_resp}");
    let sid2 = s2_resp["sessionId"]
        .as_str()
        .or_else(|| s2_resp["session"]["id"].as_str())
        .expect("session 2 id")
        .to_string();

    let initial = client
        .list_live_surfaces(&sid1)
        .await
        .expect("list empty live surfaces");
    assert!(initial.surfaces.is_empty());
    assert!(initial.mobile_single_surface_enforced);

    let created = client
        .create_live_surface(
            &sid1,
            &CreateLiveSurfaceRequest {
                kind: LiveSurfaceKind::Android,
                target_id: Some("emulator-5554".to_string()),
                viewer_mode: Some(LiveSurfaceViewerMode::Pip),
                max_fps: Some(15),
                url: None,
            },
        )
        .await
        .expect("create live surface");
    assert_eq!(created.kind, LiveSurfaceKind::Android);
    assert_eq!(created.session_id, sid1);

    let listed = client
        .list_live_surfaces(&sid1)
        .await
        .expect("list created live surface");
    assert_eq!(listed.surfaces.len(), 1);
    assert_eq!(listed.surfaces[0].surface_id, created.surface_id);

    let conflict = client
        .create_live_surface(
            &sid2,
            &CreateLiveSurfaceRequest {
                kind: LiveSurfaceKind::Android,
                target_id: Some("emulator-5554".to_string()),
                viewer_mode: Some(LiveSurfaceViewerMode::Pip),
                max_fps: Some(15),
                url: None,
            },
        )
        .await
        .expect_err("duplicate target must return 409 in_use");
    assert_eq!(
        classify_live_surface_error(&conflict),
        LiveSurfaceApiErrorKind::InUse
    );
    assert!(live_surface_error_message_ko(&conflict).contains("사용 중"));

    let fetched = client
        .get_live_surface(&created.surface_id)
        .await
        .expect("get live surface");
    assert_eq!(fetched.surface_id, created.surface_id);

    let ticket = client
        .issue_live_surface_ticket(&created.surface_id)
        .await
        .expect("issue live surface ticket");
    assert!(ticket.has_dedicated_scope());
    assert!(ticket.can_control);

    let (stream, mut events) =
        LiveSurfaceStream::connect(&client, &ticket, LiveSurfaceViewerMode::Pip, 15)
            .await
            .expect("connect live surface ws");
    assert_eq!(events.recv().await, Some(LiveSurfaceStreamEvent::Connected));
    let mut saw_ready = false;
    for _ in 0..4 {
        match timeout(Duration::from_secs(5), events.recv()).await {
            Ok(Some(LiveSurfaceStreamEvent::ServerMessage(LiveSurfaceServerMessage::Ready(
                ev,
            )))) => {
                assert_eq!(ev.surface_id, created.surface_id);
                saw_ready = true;
                break;
            }
            Ok(Some(_)) => continue,
            other => panic!("unexpected ws event waiting for ready: {other:?}"),
        }
    }
    assert!(saw_ready, "expected ready event from /ws/live-surface");

    let deleted = client
        .delete_live_surface(&created.surface_id)
        .await
        .expect("delete live surface");
    assert!(deleted.deleted);
    assert_eq!(deleted.surface_id, created.surface_id);

    let mut saw_close_or_ended = false;
    for _ in 0..8 {
        match timeout(Duration::from_secs(5), events.recv()).await {
            Ok(Some(
                LiveSurfaceStreamEvent::Closed { .. }
                | LiveSurfaceStreamEvent::ServerMessage(LiveSurfaceServerMessage::Ended(_)),
            )) => {
                saw_close_or_ended = true;
                break;
            }
            Ok(Some(_)) => continue,
            Ok(None) => {
                saw_close_or_ended = true;
                break;
            }
            Err(_) => break,
        }
    }
    assert!(
        saw_close_or_ended,
        "expected ended/closed event after deleting active surface"
    );
    stream.close();

    let after = client
        .list_live_surfaces(&sid1)
        .await
        .expect("list after delete");
    assert!(after.surfaces.is_empty());

    let (arch_st, arch_resp) = send_request(
        &http,
        srv.port(),
        reqwest::Method::POST,
        &format!("/api/sessions/{sid2}/archive"),
        Some(&json!({})),
    )
    .await;
    assert!(
        arch_st.is_success(),
        "archive failed {arch_st}: {arch_resp}"
    );
    let archived_err = client
        .create_live_surface(
            &sid2,
            &CreateLiveSurfaceRequest {
                kind: LiveSurfaceKind::Android,
                target_id: Some("emulator-5554".to_string()),
                viewer_mode: Some(LiveSurfaceViewerMode::Pip),
                max_fps: Some(15),
                url: None,
            },
        )
        .await
        .expect_err("archived session must reject create");
    assert_eq!(
        classify_live_surface_error(&archived_err),
        LiveSurfaceApiErrorKind::SessionArchived
    );
    assert!(live_surface_error_message_ko(&archived_err).contains("보관된 대화"));

    srv.shutdown();
}
