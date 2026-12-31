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

use desk_protocol::{DeskClient, DeskConfig, RoutineQuietHours};
use http::StatusCode;
use reqwest::Client;
use serde_json::{Value, json};
use tokio::sync::oneshot;
use tokio::time::timeout;
use url::{Host, Url};

const TEST_TOKEN: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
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
    _root_guard: TempRootGuard,
}

impl RealServerSubprocess {
    async fn spawn(fake_codex_script: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "af-desk-proto-e2e-{}-{seq}-{nanos}",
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

        let codex_bin = bin_dir.join("codex");
        fs::write(&codex_bin, fake_codex_script).expect("write fake codex CLI");
        fs::set_permissions(&codex_bin, fs::Permissions::from_mode(0o755))
            .expect("chmod fake codex CLI");

        let token_file = root.join("install-token");
        fs::write(&token_file, format!("{TEST_TOKEN}\n")).expect("write token file");
        fs::set_permissions(&token_file, fs::Permissions::from_mode(0o600))
            .expect("chmod token file");

        let env = build_sanitized_env(&root);
        let (server_bin, migrations_dir) = resolve_server_and_migrations();
        let stderr_path = root.join("server.stderr");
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
                "0.1.0-desk-e2e",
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
            .arg(format!("desk-proto-e2e-{seq}"))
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
            root,
            port,
            base_url,
            child: Some(child),
            _root_guard: guard,
        };
        assert_loopback_url(&server.base_url);
        server
    }

    fn root(&self) -> &Path {
        &self.root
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
        if let Some(pid) = Some(child.id()).filter(|&pid| pid > 1) {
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
            if let Ok(raw) = std::env::var("AFDESK_SERVER_BIN") {
                let trimmed = raw.trim();
                if !trimmed.is_empty() {
                    let p = resolve_explicit_path(Path::new(trimmed), &repo_root);
                    assert!(
                        p.is_file(),
                        "AFDESK_SERVER_BIN does not exist: {}",
                        p.display()
                    );
                    return p;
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

fn read_invocation_lines(log_path: &Path) -> Vec<String> {
    if !log_path.exists() {
        return Vec::new();
    }
    fs::read_to_string(log_path)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(ToString::to_string)
        .collect()
}

fn dry_run_has_code(resp: &Value, field: &str, code: &str) -> bool {
    resp["dryRun"][field]
        .as_array()
        .is_some_and(|arr| arr.iter().any(|item| item == code))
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
    auth: Option<&str>,
    json_body: Option<&Value>,
) -> (StatusCode, Value) {
    let url = format!("http://127.0.0.1:{port}{path}");
    let mut req = http.request(method, url);
    if let Some(tok) = auth {
        req = req.bearer_auth(tok);
    }
    if let Some(body) = json_body {
        req = req.json(body);
    }
    let resp = req.send().await.expect("send HTTP request");
    let status = StatusCode::from_u16(resp.status().as_u16()).expect("valid HTTP status");
    let bytes = resp.bytes().await.expect("read HTTP body");
    let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, parsed)
}

async fn get_auth_ok(http: &Client, port: u16, path: &str) -> Value {
    let (st, body) = send_request(
        http,
        port,
        reqwest::Method::GET,
        path,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "GET {path} -> {st} {body}");
    body
}

async fn post_auth(http: &Client, port: u16, path: &str, payload: Value) -> (StatusCode, Value) {
    send_request(
        http,
        port,
        reqwest::Method::POST,
        path,
        Some(TEST_TOKEN),
        Some(&payload),
    )
    .await
}

async fn create_codex_bot(http: &Client, port: u16, name: &str) -> String {
    let (st, resp) = post_auth(
        http,
        port,
        "/api/bots",
        json!({ "displayName": name, "role": "ops", "agentHarness": "codex" }),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "create bot -> {st} {resp}");
    resp["bot"]["botId"]
        .as_str()
        .or_else(|| resp["botId"].as_str())
        .expect("botId")
        .to_string()
}

async fn create_routine_ok(http: &Client, port: u16, bot_id: &str, payload: Value) -> String {
    let (st, resp) = post_auth(http, port, &format!("/api/bots/{bot_id}/routines"), payload).await;
    assert_eq!(st, StatusCode::CREATED, "create routine -> {st} {resp}");
    resp["routineId"].as_str().expect("routineId").to_string()
}

#[tokio::test]
async fn routine_dry_run_desk_client_round_trip_normalizes_quiet_hours_and_validates_schedule() {
    let inv_filename = "invocations.jsonl";
    let placeholder = "__INV_LOG__";
    let template = format!(
        "#!/bin/sh\nset -eu\nprintf '{{\"invoked\":true}}\\n' >> \"{placeholder}\"\nprintf '%s\\n' '{{\"thread_id\":\"g12-rt\",\"last_agent_message\":\"ok\"}}'\n"
    );

    let fake_script_root_marker = std::env::temp_dir().join(format!(
        "af-desk-proto-inv-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let inv_log = fake_script_root_marker.join(inv_filename);
    fs::create_dir_all(&fake_script_root_marker).expect("create invocation dir");
    let _inv_guard = TempRootGuard(fake_script_root_marker.clone());
    let fake_codex = template.replace(placeholder, &inv_log.display().to_string());

    let server = RealServerSubprocess::spawn(&fake_codex).await;
    let port = server.port();
    let http = make_http_client();

    let bot_id = create_codex_bot(&http, port, "G12 Client RoundTrip Bot").await;
    let qh_str_rid = create_routine_ok(
        &http,
        port,
        &bot_id,
        json!({
            "routineId": "qh-str",
            "title": "문자열 방해금지",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "timezone": "Asia/Seoul",
            "quietHours": "not-an-object",
            "paused": false
        }),
    )
    .await;
    let qh_bad_tz_rid = create_routine_ok(
        &http,
        port,
        &bot_id,
        json!({
            "routineId": "qh-bad-tz",
            "title": "숫자 시간대 방해금지",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "timezone": "Asia/Seoul",
            "quietHours": { "start": "22:00", "end": "07:00", "timezone": 123 },
            "paused": false
        }),
    )
    .await;
    let qh_valid_rid = create_routine_ok(
        &http,
        port,
        &bot_id,
        json!({
            "routineId": "qh-valid",
            "title": "정상 방해금지",
            "scheduleMode": "daily",
            "timeOfDay": "10:00",
            "timezone": "Asia/Seoul",
            "quietHours": { "start": "09:00", "end": "18:00", "timezone": " Asia/Seoul ", "ignoredExtra": true },
            "paused": false
        }),
    )
    .await;
    let weekly_bad_rid = create_routine_ok(
        &http,
        port,
        &bot_id,
        json!({
            "routineId": "weekly-bad-dow",
            "title": "잘못된 요일",
            "scheduleMode": "weekly",
            "daysOfWeek": ["funday"],
            "timeOfDay": "09:00",
            "timezone": "Asia/Seoul",
            "paused": false
        }),
    )
    .await;
    let weekly_missing_rid = create_routine_ok(
        &http,
        port,
        &bot_id,
        json!({
            "routineId": "weekly-missing-dow",
            "title": "요일 누락",
            "scheduleMode": "weekly",
            "timeOfDay": "09:00",
            "timezone": "Asia/Seoul",
            "paused": false
        }),
    )
    .await;
    let empty_slots_rid = create_routine_ok(
        &http,
        port,
        &bot_id,
        json!({
            "routineId": "feb-31-cron",
            "title": "도래하지 않는 크론",
            "scheduleMode": "custom",
            "cron": "0 9 31 2 *",
            "timezone": "Asia/Seoul",
            "paused": false
        }),
    )
    .await;

    let cfg = DeskConfig::new(server.base_url(), TEST_TOKEN).expect("desk config");
    let client = DeskClient::new(cfg).expect("desk client");

    let (st_bad_rid, body_bad_rid) = post_auth(
        &http,
        port,
        &format!("/api/bots/{bot_id}/routines/bad%2Frid/run"),
        json!({ "dryRun": true }),
    )
    .await;
    assert_eq!(st_bad_rid, StatusCode::BAD_REQUEST);
    assert_eq!(body_bad_rid["error"]["code"], "invalid_routine_id");

    let (st_bad_patch_rid, body_bad_patch_rid) = send_request(
        &http,
        port,
        reqwest::Method::PATCH,
        &format!("/api/bots/{bot_id}/routines/bad%ZZrid"),
        Some(TEST_TOKEN),
        Some(&json!({ "paused": true })),
    )
    .await;
    assert_eq!(st_bad_patch_rid, StatusCode::BAD_REQUEST);
    assert_eq!(body_bad_patch_rid["error"]["code"], "invalid_routine_id");

    for rid in [&qh_str_rid, &qh_bad_tz_rid] {
        let (st, raw) = post_auth(
            &http,
            port,
            &format!("/api/bots/{bot_id}/routines/{rid}/run"),
            json!({ "dryRun": true }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(
            raw["dryRun"]["quietHours"].is_null(),
            "raw dryRun.quietHours must be null for invalid input, got {}",
            raw["dryRun"]["quietHours"]
        );
        assert!(dry_run_has_code(&raw, "errors", "invalid_quiet_hours"));

        let typed = client
            .dry_run_bot_routine_preview(&bot_id, rid)
            .await
            .expect("DeskClient::dry_run_bot_routine_preview must succeed");
        assert!(!typed.ok);
        assert_eq!(typed.state, "FAILED");
        assert!(!typed.dry_run.valid);
        assert!(!typed.dry_run.would_execute);
        assert!(typed.dry_run.quiet_hours.is_none());
        assert!(
            typed
                .dry_run
                .errors
                .iter()
                .any(|e| e == "invalid_quiet_hours")
        );
    }

    let (st, raw_valid) = post_auth(
        &http,
        port,
        &format!("/api/bots/{bot_id}/routines/{qh_valid_rid}/run"),
        json!({ "dryRun": true }),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        raw_valid["dryRun"]["quietHours"],
        json!({ "start": "09:00", "end": "18:00", "timezone": "Asia/Seoul" })
    );
    let typed_valid = client
        .dry_run_bot_routine_preview(&bot_id, &qh_valid_rid)
        .await
        .expect("valid normalized quietHours preview");
    assert!(typed_valid.ok);
    assert_eq!(typed_valid.state, "NEEDS_YOU");
    assert!(typed_valid.dry_run.valid);
    assert_eq!(
        typed_valid.dry_run.quiet_hours,
        Some(RoutineQuietHours {
            start: "09:00".to_string(),
            end: "18:00".to_string(),
            timezone: Some("Asia/Seoul".to_string()),
        })
    );
    assert!(
        typed_valid
            .dry_run
            .warnings
            .iter()
            .any(|w| w == "next_slot_in_quiet_hours")
    );

    let typed_weekly_bad = client
        .dry_run_bot_routine_preview(&bot_id, &weekly_bad_rid)
        .await
        .expect("weekly bad dow preview");
    assert!(!typed_weekly_bad.ok);
    assert_eq!(typed_weekly_bad.state, "FAILED");
    assert!(!typed_weekly_bad.dry_run.valid);
    assert!(!typed_weekly_bad.dry_run.would_execute);
    assert!(
        typed_weekly_bad
            .dry_run
            .errors
            .iter()
            .any(|e| e == "invalid_days_of_week")
    );

    let typed_weekly_missing = client
        .dry_run_bot_routine_preview(&bot_id, &weekly_missing_rid)
        .await
        .expect("weekly missing dow preview");
    assert!(typed_weekly_missing.ok);
    assert_eq!(typed_weekly_missing.state, "NEEDS_YOU");
    assert!(
        typed_weekly_missing
            .dry_run
            .warnings
            .iter()
            .any(|w| w == "missing_days_of_week")
    );

    let typed_empty_slots = client
        .dry_run_bot_routine_preview(&bot_id, &empty_slots_rid)
        .await
        .expect("empty slot cron preview");
    assert!(!typed_empty_slots.ok);
    assert_eq!(typed_empty_slots.state, "FAILED");
    assert!(!typed_empty_slots.dry_run.valid);
    assert!(!typed_empty_slots.dry_run.would_execute);
    assert!(typed_empty_slots.dry_run.next_scheduled_slot_ms.is_none());
    assert!(
        typed_empty_slots
            .dry_run
            .errors
            .iter()
            .any(|e| e == "invalid_cron")
    );

    assert!(
        get_auth_ok(&http, port, &format!("/api/bots/{bot_id}/runs")).await["runs"]
            .as_array()
            .expect("runs")
            .is_empty()
    );
    assert!(read_invocation_lines(&inv_log).is_empty());
    assert!(server.root().join("afdesk-home").is_dir());

    server.shutdown();
}
