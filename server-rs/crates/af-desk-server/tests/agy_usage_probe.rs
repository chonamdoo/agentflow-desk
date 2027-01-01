#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::capability::{ProbeCtx, snapshot_value};
use af_desk_server::providers::SupportedProvider;
use af_desk_server::providers::agy::{
    build_agy_probe_child_env, probe_agy_quota_with_options, probe_agy_setup_for_account,
};
use af_desk_server::providers::agy_usage_probe::{
    AGY_PROBE_USAGE_JSON_ARGS, AGY_PROBE_VERSION_ARGS, AGY_USAGE_PROBE_ALLOW_ISOLATED_ACCOUNTS,
    AGY_USAGE_PROBE_CACHE_TTL, AGY_USAGE_PROBE_ENABLED, AGY_USAGE_PROBE_MIN_VERSION,
    AGY_USAGE_PROBE_TIMEOUT, AgyProbeCommand, AgyQuotaCacheKey, AgyQuotaProbeCache,
    AgyUsageFailureKind, AgyUsageProbeOptions, AgyUsageProbeOutcome, AgyUsageProbeOutputInput,
    AgyUsageUnavailableReason, UNSHIP_TRIGGER, extract_agy_usage_windows, is_class_b_off,
    is_class_b_off_value, is_parent_session_env_key, meets_min_usage_probe_version,
    parse_agy_usage_probe_output, parse_agy_usage_probe_report, parse_semver_triple,
};
use af_desk_server::publish_credential::always_stripped_publish_env_keys;
use af_desk_server::setup_status::{SetupProbeEnv, SetupStatusCache};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

struct ChildServerGuard {
    child: Child,
}

impl Drop for ChildServerGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn http_get(port: u16, token: &str, path: &str) -> (StatusCode, Value) {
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
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"))
        .body(Full::new(bytes::Bytes::new()))
        .expect("build request");
    let res = sender.send_request(req).await.expect("send request");
    let status = res.status();
    let raw = res
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-agy-usage-probe-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write_fake_agy(bin_dir: &Path, script: &str) {
    fs::create_dir_all(bin_dir).expect("mkdir bin");
    let path = bin_dir.join("agy");
    fs::write(&path, script).expect("write fake agy");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod fake agy");
}

fn pid_is_alive(pid: &str) -> bool {
    Command::new("/bin/kill")
        .args(["-0", pid])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn pgid_is_alive(pgid: &str) -> bool {
    let target = format!("-{pgid}");
    Command::new("/bin/kill")
        .args(["-0", "--", &target])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[tokio::test]
async fn default_production_switch_is_on_with_dedicated_15s_timeout_and_respects_class_b_off() {
    const {
        assert!(AGY_USAGE_PROBE_ENABLED);
        assert!(!AGY_USAGE_PROBE_ALLOW_ISOLATED_ACCOUNTS);
        assert!(!UNSHIP_TRIGGER.is_empty());
    }
    assert_eq!(AGY_USAGE_PROBE_MIN_VERSION, (1, 5, 22));
    assert_eq!(AGY_USAGE_PROBE_CACHE_TTL, Duration::from_secs(300));
    assert_eq!(AGY_USAGE_PROBE_TIMEOUT, Duration::from_secs(15));
    assert_eq!(AgyProbeCommand::Version.args(), &AGY_PROBE_VERSION_ARGS);
    assert_eq!(
        AgyProbeCommand::UsageJson.args(),
        &AGY_PROBE_USAGE_JSON_ARGS
    );
    let prod_opts = AgyUsageProbeOptions::production();
    assert!(prod_opts.enabled);
    assert_eq!(prod_opts.is_active(), !is_class_b_off());
    assert!(prod_opts.with_class_b_off(false).is_active());
    assert!(!prod_opts.with_class_b_off(true).is_active());
    assert!(!prod_opts.allow_isolated_accounts);
    assert_eq!(prod_opts.timeout, Duration::from_secs(15));
    assert_eq!(prod_opts.cache_ttl, Duration::from_secs(300));

    let root = unique_temp_dir("default-on");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    fs::create_dir_all(&home_dir).expect("home");
    let argv_log = root.join("argv.log");

    write_fake_agy(
        &bin_dir,
        &format!(
            "#!/bin/sh\n\
printf '%s\\n' \"$*\" >> '{}'\n\
if [ \"$1\" = \"--version\" ]; then\n\
  echo 'agy 1.5.25'\n\
  exit 0\n\
fi\n\
if [ \"$1\" = \"usage\" ] && [ \"$2\" = \"--json\" ]; then\n\
  echo '{{\"status\":\"SUCCESS\",\"command\":{{\"name\":\"usage\",\"data\":{{\"groups\":[{{\"name\":\"gemini\",\"buckets\":[{{\"id\":\"gemini-5h\",\"window\":\"5h\",\"remaining_fraction\":0.7}}]}}]}}}}}}'\n\
  exit 0\n\
fi\n\
exit 99\n",
            argv_log.display()
        ),
    );

    let prod_env = SetupProbeEnv::for_production(&root);
    assert!(prod_env.agy_usage_probe_enabled);
    assert_eq!(prod_env.command_timeout, Duration::from_secs(5));
    assert_eq!(prod_env.agy_usage_probe_timeout, Duration::from_secs(15));

    let isolated_env =
        SetupProbeEnv::for_isolated_path(bin_dir.clone(), home_dir.clone(), Duration::from_secs(2))
            .with_class_b_off(false);
    assert!(isolated_env.agy_usage_probe_enabled);

    let cache = SetupStatusCache::default();
    cache.configure_for_test(Some(isolated_env), Some(Duration::from_secs(300)));

    let status = cache.get_status(&root, false, true).await;
    let agy = status
        .checks
        .iter()
        .find(|c| c.id == "agy")
        .expect("agy check");
    assert!(agy.installed);
    assert_eq!(agy.version.as_deref(), Some("1.5.25"));
    assert_eq!(agy.state, "ok");
    assert_eq!(agy.logged_in, Some(true));
    assert!(!agy.login_deferred_to_session);
    assert_eq!(agy.message, "로그인됨");

    let mut quota_opts = AgyUsageProbeOptions::production().with_class_b_off(false);
    quota_opts.allow_system_dirs = false;
    let quota_cache = AgyQuotaProbeCache::default();
    let windows = probe_agy_quota_with_options(
        &quota_cache,
        &root,
        &home_dir,
        Some(&bin_dir.display().to_string()),
        None,
        &quota_opts,
        true,
    )
    .await
    .expect("quota windows");
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0].window_id, "gemini-5h");
    assert!((windows[0].used_percent.expect("used") - 30.0).abs() < 1e-6);

    let argv_lines: Vec<String> = fs::read_to_string(&argv_log)
        .expect("argv log")
        .lines()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        argv_lines,
        vec!["--version", "usage --json", "--version", "usage --json"]
    );

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn class_b_off_disables_probe_even_when_opted_in() {
    assert!(is_class_b_off_value(Some("1")));
    assert!(is_class_b_off_value(Some(" 1 ")));
    assert!(!is_class_b_off_value(Some("0")));
    assert!(!is_class_b_off_value(None));

    let root = unique_temp_dir("class-b-off");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    let data_dir = root.join("data");
    let lock_home = root.join("lock");
    fs::create_dir_all(&home_dir).expect("home");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&lock_home).expect("lock");
    let spawned_marker = root.join("spawned.marker");

    write_fake_agy(
        &bin_dir,
        &format!(
            "#!/bin/sh\necho spawned >> '{}'\nexit 0\n",
            spawned_marker.display()
        ),
    );

    let default_env_suppressed =
        SetupProbeEnv::for_isolated_path(bin_dir.clone(), home_dir.clone(), Duration::from_secs(2))
            .with_class_b_off(true);
    assert!(default_env_suppressed.agy_usage_probe_enabled);
    let default_check = SupportedProvider::Agy
        .probe_setup(&default_env_suppressed)
        .await;
    assert!(default_check.installed);
    assert_eq!(default_check.state, "unknown");
    assert_eq!(default_check.logged_in, None);
    assert!(default_check.login_deferred_to_session);
    assert_eq!(default_check.message, "세션 시작 시 확인");
    assert!(!spawned_marker.exists());

    let env =
        SetupProbeEnv::for_isolated_path(bin_dir.clone(), home_dir.clone(), Duration::from_secs(2))
            .with_agy_usage_probe(true)
            .with_class_b_off(true);

    let check = SupportedProvider::Agy.probe_setup(&env).await;
    assert!(check.installed);
    assert_eq!(check.state, "unknown");
    assert_eq!(check.logged_in, None);
    assert_eq!(check.message, "세션 시작 시 확인");
    assert!(!spawned_marker.exists());

    let quota_cache = AgyQuotaProbeCache::default();
    let prod_suppressed = AgyUsageProbeOptions::production().with_class_b_off(true);
    let quota_prod = probe_agy_quota_with_options(
        &quota_cache,
        &root,
        &home_dir,
        Some(&bin_dir.display().to_string()),
        None,
        &prod_suppressed,
        true,
    )
    .await;
    assert_eq!(quota_prod, None);
    assert!(!spawned_marker.exists());

    let opts =
        AgyUsageProbeOptions::for_test(true, Duration::from_secs(2), Duration::from_secs(300))
            .with_class_b_off(true);
    let quota = probe_agy_quota_with_options(
        &quota_cache,
        &root,
        &home_dir,
        Some(&bin_dir.display().to_string()),
        None,
        &opts,
        true,
    )
    .await;
    assert_eq!(quota, None);
    assert!(!spawned_marker.exists());

    let token = "agy-class-b-off-probe-token-0123456789";
    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{token}\n")).expect("write token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod 0600");

    let mut child =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"))
            .env("AFDESK_B_OFF", "1")
            .env(
                "AFDESK_MIGRATIONS_DIR",
                af_desk_db::test_support::migrations_dir(),
            )
            .env("HOME", &home_dir)
            .env("PATH", format!("{}:/usr/bin:/bin", bin_dir.display()))
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                "0",
                "--token-file",
                token_path.to_str().expect("token path"),
                "--lock-home",
                lock_home.to_str().expect("lock path"),
                "--data-dir",
                data_dir.to_str().expect("data path"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("stdout pipe");
    let _guard = ChildServerGuard { child };
    let mut reader = BufReader::new(stdout);
    let mut ready_line = String::new();
    let n = reader.read_line(&mut ready_line).expect("ready line");
    assert!(n > 0, "server exited before ready line");
    let ready: Value = serde_json::from_str(ready_line.trim()).expect("parse ready");
    let port = ready["port"].as_u64().expect("ready port") as u16;

    let (st, setup_body) = http_get(port, token, "/api/setup/status?refresh=1").await;
    assert_eq!(st, StatusCode::OK, "body={setup_body}");
    let agy_http = setup_body["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .find(|c| c["id"] == "agy")
        .expect("agy check");
    assert_eq!(agy_http["installed"], json!(true));
    assert_eq!(agy_http["state"], "unknown");
    assert_eq!(agy_http["loggedIn"], Value::Null);
    assert_eq!(agy_http["loginDeferredToSession"], json!(true));
    assert_eq!(agy_http["message"], "세션 시작 시 확인");
    assert!(!spawned_marker.exists());

    drop(_guard);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn child_env_builder_strips_parent_session_subscription_and_publish_credential_vars() {
    assert!(is_parent_session_env_key("CLAUDECODE"));
    assert!(is_parent_session_env_key("CODEX_THREAD_ID"));
    assert!(is_parent_session_env_key("AF_HOST_SESSION"));
    assert!(is_parent_session_env_key("ANTIGRAVITY_AGENT"));
    assert!(is_parent_session_env_key("ANTIGRAVITY_CSRF_TOKEN"));
    assert!(!is_parent_session_env_key("AGY_HOME"));

    let publish_keys = always_stripped_publish_env_keys();
    assert_eq!(publish_keys.len(), 3);

    let mut parent = vec![
        ("USER".to_string(), "tester".to_string()),
        ("TMPDIR".to_string(), "/tmp".to_string()),
        ("CLAUDECODE".to_string(), "1".to_string()),
        ("CODEX_THREAD_ID".to_string(), "th-123".to_string()),
        ("AF_HOST_SESSION".to_string(), "sess-456".to_string()),
        ("ANTIGRAVITY_AGENT".to_string(), "1".to_string()),
        (
            "ANTIGRAVITY_CSRF_TOKEN".to_string(),
            "csrf-secret-value".to_string(),
        ),
        ("GEMINI_API_KEY".to_string(), "gm-secret-key".to_string()),
        ("GOOGLE_API_KEY".to_string(), "g-secret-key".to_string()),
        (
            "GOOGLE_APPLICATION_CREDENTIALS".to_string(),
            "/tmp/creds.json".to_string(),
        ),
        (
            "AGY_CLI_FORCE_FILE_TOKEN_STORAGE".to_string(),
            "1".to_string(),
        ),
        ("GH_TOKEN".to_string(), "gh-secret-token".to_string()),
    ];
    for key in publish_keys {
        parent.push(((*key).to_string(), "pub-secret-value".to_string()));
    }

    let mut account_env = BTreeMap::new();
    account_env.insert(
        "AGY_HOME".to_string(),
        "/tmp/home/.gemini/antigravity-cli".to_string(),
    );

    let child =
        build_agy_probe_child_env(&parent, "/tmp/bin", Path::new("/tmp/home"), &account_env);
    assert_eq!(child.get("USER").map(String::as_str), Some("tester"));
    assert_eq!(child.get("TMPDIR").map(String::as_str), Some("/tmp"));
    assert_eq!(child.get("PATH").map(String::as_str), Some("/tmp/bin"));
    assert_eq!(child.get("HOME").map(String::as_str), Some("/tmp/home"));
    assert_eq!(
        child.get("AGY_CLI_DISABLE_AUTO_UPDATE").map(String::as_str),
        Some("true")
    );
    assert_eq!(child.get("MISE_OFFLINE").map(String::as_str), Some("1"));
    assert_eq!(
        child.get("AQUA_DISABLE_LAZY_INSTALL").map(String::as_str),
        Some("true")
    );
    assert_eq!(
        child.get("AGY_HOME").map(String::as_str),
        Some("/tmp/home/.gemini/antigravity-cli")
    );
    for stripped in [
        "CLAUDECODE",
        "CODEX_THREAD_ID",
        "AF_HOST_SESSION",
        "ANTIGRAVITY_AGENT",
        "ANTIGRAVITY_CSRF_TOKEN",
        "GEMINI_API_KEY",
        "GOOGLE_API_KEY",
        "GOOGLE_APPLICATION_CREDENTIALS",
        "AGY_CLI_FORCE_FILE_TOKEN_STORAGE",
        "GH_TOKEN",
    ] {
        assert!(
            !child.contains_key(stripped),
            "forbidden env var {stripped} leaked into child env"
        );
    }
    for key in publish_keys {
        assert!(
            !child.contains_key(*key),
            "publish credential env var {key} leaked into child env"
        );
    }

    let parent_without_pub_iso: Vec<(String, String)> = parent
        .iter()
        .filter(|(k, _)| k != publish_keys[0])
        .cloned()
        .collect();
    let child_local = build_agy_probe_child_env(
        &parent_without_pub_iso,
        "/tmp/bin",
        Path::new("/tmp/home"),
        &account_env,
    );
    assert_eq!(
        child_local.get("GH_TOKEN").map(String::as_str),
        Some("gh-secret-token")
    );

    let mut isolated_env = account_env.clone();
    isolated_env.insert(
        "AGY_CLI_FORCE_FILE_TOKEN_STORAGE".to_string(),
        "1".to_string(),
    );
    isolated_env.insert("MISE_OFFLINE".to_string(), "0".to_string());
    let child_iso =
        build_agy_probe_child_env(&parent, "/tmp/bin", Path::new("/tmp/home"), &isolated_env);
    assert_eq!(
        child_iso
            .get("AGY_CLI_FORCE_FILE_TOKEN_STORAGE")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(child_iso.get("MISE_OFFLINE").map(String::as_str), Some("0"));
    assert_eq!(
        child_iso
            .get("AQUA_DISABLE_LAZY_INSTALL")
            .map(String::as_str),
        Some("true")
    );
}

#[tokio::test]
async fn valid_agy_v1_5_25_json_sets_logged_in_true_extracts_grouped_buckets_and_omits_identifiers()
{
    let root = unique_temp_dir("valid-json");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    fs::create_dir_all(&home_dir).expect("home");
    let argv_log = root.join("argv.log");
    let env_log = root.join("env.log");

    write_fake_agy(
        &bin_dir,
        &format!(
            "#!/bin/sh\n\
printf '%s\\n' \"$*\" >> '{}'\n\
if [ \"$1\" = \"--version\" ]; then\n\
  echo 'agy 1.5.25'\n\
  exit 0\n\
fi\n\
if [ \"$1\" = \"usage\" ] && [ \"$2\" = \"--json\" ]; then\n\
  /bin/cat >/dev/null\n\
  printf 'AUTO_UPDATE=%s\\n' \"$AGY_CLI_DISABLE_AUTO_UPDATE\" > '{}'\n\
  printf 'AGY_HOME=%s\\n' \"$AGY_HOME\" >> '{}'\n\
  printf 'GEMINI_API_KEY=%s\\n' \"$GEMINI_API_KEY\" >> '{}'\n\
  printf 'CLAUDECODE=%s\\n' \"$CLAUDECODE\" >> '{}'\n\
  printf 'ANTIGRAVITY_AGENT=%s\\n' \"$ANTIGRAVITY_AGENT\" >> '{}'\n\
  printf 'ANTIGRAVITY_CSRF_TOKEN=%s\\n' \"$ANTIGRAVITY_CSRF_TOKEN\" >> '{}'\n\
  /bin/cat <<'JSON'\n\
{{\n\
  \"id\": \"top-envelope-not-a-window\",\n\
  \"status\": \"SUCCESS\",\n\
  \"error\": null,\n\
  \"conversation_id\": \"\",\n\
  \"duration_seconds\": 0,\n\
  \"num_turns\": 0,\n\
  \"response\": \"Usage summary\",\n\
  \"email\": \"private-owner@example.invalid\",\n\
  \"accountId\": \"acct-secret-9988\",\n\
  \"token\": \"ya29.fake-secret-token-value\",\n\
  \"usage\": {{\n\
    \"cache_read_tokens\": 0,\n\
    \"input_tokens\": 0,\n\
    \"output_tokens\": 0,\n\
    \"thinking_tokens\": 0,\n\
    \"total_tokens\": 0\n\
  }},\n\
  \"command\": {{\n\
    \"name\": \"usage\",\n\
    \"data\": {{\n\
      \"description\": \"Plan usage\",\n\
      \"groups\": [\n\
        {{\n\
          \"name\": \"gemini\",\n\
          \"description\": \"Gemini pool\",\n\
          \"buckets\": [\n\
            {{\"id\": \"gemini-weekly\", \"name\": \"Weekly\", \"window\": \"weekly\", \"status\": \"status-leak@example.invalid\", \"remaining_fraction\": 0.85, \"reset_time\": \"2026-12-13T00:00:00Z\"}},\n\
            {{\"id\": \"gemini-5h\", \"name\": \"5h\", \"window\": \"5h\", \"status\": \"Bearer secret-status-token-999\", \"remaining_fraction\": 0.45, \"reset_time\": \"2026-12-06T18:00:00Z\"}}\n\
          ]\n\
        }},\n\
        {{\n\
          \"name\": \"partner\",\n\
          \"description\": \"Partner pool\",\n\
          \"buckets\": [\n\
            {{\"id\": \"partner-weekly\", \"name\": \"Weekly\", \"window\": \"weekly\", \"remaining_fraction\": 0.18, \"reset_time\": \"2026-12-13T00:00:00Z\"}},\n\
            {{\"id\": \"partner-5h\", \"name\": \"5h\", \"window\": \"5h\", \"remaining_fraction\": 0.0, \"reset_time\": \"2026-12-06T18:00:00Z\"}},\n\
            {{\"id\": \"private-owner@example.invalid\", \"window\": \"5h\", \"remaining_fraction\": 0.5}},\n\
            {{\"id\": \"Bearer fake-probe-secret-token-value\", \"window\": \"5h\", \"remaining_fraction\": 0.5}}\n\
          ]\n\
        }}\n\
      ]\n\
    }}\n\
  }}\n\
}}\n\
JSON\n\
  exit 0\n\
fi\n\
exit 99\n",
            argv_log.display(),
            env_log.display(),
            env_log.display(),
            env_log.display(),
            env_log.display(),
            env_log.display(),
            env_log.display(),
        ),
    );

    let env =
        SetupProbeEnv::for_isolated_path(bin_dir.clone(), home_dir.clone(), Duration::from_secs(2))
            .with_agy_usage_probe(true)
            .with_class_b_off(false);
    let check = SupportedProvider::Agy.probe_setup(&env).await;
    assert!(check.installed);
    assert_eq!(check.version.as_deref(), Some("1.5.25"));
    assert_eq!(check.state, "ok");
    assert_eq!(check.logged_in, Some(true));
    assert!(!check.login_deferred_to_session);
    assert_eq!(check.message, "로그인됨");
    assert_eq!(check.account, None);
    assert_eq!(check.fix, None);
    assert_eq!(check.detail, None);

    let serialized = serde_json::to_string(&check).expect("serialize SetupCheck");
    for secret in [
        "private-owner@example.invalid",
        "status-leak@example.invalid",
        "secret-status-token-999",
        "acct-secret-9988",
        "ya29.fake-secret-token-value",
    ] {
        assert!(!serialized.contains(secret), "leaked {secret}");
    }

    let env_text = fs::read_to_string(&env_log).expect("env log");
    assert!(env_text.contains("AUTO_UPDATE=true"));
    assert!(env_text.contains(&format!(
        "AGY_HOME={}",
        home_dir.join(".gemini").join("antigravity-cli").display()
    )));
    assert!(env_text.contains("GEMINI_API_KEY=\n"));
    assert!(env_text.contains("CLAUDECODE=\n"));
    assert!(env_text.contains("ANTIGRAVITY_AGENT=\n"));
    assert!(env_text.contains("ANTIGRAVITY_CSRF_TOKEN=\n"));

    let argv_lines: Vec<String> = fs::read_to_string(&argv_log)
        .expect("argv log")
        .lines()
        .map(ToString::to_string)
        .collect();
    assert_eq!(argv_lines, vec!["--version", "usage --json"]);

    let quota_cache = AgyQuotaProbeCache::default();
    let opts =
        AgyUsageProbeOptions::for_test(true, Duration::from_secs(2), Duration::from_secs(300));
    let windows = probe_agy_quota_with_options(
        &quota_cache,
        &root,
        &home_dir,
        Some(&bin_dir.display().to_string()),
        None,
        &opts,
        true,
    )
    .await
    .expect("windows");

    assert_eq!(windows.len(), 4);
    assert!(windows.iter().all(|w| {
        matches!(w.status.as_str(), "ok" | "warning" | "limited")
            && !w.window_id.contains("private-owner@example.invalid")
            && !w.window_id.contains("fake-probe-secret-token-value")
            && !w.status.contains("status-leak@example.invalid")
            && !w.status.contains("secret-status-token-999")
            && w.window_id != "top-envelope-not-a-window"
    }));
    let gw = windows
        .iter()
        .find(|w| w.window_id == "gemini-weekly")
        .expect("gemini-weekly");
    assert!((gw.used_percent.expect("used") - 15.0).abs() < 1e-6);
    assert_eq!(gw.status, "ok");
    assert_eq!(gw.resets_at.as_deref(), Some("2026-12-13T00:00:00+00:00"));

    let g5 = windows
        .iter()
        .find(|w| w.window_id == "gemini-5h")
        .expect("gemini-5h");
    assert!((g5.used_percent.expect("used") - 55.0).abs() < 1e-6);
    assert_eq!(g5.status, "ok");

    let pw = windows
        .iter()
        .find(|w| w.window_id == "partner-weekly")
        .expect("partner-weekly");
    assert!((pw.used_percent.expect("used") - 82.0).abs() < 1e-6);
    assert_eq!(pw.status, "warning");

    let p5 = windows
        .iter()
        .find(|w| w.window_id == "partner-5h")
        .expect("partner-5h");
    assert!((p5.used_percent.expect("used") - 100.0).abs() < 1e-6);
    assert_eq!(p5.status, "limited");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn grouped_buckets_disambiguate_colliding_ids_80char_truncation_and_same_named_groups() {
    let payload = json!({
        "status": "SUCCESS",
        "command": {
            "name": "usage",
            "data": {
                "groups": [
                    {
                        "name": "gemini",
                        "buckets": [
                            {"id": "weekly", "window": "weekly", "remaining_fraction": 0.86, "reset_time": "2026-12-13T00:00:00Z"},
                            {"id": "5h", "window": "5h", "remaining_fraction": 0.46, "reset_time": "2026-12-06T18:00:00Z"}
                        ]
                    },
                    {
                        "name": "owner-leak@example.invalid",
                        "buckets": [
                            {"id": "weekly", "window": "weekly", "remaining_fraction": 0.06, "reset_time": "2026-12-13T00:00:00Z"},
                            {"id": "5h", "window": "5h", "remaining_fraction": 0.14, "reset_time": "2026-12-06T18:00:00Z"}
                        ]
                    }
                ]
            }
        }
    });
    let windows = extract_agy_usage_windows(&payload);
    assert_eq!(windows.len(), 4);
    assert!(
        windows
            .iter()
            .all(|w| !w.window_id.contains("owner-leak@example.invalid"))
    );
    let ids: Vec<&str> = windows.iter().map(|w| w.window_id.as_str()).collect();
    assert_eq!(
        ids,
        vec!["gemini:weekly", "gemini:5h", "group-1:weekly", "group-1:5h"]
    );
    assert!((windows[0].used_percent.expect("used") - 14.0).abs() < 1e-6);
    assert!((windows[2].used_percent.expect("used") - 94.0).abs() < 1e-6);
    assert_eq!(windows[2].status, "warning");

    let long_prefix = "p".repeat(80);
    let long_a = format!("{long_prefix}-alpha");
    let long_b = format!("{long_prefix}-beta");
    let three_same_and_long = json!({
        "status": "SUCCESS",
        "command": {
            "name": "usage",
            "data": {
                "groups": [
                    {"name": "pool", "buckets": [{"id": "weekly", "window": "weekly", "remaining_fraction": 0.9}]},
                    {"name": "pool", "buckets": [{"id": "weekly", "window": "weekly", "remaining_fraction": 0.5}]},
                    {"name": "pool", "buckets": [{"id": "weekly", "window": "weekly", "remaining_fraction": 0.1}]},
                    {
                        "name": "long",
                        "buckets": [
                            {"id": long_a, "window": "5h", "remaining_fraction": 0.7},
                            {"id": long_b, "window": "5h", "remaining_fraction": 0.3}
                        ]
                    }
                ]
            }
        }
    });
    let disambiguated = extract_agy_usage_windows(&three_same_and_long);
    assert_eq!(disambiguated.len(), 5);
    let unique_ids: std::collections::HashSet<&str> =
        disambiguated.iter().map(|w| w.window_id.as_str()).collect();
    assert_eq!(unique_ids.len(), 5);
    assert!(
        disambiguated
            .iter()
            .all(|w| w.window_id.chars().count() <= 80)
    );
    assert!((disambiguated[0].used_percent.expect("used") - 10.0).abs() < 1e-6);
    assert!((disambiguated[1].used_percent.expect("used") - 50.0).abs() < 1e-6);
    assert!((disambiguated[2].used_percent.expect("used") - 90.0).abs() < 1e-6);
    assert!((disambiguated[3].used_percent.expect("used") - 30.0).abs() < 1e-6);
    assert!((disambiguated[4].used_percent.expect("used") - 70.0).abs() < 1e-6);
}

#[tokio::test]
async fn p2_non_zero_exit_distinguishes_logged_out_vs_fail_closed_unknown() {
    assert_eq!(
        parse_agy_usage_probe_output(Some(1), false, None, "", "TLS authentication error"),
        AgyUsageProbeOutcome::Unknown
    );
    assert_eq!(
        parse_agy_usage_probe_output(
            Some(1),
            false,
            None,
            "",
            "403 Forbidden: org quota API disabled"
        ),
        AgyUsageProbeOutcome::Unknown
    );
    for (exit_code, stdout, stderr, expected_outcome) in [
        (
            Some(1),
            "",
            "Error: Please sign in to view account usage.",
            AgyUsageProbeOutcome::Unknown,
        ),
        (
            Some(1),
            "",
            "Error: Please sign in to view account usage. Launch the CLI without arguments to sign in.",
            AgyUsageProbeOutcome::Unknown,
        ),
        (
            Some(0),
            r#"{"status":"ERROR","message":"Please sign in to view account usage."}"#,
            "",
            AgyUsageProbeOutcome::Unknown,
        ),
        (
            Some(0),
            r#"{"error":{"message":"Please sign in to view account usage."}}"#,
            "",
            AgyUsageProbeOutcome::Unknown,
        ),
        (
            Some(1),
            "",
            "Please sign in to view account usage. Not logged in.",
            AgyUsageProbeOutcome::LoggedOut,
        ),
        (
            Some(1),
            "",
            "No quota summary is available for this account.",
            AgyUsageProbeOutcome::Unknown,
        ),
        (
            Some(0),
            "No quota summary is available for this account.",
            "",
            AgyUsageProbeOutcome::Unknown,
        ),
    ] {
        assert_eq!(
            parse_agy_usage_probe_output(exit_code, false, None, stdout, stderr),
            expected_outcome,
            "exit={exit_code:?} stdout={stdout:?} stderr={stderr:?}"
        );
    }
    let no_quota_report = parse_agy_usage_probe_report(&AgyUsageProbeOutputInput {
        account_id: "default:agy",
        auth_generation: 0,
        exit_code: Some(1),
        timed_out: false,
        spawn_error: None,
        stdout: "",
        stderr: "No quota summary is available for this account.",
        min_interval: Duration::from_secs(300),
    });
    assert_eq!(
        no_quota_report.unavailable_reason,
        Some(AgyUsageUnavailableReason::NotSupported)
    );
    assert_eq!(
        no_quota_report.failure_kind,
        Some(AgyUsageFailureKind::NoQuotaSummary)
    );
    assert!(!no_quota_report.account_confirmed);
    assert!(!no_quota_report.triggers_login_command);
    assert!(no_quota_report.preserves_prior_records);

    let root = unique_temp_dir("nonzero");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    fs::create_dir_all(&home_dir).expect("home");
    let mode_file = root.join("mode.txt");

    write_fake_agy(
        &bin_dir,
        &format!(
            "#!/bin/sh\n\
if [ \"$1\" = \"--version\" ]; then\n\
  echo '1.5.25'\n\
  exit 0\n\
fi\n\
read -r mode < '{}'\n\
if [ \"$mode\" = \"p2_empty_home\" ]; then\n\
  echo 'Not logged in. Please log in to continue.' >&2\n\
  exit 1\n\
fi\n\
if [ \"$mode\" = \"p2_not_authenticated\" ]; then\n\
  echo 'Error: Not authenticated. Run agy --login.' >&2\n\
  exit 1\n\
fi\n\
if [ \"$mode\" = \"logged_out_json\" ]; then\n\
  echo '{{\"loggedIn\": false}}'\n\
  exit 0\n\
fi\n\
if [ \"$mode\" = \"tls_auth_err\" ]; then\n\
  echo 'TLS authentication error during handshake' >&2\n\
  exit 1\n\
fi\n\
if [ \"$mode\" = \"forbidden_org\" ]; then\n\
  echo '403 Forbidden: org quota API disabled' >&2\n\
  exit 1\n\
fi\n\
echo 'temporary backend failure 503' >&2\n\
exit 2\n",
            mode_file.display()
        ),
    );

    fs::write(&mode_file, "p2_empty_home").expect("mode");
    let cache = SetupStatusCache::default();
    cache.configure_for_test(
        Some(
            SetupProbeEnv::for_isolated_path(
                bin_dir.clone(),
                home_dir.clone(),
                Duration::from_secs(2),
            )
            .with_agy_usage_probe(true)
            .with_class_b_off(false),
        ),
        Some(Duration::from_secs(300)),
    );
    let status = cache.get_status(&root, false, true).await;
    assert!(!status.ready);
    let agy = status.checks.iter().find(|c| c.id == "agy").expect("agy");
    assert_eq!(agy.state, "missing");
    assert_eq!(agy.logged_in, Some(false));
    assert!(!agy.login_deferred_to_session);
    assert_eq!(
        agy.fix.as_ref().map(|f| f.command.as_str()),
        Some("agy acp --login")
    );

    fs::write(&mode_file, "p2_not_authenticated").expect("mode");
    cache.invalidate_provider("agy");
    let status_unauth = cache.get_status(&root, false, true).await;
    assert!(!status_unauth.ready);
    let agy_unauth = status_unauth
        .checks
        .iter()
        .find(|c| c.id == "agy")
        .expect("agy");
    assert_eq!(agy_unauth.state, "missing");
    assert_eq!(agy_unauth.logged_in, Some(false));
    assert!(!agy_unauth.login_deferred_to_session);

    fs::write(&mode_file, "logged_out_json").expect("mode");
    cache.invalidate_provider("agy");
    let status_json = cache.get_status(&root, false, true).await;
    let agy_json = status_json
        .checks
        .iter()
        .find(|c| c.id == "agy")
        .expect("agy");
    assert_eq!(agy_json.state, "missing");
    assert_eq!(agy_json.logged_in, Some(false));

    for transient_mode in ["tls_auth_err", "forbidden_org", "transient_crash"] {
        fs::write(&mode_file, transient_mode).expect("mode");
        cache.invalidate_provider("agy");
        let status_err = cache.get_status(&root, false, true).await;
        let agy_err = status_err
            .checks
            .iter()
            .find(|c| c.id == "agy")
            .expect("agy");
        assert_eq!(agy_err.state, "unknown", "mode={transient_mode}");
        assert_eq!(agy_err.logged_in, None, "mode={transient_mode}");
        assert!(agy_err.login_deferred_to_session, "mode={transient_mode}");
        assert_eq!(
            agy_err.message, "세션 시작 시 확인",
            "mode={transient_mode}"
        );
    }

    let quota_cache = AgyQuotaProbeCache::default();
    let opts =
        AgyUsageProbeOptions::for_test(true, Duration::from_secs(2), Duration::from_secs(300));
    let quota = probe_agy_quota_with_options(
        &quota_cache,
        &root,
        &home_dir,
        Some(&bin_dir.display().to_string()),
        None,
        &opts,
        true,
    )
    .await;
    assert_eq!(quota, None);

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn dedicated_agy_timeout_is_independent_of_command_timeout_and_reaps_child_and_grandchild() {
    let root = unique_temp_dir("timeout");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    fs::create_dir_all(&home_dir).expect("home");
    let mode_file = root.join("mode.txt");
    let child_pid_file = root.join("child.pid");
    let gc_pid_file = root.join("gc.pid");

    write_fake_agy(
        &bin_dir,
        &format!(
            "#!/bin/sh\n\
read -r mode < '{}'\n\
if [ \"$1\" = \"--version\" ]; then\n\
  if [ \"$mode\" = \"slow_version\" ]; then\n\
    /bin/sleep 3\n\
  fi\n\
  echo '1.5.25'\n\
  exit 0\n\
fi\n\
if [ \"$mode\" = \"slow_ok\" ]; then\n\
  /bin/sleep 2.5\n\
  echo '{{\"status\":\"SUCCESS\",\"command\":{{\"name\":\"usage\",\"data\":{{\"groups\":[]}}}}}}'\n\
  exit 0\n\
fi\n\
printf '%s\\n' \"$$\" > '{}'\n\
/bin/sleep 30 &\n\
gc_pid=$!\n\
printf '%s\\n' \"$gc_pid\" > '{}'\n\
wait \"$gc_pid\"\n",
            mode_file.display(),
            child_pid_file.display(),
            gc_pid_file.display(),
        ),
    );

    let node_bin = bin_dir.join("node");
    fs::write(&node_bin, "#!/bin/sh\n/bin/sleep 3\necho 'v24.1.0'\n").expect("write fake node");
    fs::set_permissions(&node_bin, fs::Permissions::from_mode(0o755)).expect("chmod node");

    fs::write(&mode_file, "slow_ok").expect("slow ok");
    let env_longer_agy =
        SetupProbeEnv::for_isolated_path(bin_dir.clone(), home_dir.clone(), Duration::from_secs(2))
            .with_agy_usage_probe(true)
            .with_agy_usage_probe_timeout(Duration::from_secs(8))
            .with_class_b_off(false);
    let status_cache = SetupStatusCache::default();
    status_cache.configure_for_test(Some(env_longer_agy), Some(Duration::from_secs(300)));
    let combined = status_cache.get_status(&root, false, true).await;
    let ok_check = combined
        .checks
        .iter()
        .find(|c| c.id == "agy")
        .expect("agy check");
    assert_eq!(ok_check.state, "ok", "ok_check={ok_check:?}");
    assert_eq!(ok_check.logged_in, Some(true));
    let node_check = combined
        .checks
        .iter()
        .find(|c| c.id == "node")
        .expect("node check");
    assert_eq!(node_check.state, "warning");
    assert!(node_check.detail.as_deref().unwrap_or("").contains("초과"));

    fs::write(&mode_file, "slow_version").expect("slow version");
    let env_slow_ver = SetupProbeEnv::for_isolated_path(
        bin_dir.clone(),
        home_dir.clone(),
        Duration::from_millis(350),
    )
    .with_agy_usage_probe(true)
    .with_agy_usage_probe_timeout(Duration::from_millis(3000))
    .with_class_b_off(false);
    let slow_ver_check = SupportedProvider::Agy.probe_setup(&env_slow_ver).await;
    assert_eq!(slow_ver_check.state, "unknown");
    assert_eq!(slow_ver_check.logged_in, None);
    assert_eq!(slow_ver_check.version, None);
    assert_eq!(slow_ver_check.message, "세션 시작 시 확인");

    fs::write(&mode_file, "hang").expect("hang");
    let _ = fs::remove_file(&child_pid_file);
    let _ = fs::remove_file(&gc_pid_file);
    let env_short_agy =
        SetupProbeEnv::for_isolated_path(bin_dir.clone(), home_dir.clone(), Duration::from_secs(5))
            .with_agy_usage_probe(true)
            .with_agy_usage_probe_timeout(Duration::from_millis(450))
            .with_class_b_off(false);
    let timeout_check = SupportedProvider::Agy.probe_setup(&env_short_agy).await;
    assert!(timeout_check.installed);
    assert_eq!(timeout_check.version.as_deref(), Some("1.5.25"));
    assert_eq!(timeout_check.state, "unknown");
    assert_eq!(timeout_check.logged_in, None);
    assert!(timeout_check.login_deferred_to_session);
    assert_eq!(timeout_check.message, "세션 시작 시 확인");
    assert!(
        timeout_check
            .detail
            .as_deref()
            .unwrap_or("")
            .contains("초과")
    );

    let child_pid = fs::read_to_string(&child_pid_file)
        .expect("child pid written")
        .trim()
        .to_string();
    let gc_pid = fs::read_to_string(&gc_pid_file)
        .expect("grandchild pid written")
        .trim()
        .to_string();
    assert!(!child_pid.is_empty());
    assert!(!gc_pid.is_empty());

    let child_alive = pid_is_alive(&child_pid);
    let gc_alive = pid_is_alive(&gc_pid);
    let group_alive = pgid_is_alive(&child_pid);
    if gc_alive {
        let _ = Command::new("/bin/kill").args(["-9", &gc_pid]).status();
    }
    if child_alive {
        let _ = Command::new("/bin/kill").args(["-9", &child_pid]).status();
    }
    assert!(
        !child_alive,
        "timed-out child {child_pid} must be reaped before probe returns"
    );
    assert!(
        !gc_alive,
        "timed-out grandchild {gc_pid} must be killed before probe returns"
    );
    assert!(
        !group_alive,
        "timed-out process group -{child_pid} must have no survivors"
    );

    let _ = fs::remove_file(&child_pid_file);
    let _ = fs::remove_file(&gc_pid_file);
    let quota_cache = AgyQuotaProbeCache::default();
    let opts =
        AgyUsageProbeOptions::for_test(true, Duration::from_millis(450), Duration::from_secs(300));
    let quota = probe_agy_quota_with_options(
        &quota_cache,
        &root,
        &home_dir,
        Some(&bin_dir.display().to_string()),
        None,
        &opts,
        true,
    )
    .await;
    assert_eq!(quota, None);
    let q_gc_pid = fs::read_to_string(&gc_pid_file)
        .expect("quota grandchild pid written")
        .trim()
        .to_string();
    let q_gc_alive = pid_is_alive(&q_gc_pid);
    if q_gc_alive {
        let _ = Command::new("/bin/kill").args(["-9", &q_gc_pid]).status();
    }
    assert!(
        !q_gc_alive,
        "quota probe grandchild {q_gc_pid} must be killed on timeout"
    );

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn malformed_json_empty_object_and_fail_open_shapes_fail_closed_to_unknown() {
    for fail_closed_stdout in [
        "{broken",
        "",
        "{}",
        r#"{"models":[]}"#,
        r#"{"windows":["garbage"]}"#,
        r#"{"models":[{"id":"gemini-4-neon"}]}"#,
        r#"{"status":"allowed","id":"health-ping"}"#,
        r#"{"status":"SUCCESS","id":"not-a-rate-limit-window"}"#,
        r#"{"status":"ok","id":"health-ping"}"#,
        r#"{"status":"SUCCESS","command":{"name":"usage"}}"#,
        r#"{"status":"ERROR","command":{"name":"usage","data":{"groups":[]}}}"#,
    ] {
        assert_eq!(
            parse_agy_usage_probe_output(Some(0), false, None, fail_closed_stdout, ""),
            AgyUsageProbeOutcome::Unknown,
            "payload must fail closed: {fail_closed_stdout}"
        );
    }
    assert_eq!(
        parse_agy_usage_probe_output(
            Some(0),
            false,
            None,
            r#"{"status":"ERROR","response":"Not logged in"}"#,
            ""
        ),
        AgyUsageProbeOutcome::LoggedOut
    );
    assert_eq!(
        parse_agy_usage_probe_output(Some(1), false, None, "{\"loggedIn\":true}", ""),
        AgyUsageProbeOutcome::Unknown
    );

    let root = unique_temp_dir("malformed");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    fs::create_dir_all(&home_dir).expect("home");

    write_fake_agy(
        &bin_dir,
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo '1.5.25'\n  exit 0\nfi\necho 'not-valid-json email=leak@example.invalid'\nexit 0\n",
    );

    let env =
        SetupProbeEnv::for_isolated_path(bin_dir.clone(), home_dir.clone(), Duration::from_secs(2))
            .with_agy_usage_probe(true)
            .with_class_b_off(false);
    let check = SupportedProvider::Agy.probe_setup(&env).await;
    assert_eq!(check.state, "unknown");
    assert_eq!(check.logged_in, None);
    assert_eq!(check.message, "세션 시작 시 확인");
    assert_eq!(check.detail, None);
    let serialized = serde_json::to_string(&check).expect("serialize");
    assert!(!serialized.contains("leak@example.invalid"));

    write_fake_agy(
        &bin_dir,
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo '1.5.25'\n  exit 0\nfi\necho '{\"status\":\"SUCCESS\",\"command\":{\"name\":\"usage\",\"data\":{\"groups\":[]}}}'\nexit 0\n",
    );
    let empty_groups_setup = SupportedProvider::Agy.probe_setup(&env).await;
    assert_eq!(empty_groups_setup.logged_in, Some(true));
    let quota_cache = AgyQuotaProbeCache::default();
    let opts =
        AgyUsageProbeOptions::for_test(true, Duration::from_secs(2), Duration::from_secs(300));
    let empty_groups_quota = probe_agy_quota_with_options(
        &quota_cache,
        &root,
        &home_dir,
        Some(&bin_dir.display().to_string()),
        None,
        &opts,
        true,
    )
    .await;
    assert_eq!(empty_groups_quota, None);

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn below_min_version_skips_usage_command_and_stays_unknown() {
    assert_eq!(parse_semver_triple("agy 1.5.21"), Some((1, 5, 21)));
    assert_eq!(parse_semver_triple("1.5.22-rc.1"), Some((1, 5, 22)));
    assert!(!meets_min_usage_probe_version("1.5.21"));
    assert!(meets_min_usage_probe_version("1.5.22"));
    assert!(meets_min_usage_probe_version("1.5.25"));

    let root = unique_temp_dir("low-version");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    fs::create_dir_all(&home_dir).expect("home");
    let usage_hits = root.join("usage.hits");

    write_fake_agy(
        &bin_dir,
        &format!(
            "#!/bin/sh\n\
if [ \"$1\" = \"--version\" ]; then\n\
  echo 'agy 1.5.21'\n\
  exit 0\n\
fi\n\
echo hit >> '{}'\n\
echo '{{\"status\":\"SUCCESS\",\"command\":{{\"name\":\"usage\",\"data\":{{\"groups\":[]}}}}}}'\n\
exit 0\n",
            usage_hits.display()
        ),
    );

    let env =
        SetupProbeEnv::for_isolated_path(bin_dir.clone(), home_dir.clone(), Duration::from_secs(2))
            .with_agy_usage_probe(true)
            .with_class_b_off(false);
    let check = SupportedProvider::Agy.probe_setup(&env).await;
    assert!(check.installed);
    assert_eq!(check.version.as_deref(), Some("1.5.21"));
    assert_eq!(check.state, "unknown");
    assert_eq!(check.logged_in, None);
    assert!(!usage_hits.exists());

    let quota_cache = AgyQuotaProbeCache::default();
    let opts =
        AgyUsageProbeOptions::for_test(true, Duration::from_secs(2), Duration::from_secs(300));
    let quota = probe_agy_quota_with_options(
        &quota_cache,
        &root,
        &home_dir,
        Some(&bin_dir.display().to_string()),
        None,
        &opts,
        true,
    )
    .await;
    assert_eq!(quota, None);
    assert!(!usage_hits.exists());

    write_fake_agy(
        &bin_dir,
        &format!(
            "#!/bin/sh\n\
if [ \"$1\" = \"--version\" ]; then\n\
  echo 'version failure' >&2\n\
  exit 1\n\
fi\n\
echo hit >> '{}'\n\
exit 0\n",
            usage_hits.display()
        ),
    );
    let err_ver_check = SupportedProvider::Agy.probe_setup(&env).await;
    assert!(err_ver_check.installed);
    assert_eq!(err_ver_check.version, None);
    assert_eq!(err_ver_check.state, "unknown");
    assert_eq!(err_ver_check.logged_in, None);
    assert_eq!(err_ver_check.message, "세션 시작 시 확인");
    assert!(!usage_hits.exists());

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn t5_caches_invoke_once_within_ttl_expires_single_flights_and_skips_isolated_p3() {
    let root = unique_temp_dir("t5-cache");
    let data_dir = root.join("data");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    let other_home_dir = root.join("other-home");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&home_dir).expect("home");
    fs::create_dir_all(&other_home_dir).expect("other home");

    let setup_hits = root.join("setup-usage.hits");
    let acct_log = root.join("acct-usage.log");

    write_fake_agy(
        &bin_dir,
        &format!(
            "#!/bin/sh\n\
if [ \"$1\" = \"--version\" ]; then\n\
  echo 'agy 1.5.25'\n\
  exit 0\n\
fi\n\
if [ \"$1\" = \"usage\" ] && [ \"$2\" = \"--json\" ]; then\n\
  echo hit >> '{}'\n\
  printf '%s|%s\\n' \"$AGY_HOME\" \"$AGY_CLI_FORCE_FILE_TOKEN_STORAGE\" >> '{}'\n\
  case \"$AGY_HOME\" in\n\
    *acc-isolated*)\n\
      [ \"$HOME\" = \"$AGY_HOME\" ] || exit 2\n\
      echo '{{\"status\":\"SUCCESS\",\"command\":{{\"name\":\"usage\",\"data\":{{\"groups\":[{{\"name\":\"g\",\"buckets\":[{{\"id\":\"iso-5h\",\"window\":\"5h\",\"remaining_fraction\":0.12}}]}}]}}}}}}'\n\
      ;;\n\
    *)\n\
      echo '{{\"status\":\"SUCCESS\",\"command\":{{\"name\":\"usage\",\"data\":{{\"groups\":[{{\"name\":\"g\",\"buckets\":[{{\"id\":\"def-5h\",\"window\":\"5h\",\"remaining_fraction\":0.88}}]}}]}}}}}}'\n\
      ;;\n\
  esac\n\
  exit 0\n\
fi\n\
exit 1\n",
            setup_hits.display(),
            acct_log.display()
        ),
    );

    let setup_cache = SetupStatusCache::default();
    setup_cache.configure_for_test(
        Some(
            SetupProbeEnv::for_isolated_path(
                bin_dir.clone(),
                home_dir.clone(),
                Duration::from_secs(2),
            )
            .with_agy_usage_probe(true)
            .with_class_b_off(false),
        ),
        Some(AGY_USAGE_PROBE_CACHE_TTL),
    );

    let cold = setup_cache.get_status(&data_dir, false, false).await;
    assert_eq!(
        cold.checks
            .iter()
            .find(|c| c.id == "agy")
            .unwrap()
            .logged_in,
        None
    );
    assert!(!setup_hits.exists());
    let s1 = setup_cache.get_status(&data_dir, false, true).await;
    let s2 = setup_cache.get_status(&data_dir, false, false).await;
    let s3 = setup_cache.get_status(&data_dir, false, false).await;
    for s in [&s1, &s2, &s3] {
        let agy = s.checks.iter().find(|c| c.id == "agy").expect("agy");
        assert_eq!(agy.logged_in, Some(true));
    }
    assert_eq!(
        fs::read_to_string(&setup_hits)
            .expect("setup hits")
            .lines()
            .count(),
        1
    );

    let _ = setup_cache.get_status(&data_dir, false, true).await;
    assert_eq!(
        fs::read_to_string(&setup_hits)
            .expect("setup hits")
            .lines()
            .count(),
        1
    );

    let _ = fs::remove_file(&acct_log);
    let quota_cache = AgyQuotaProbeCache::default();
    let opts =
        AgyUsageProbeOptions::for_test(true, Duration::from_secs(2), AGY_USAGE_PROBE_CACHE_TTL);
    let bin_path_str = bin_dir.display().to_string();

    let default_a1 = probe_agy_quota_with_options(
        &quota_cache,
        &data_dir,
        &home_dir,
        Some(&bin_path_str),
        None,
        &opts,
        false,
    )
    .await
    .expect("default quota");
    let default_a2 = probe_agy_quota_with_options(
        &quota_cache,
        &data_dir,
        &home_dir,
        Some(&bin_path_str),
        None,
        &opts,
        false,
    )
    .await
    .expect("cached default quota");
    assert!((default_a1[0].used_percent.expect("used") - 12.0).abs() < 1e-6);
    assert!((default_a2[0].used_percent.expect("used") - 12.0).abs() < 1e-6);

    fs::create_dir_all(data_dir.join("profiles/acc-isolated")).unwrap();
    let isolated_account = json!({
        "id": "acc-isolated",
        "providerKind": "agy",
        "authMode": "subscription_cli",
        "profileIsolation": "isolated_dir",
        "profileDir": "profiles/acc-isolated"
    });
    let setup_env =
        SetupProbeEnv::for_isolated_path(bin_dir.clone(), home_dir.clone(), Duration::from_secs(2))
            .with_agy_usage_probe(true)
            .with_class_b_off(false);
    let isolated_setup =
        probe_agy_setup_for_account(&setup_env, &data_dir, Some(&isolated_account)).await;
    assert!(isolated_setup.installed);
    assert_eq!(isolated_setup.state, "unknown");
    assert_eq!(isolated_setup.logged_in, None);
    assert!(isolated_setup.login_deferred_to_session);
    assert_eq!(isolated_setup.message, "세션 시작 시 확인");
    assert_eq!(
        fs::read_to_string(&acct_log)
            .expect("acct log")
            .lines()
            .count(),
        1
    );

    let default_alias_account = json!({
        "id": "default:agy",
        "providerKind": "agy",
        "authMode": "subscription_cli",
        "profileIsolation": "host_default"
    });
    let default_setup =
        probe_agy_setup_for_account(&setup_env, &data_dir, Some(&default_alias_account)).await;
    assert_eq!(default_setup.state, "ok");
    assert_eq!(default_setup.logged_in, Some(true));
    assert_eq!(
        fs::read_to_string(&acct_log)
            .expect("acct log")
            .lines()
            .count(),
        2
    );

    let skipped_iso = probe_agy_quota_with_options(
        &quota_cache,
        &data_dir,
        &home_dir,
        Some(&bin_path_str),
        Some(&isolated_account),
        &opts,
        true,
    )
    .await;
    assert_eq!(skipped_iso, None);
    assert_eq!(
        fs::read_to_string(&acct_log)
            .expect("acct log")
            .lines()
            .count(),
        2
    );

    let opts_with_iso = opts.with_isolated_accounts(true);
    let iso_b1 = probe_agy_quota_with_options(
        &quota_cache,
        &data_dir,
        &home_dir,
        Some(&bin_path_str),
        Some(&isolated_account),
        &opts_with_iso,
        false,
    )
    .await
    .expect("isolated quota");
    let iso_b2 = probe_agy_quota_with_options(
        &quota_cache,
        &data_dir,
        &home_dir,
        Some(&bin_path_str),
        Some(&isolated_account),
        &opts_with_iso,
        false,
    )
    .await
    .expect("cached isolated quota");
    assert!((iso_b1[0].used_percent.expect("used") - 88.0).abs() < 1e-6);
    assert!((iso_b2[0].used_percent.expect("used") - 88.0).abs() < 1e-6);

    let lines_before_refresh: Vec<String> = fs::read_to_string(&acct_log)
        .expect("acct log")
        .lines()
        .map(ToString::to_string)
        .collect();
    assert_eq!(lines_before_refresh.len(), 3);
    assert!(lines_before_refresh[0].ends_with('|'));
    assert!(lines_before_refresh[1].ends_with('|'));
    assert!(lines_before_refresh[2].contains("profiles/acc-isolated|1"));

    let _ = probe_agy_quota_with_options(
        &quota_cache,
        &data_dir,
        &home_dir,
        Some(&bin_path_str),
        None,
        &opts,
        true,
    )
    .await;
    assert_eq!(
        fs::read_to_string(&acct_log)
            .expect("acct log")
            .lines()
            .count(),
        4
    );

    let other_home_quota = probe_agy_quota_with_options(
        &quota_cache,
        &data_dir,
        &other_home_dir,
        Some(&bin_path_str),
        None,
        &opts,
        false,
    )
    .await
    .expect("other home quota");
    assert!((other_home_quota[0].used_percent.expect("used") - 12.0).abs() < 1e-6);
    assert_eq!(
        fs::read_to_string(&acct_log)
            .expect("acct log")
            .lines()
            .count(),
        5
    );

    let key_a = AgyQuotaCacheKey::from_probe_env(&bin_dir.join("agy"), &home_dir, "same", false);
    let key_b =
        AgyQuotaCacheKey::from_probe_env(&bin_dir.join("agy"), &other_home_dir, "same", false);
    let key_c = AgyQuotaCacheKey::from_probe_env(&bin_dir.join("agy"), &home_dir, "same", true);
    assert_ne!(key_a, key_b);
    assert_ne!(key_a, key_c);

    let api_key_account = json!({
        "id": "acc-apikey",
        "providerKind": "agy",
        "authMode": "api_key"
    });
    let api_setup =
        probe_agy_setup_for_account(&setup_env, &data_dir, Some(&api_key_account)).await;
    assert_eq!(api_setup.state, "unknown");
    assert_eq!(api_setup.logged_in, None);
    assert_eq!(api_setup.message, "세션 시작 시 확인");
    let api_quota = probe_agy_quota_with_options(
        &quota_cache,
        &data_dir,
        &home_dir,
        Some(&bin_path_str),
        Some(&api_key_account),
        &opts_with_iso,
        true,
    )
    .await;
    assert_eq!(api_quota, None);
    assert_eq!(
        fs::read_to_string(&acct_log)
            .expect("acct log")
            .lines()
            .count(),
        5
    );

    let sf_hits = root.join("singleflight.hits");
    write_fake_agy(
        &bin_dir,
        &format!(
            "#!/bin/sh\n\
if [ \"$1\" = \"--version\" ]; then\n\
  echo 'agy 1.5.25'\n\
  exit 0\n\
fi\n\
/bin/sleep 0.25\n\
echo hit >> '{}'\n\
echo '{{\"status\":\"SUCCESS\",\"command\":{{\"name\":\"usage\",\"data\":{{\"groups\":[{{\"name\":\"g\",\"buckets\":[{{\"id\":\"sf-5h\",\"window\":\"5h\",\"remaining_fraction\":0.5}}]}}]}}}}}}'\n\
exit 0\n",
            sf_hits.display()
        ),
    );
    let key_after_rewrite =
        AgyQuotaCacheKey::from_probe_env(&bin_dir.join("agy"), &home_dir, "same", false);
    assert_ne!(key_a, key_after_rewrite);

    let sf_cache = AgyQuotaProbeCache::default();
    let sf_opts =
        AgyUsageProbeOptions::for_test(true, Duration::from_secs(2), Duration::from_secs(300));
    let (r1, r2, r3) = tokio::join!(
        probe_agy_quota_with_options(
            &sf_cache,
            &data_dir,
            &home_dir,
            Some(&bin_path_str),
            None,
            &sf_opts,
            false,
        ),
        probe_agy_quota_with_options(
            &sf_cache,
            &data_dir,
            &home_dir,
            Some(&bin_path_str),
            None,
            &sf_opts,
            false,
        ),
        probe_agy_quota_with_options(
            &sf_cache,
            &data_dir,
            &home_dir,
            Some(&bin_path_str),
            None,
            &sf_opts,
            false,
        ),
    );
    assert!(r1.is_some());
    assert!(r2.is_some());
    assert!(r3.is_some());
    assert_eq!(
        fs::read_to_string(&sf_hits)
            .expect("singleflight hits")
            .lines()
            .count(),
        1
    );

    let ttl_cache = AgyQuotaProbeCache::default();
    let short_ttl_opts =
        AgyUsageProbeOptions::for_test(true, Duration::from_secs(2), Duration::from_millis(250));
    let ttl_hits = root.join("ttl.hits");
    write_fake_agy(
        &bin_dir,
        &format!(
            "#!/bin/sh\n\
if [ \"$1\" = \"--version\" ]; then\n\
  echo 'agy 1.5.25'\n\
  exit 0\n\
fi\n\
echo hit >> '{}'\n\
echo '{{\"status\":\"SUCCESS\",\"command\":{{\"name\":\"usage\",\"data\":{{\"groups\":[{{\"name\":\"g\",\"buckets\":[{{\"id\":\"ttl-5h\",\"window\":\"5h\",\"remaining_fraction\":0.5}}]}}]}}}}}}'\n\
exit 0\n",
            ttl_hits.display()
        ),
    );
    assert!(
        probe_agy_quota_with_options(
            &ttl_cache,
            &data_dir,
            &home_dir,
            Some(&bin_path_str),
            None,
            &short_ttl_opts,
            false,
        )
        .await
        .is_some()
    );
    assert!(
        probe_agy_quota_with_options(
            &ttl_cache,
            &data_dir,
            &home_dir,
            Some(&bin_path_str),
            None,
            &short_ttl_opts,
            false,
        )
        .await
        .is_some()
    );
    assert_eq!(
        fs::read_to_string(&ttl_hits)
            .expect("ttl hits before expiry")
            .lines()
            .count(),
        1
    );
    tokio::time::sleep(Duration::from_millis(320)).await;
    assert!(
        probe_agy_quota_with_options(
            &ttl_cache,
            &data_dir,
            &home_dir,
            Some(&bin_path_str),
            None,
            &short_ttl_opts,
            false,
        )
        .await
        .is_some()
    );
    assert_eq!(
        fs::read_to_string(&ttl_hits)
            .expect("ttl hits after expiry")
            .lines()
            .count(),
        2
    );

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn t1_probe_performs_no_credential_file_io_and_keeps_capability_snapshot_separate() {
    let root = unique_temp_dir("t1-no-cred-io");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    let agy_dir = home_dir.join(".gemini").join("antigravity-cli");
    fs::create_dir_all(&agy_dir).expect("agy dir");
    fs::write(agy_dir.join("settings.json"), "{}").expect("settings");

    let oauth_cred = agy_dir.join("oauth_creds.json");
    let token_cred = agy_dir.join("token.json");
    fs::write(&oauth_cred, "{\"access_token\":\"do-not-read\"}").expect("oauth");
    fs::write(&token_cred, "{\"refresh_token\":\"do-not-read\"}").expect("token");
    fs::set_permissions(&oauth_cred, fs::Permissions::from_mode(0o000)).expect("chmod 000");
    fs::set_permissions(&token_cred, fs::Permissions::from_mode(0o000)).expect("chmod 000");

    let state_file = root.join("login.state");
    fs::write(&state_file, "in").expect("state");

    write_fake_agy(
        &bin_dir,
        &format!(
            "#!/bin/sh\n\
if [ \"$1\" = \"--version\" ]; then\n\
  echo 'agy 1.5.25'\n\
  exit 0\n\
fi\n\
read -r st < '{}'\n\
if [ \"$st\" = \"in\" ]; then\n\
  echo '{{\"status\":\"SUCCESS\",\"command\":{{\"name\":\"usage\",\"data\":{{\"groups\":[{{\"name\":\"g\",\"buckets\":[{{\"id\":\"g-5h\",\"window\":\"5h\",\"remaining_fraction\":0.8}}]}}]}}}}}}'\n\
  exit 0\n\
fi\n\
echo 'Not logged in' >&2\n\
exit 1\n",
            state_file.display()
        ),
    );

    let probe_ctx = ProbeCtx::default()
        .with_live_ios_available(false)
        .with_live_android_available(false)
        .with_live_idb_available(false);
    let cap_before = snapshot_value(&probe_ctx);

    let env = SetupProbeEnv::for_isolated_path(bin_dir, home_dir, Duration::from_secs(2))
        .with_agy_usage_probe(true)
        .with_class_b_off(false);
    let check_in = SupportedProvider::Agy.probe_setup(&env).await;
    assert_eq!(check_in.logged_in, Some(true));
    let cap_after_in = snapshot_value(&probe_ctx);

    fs::write(&state_file, "out").expect("state out");
    let check_out = SupportedProvider::Agy.probe_setup(&env).await;
    assert_eq!(check_out.logged_in, Some(false));
    let cap_after_out = snapshot_value(&probe_ctx);

    assert_eq!(cap_before, cap_after_in);
    assert_eq!(cap_before, cap_after_out);

    let _ = fs::set_permissions(&oauth_cred, fs::Permissions::from_mode(0o600));
    let _ = fs::set_permissions(&token_cred, fs::Permissions::from_mode(0o600));
    let _ = fs::remove_dir_all(&root);
}
