#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::capability::{ProbeCtx, snapshot_value};
use af_desk_server::providers::SupportedProvider;
use af_desk_server::providers::agy::{probe_agy_quota_with_options, probe_agy_setup_for_account};
use af_desk_server::providers::agy_usage_probe::{
    AGY_PROBE_USAGE_JSON_ARGS, AGY_PROBE_VERSION_ARGS, AGY_USAGE_PROBE_ALLOW_ISOLATED_ACCOUNTS,
    AGY_USAGE_PROBE_CACHE_TTL, AGY_USAGE_PROBE_ENABLED, AGY_USAGE_PROBE_MIN_VERSION,
    AGY_USAGE_PROBE_TIMEOUT, AgyProbeCommand, AgyQuotaProbeCache, AgyUsageProbeOptions,
    AgyUsageProbeOutcome, extract_agy_usage_windows, is_class_b_off_value,
    is_parent_session_env_key, meets_min_usage_probe_version, parse_agy_usage_probe_output,
    parse_semver_triple,
};
use af_desk_server::setup_status::{SetupProbeEnv, SetupStatusCache};
use serde_json::json;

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

#[tokio::test]
async fn default_production_switch_is_off_with_dedicated_15s_timeout_and_never_spawns_agy() {
    const {
        assert!(!AGY_USAGE_PROBE_ENABLED);
        assert!(!AGY_USAGE_PROBE_ALLOW_ISOLATED_ACCOUNTS);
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
    assert!(!prod_opts.is_active());
    assert!(!prod_opts.allow_isolated_accounts);
    assert_eq!(prod_opts.timeout, Duration::from_secs(15));

    let root = unique_temp_dir("default-off");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    fs::create_dir_all(&home_dir).expect("home");
    let spawned_marker = root.join("spawned.marker");

    write_fake_agy(
        &bin_dir,
        &format!(
            "#!/bin/sh\necho spawned >> '{}'\nexit 0\n",
            spawned_marker.display()
        ),
    );

    let prod_env = SetupProbeEnv::for_production(&root);
    assert!(!prod_env.agy_usage_probe_enabled);
    assert_eq!(prod_env.command_timeout, Duration::from_secs(5));
    assert_eq!(prod_env.agy_usage_probe_timeout, Duration::from_secs(15));

    let isolated_env =
        SetupProbeEnv::for_isolated_path(bin_dir.clone(), home_dir.clone(), Duration::from_secs(2));
    assert!(!isolated_env.agy_usage_probe_enabled);

    let cache = SetupStatusCache::default();
    cache.configure_for_test(Some(isolated_env), Some(Duration::from_secs(300)));

    let status = cache.get_status(&root, false, true).await;
    let agy = status
        .checks
        .iter()
        .find(|c| c.id == "agy")
        .expect("agy check");
    assert!(agy.installed);
    assert_eq!(agy.state, "unknown");
    assert_eq!(agy.logged_in, None);
    assert!(agy.login_deferred_to_session);
    assert_eq!(agy.message, "세션 시작 시 확인");
    assert!(!spawned_marker.exists());

    let quota = SupportedProvider::Agy
        .probe_quota(&root, &home_dir, Some(&bin_dir.display().to_string()), None)
        .await;
    assert_eq!(quota, None);
    assert!(!spawned_marker.exists());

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
    fs::create_dir_all(&home_dir).expect("home");
    let spawned_marker = root.join("spawned.marker");

    write_fake_agy(
        &bin_dir,
        &format!(
            "#!/bin/sh\necho spawned >> '{}'\nexit 0\n",
            spawned_marker.display()
        ),
    );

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

    let _ = fs::remove_dir_all(&root);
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

    assert!(is_parent_session_env_key("CLAUDECODE"));
    assert!(is_parent_session_env_key("CODEX_THREAD_ID"));
    assert!(is_parent_session_env_key("AF_HOST_SESSION"));
    assert!(is_parent_session_env_key("ANTIGRAVITY_AGENT"));
    assert!(is_parent_session_env_key("ANTIGRAVITY_CSRF_TOKEN"));
    assert!(!is_parent_session_env_key("AGY_HOME"));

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
            {{\"id\": \"gemini-weekly\", \"name\": \"Weekly\", \"window\": \"weekly\", \"remaining_fraction\": 0.85, \"reset_time\": \"2026-12-13T00:00:00Z\"}},\n\
            {{\"id\": \"gemini-5h\", \"name\": \"5h\", \"window\": \"5h\", \"remaining_fraction\": 0.45, \"reset_time\": \"2026-12-06T18:00:00Z\"}}\n\
          ]\n\
        }},\n\
        {{\n\
          \"name\": \"partner\",\n\
          \"description\": \"Partner pool\",\n\
          \"buckets\": [\n\
            {{\"id\": \"partner-weekly\", \"name\": \"Weekly\", \"window\": \"weekly\", \"remaining_fraction\": 0.05, \"reset_time\": \"2026-12-13T00:00:00Z\"}},\n\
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
            .with_agy_usage_probe(true);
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
        !w.window_id.contains("private-owner@example.invalid")
            && !w.window_id.contains("fake-probe-secret-token-value")
            && w.window_id != "top-envelope-not-a-window"
    }));
    let gw = windows
        .iter()
        .find(|w| w.window_id == "gemini-weekly")
        .expect("gemini-weekly");
    assert!((gw.used_percent.expect("used") - 15.0).abs() < 1e-6);
    assert_eq!(gw.status, "allowed");
    assert_eq!(gw.resets_at.as_deref(), Some("2026-12-13T00:00:00+00:00"));

    let g5 = windows
        .iter()
        .find(|w| w.window_id == "gemini-5h")
        .expect("gemini-5h");
    assert!((g5.used_percent.expect("used") - 55.0).abs() < 1e-6);
    assert_eq!(g5.status, "allowed");

    let pw = windows
        .iter()
        .find(|w| w.window_id == "partner-weekly")
        .expect("partner-weekly");
    assert!((pw.used_percent.expect("used") - 95.0).abs() < 1e-6);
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
fn grouped_buckets_disambiguate_colliding_ids_and_redact_tainted_group_names() {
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
}

#[tokio::test]
async fn p2_non_zero_exit_distinguishes_logged_out_vs_fail_closed_unknown() {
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
            .with_agy_usage_probe(true),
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
    let status_json = cache.get_status(&root, false, true).await;
    let agy_json = status_json
        .checks
        .iter()
        .find(|c| c.id == "agy")
        .expect("agy");
    assert_eq!(agy_json.state, "missing");
    assert_eq!(agy_json.logged_in, Some(false));

    fs::write(&mode_file, "transient_crash").expect("mode");
    let status_err = cache.get_status(&root, false, true).await;
    let agy_err = status_err
        .checks
        .iter()
        .find(|c| c.id == "agy")
        .expect("agy");
    assert_eq!(agy_err.state, "unknown");
    assert_eq!(agy_err.logged_in, None);
    assert!(agy_err.login_deferred_to_session);
    assert_eq!(agy_err.message, "세션 시작 시 확인");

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
async fn dedicated_agy_timeout_is_independent_of_command_timeout_and_times_out_fail_closed() {
    let root = unique_temp_dir("timeout");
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
if [ \"$mode\" = \"slow_ok\" ]; then\n\
  /bin/sleep 0.3\n\
  echo '{{\"status\":\"SUCCESS\",\"command\":{{\"name\":\"usage\",\"data\":{{\"groups\":[]}}}}}}'\n\
  exit 0\n\
fi\n\
exec /bin/sleep 5\n",
            mode_file.display()
        ),
    );

    let node_bin = bin_dir.join("node");
    fs::write(&node_bin, "#!/bin/sh\n/bin/sleep 0.35\necho 'v24.1.0'\n").expect("write fake node");
    fs::set_permissions(&node_bin, fs::Permissions::from_mode(0o755)).expect("chmod node");

    fs::write(&mode_file, "slow_ok").expect("slow ok");
    let env_longer_agy = SetupProbeEnv::for_isolated_path(
        bin_dir.clone(),
        home_dir.clone(),
        Duration::from_millis(120),
    )
    .with_agy_usage_probe(true)
    .with_agy_usage_probe_timeout(Duration::from_millis(2000));
    let status_cache = SetupStatusCache::default();
    status_cache.configure_for_test(Some(env_longer_agy), Some(Duration::from_secs(300)));
    let combined = status_cache.get_status(&root, false, true).await;
    let ok_check = combined
        .checks
        .iter()
        .find(|c| c.id == "agy")
        .expect("agy check");
    assert_eq!(ok_check.state, "ok");
    assert_eq!(ok_check.logged_in, Some(true));
    let node_check = combined
        .checks
        .iter()
        .find(|c| c.id == "node")
        .expect("node check");
    assert_eq!(node_check.state, "warning");
    assert!(node_check.detail.as_deref().unwrap_or("").contains("초과"));

    fs::write(&mode_file, "hang").expect("hang");
    let env_short_agy =
        SetupProbeEnv::for_isolated_path(bin_dir.clone(), home_dir.clone(), Duration::from_secs(5))
            .with_agy_usage_probe(true)
            .with_agy_usage_probe_timeout(Duration::from_millis(250));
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

    let quota_cache = AgyQuotaProbeCache::default();
    let opts =
        AgyUsageProbeOptions::for_test(true, Duration::from_millis(250), Duration::from_secs(300));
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
async fn malformed_json_empty_object_and_error_status_fail_closed_to_unknown() {
    assert_eq!(
        parse_agy_usage_probe_output(Some(0), false, None, "{broken", ""),
        AgyUsageProbeOutcome::Unknown
    );
    assert_eq!(
        parse_agy_usage_probe_output(Some(0), false, None, "", ""),
        AgyUsageProbeOutcome::Unknown
    );
    assert_eq!(
        parse_agy_usage_probe_output(Some(0), false, None, "{}", ""),
        AgyUsageProbeOutcome::Unknown
    );
    assert_eq!(
        parse_agy_usage_probe_output(
            Some(0),
            false,
            None,
            r#"{"status":"ERROR","command":{"name":"usage"}}"#,
            ""
        ),
        AgyUsageProbeOutcome::Unknown
    );
    assert_eq!(
        parse_agy_usage_probe_output(
            Some(0),
            false,
            None,
            r#"{"status":"SUCCESS","id":"not-a-rate-limit-window"}"#,
            ""
        ),
        AgyUsageProbeOutcome::Unknown
    );
    assert_eq!(
        parse_agy_usage_probe_output(
            Some(0),
            false,
            None,
            r#"{"status":"ok","id":"health-ping"}"#,
            ""
        ),
        AgyUsageProbeOutcome::Unknown
    );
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

    let env = SetupProbeEnv::for_isolated_path(bin_dir, home_dir, Duration::from_secs(2))
        .with_agy_usage_probe(true);
    let check = SupportedProvider::Agy.probe_setup(&env).await;
    assert_eq!(check.state, "unknown");
    assert_eq!(check.logged_in, None);
    assert_eq!(check.message, "세션 시작 시 확인");
    assert_eq!(check.detail, None);
    let serialized = serde_json::to_string(&check).expect("serialize");
    assert!(!serialized.contains("leak@example.invalid"));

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
echo '{{\"status\":\"SUCCESS\",\"command\":{{\"name\":\"usage\"}}}}'\n\
exit 0\n",
            usage_hits.display()
        ),
    );

    let env =
        SetupProbeEnv::for_isolated_path(bin_dir.clone(), home_dir.clone(), Duration::from_secs(2))
            .with_agy_usage_probe(true);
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
async fn t5_caches_invoke_once_within_ttl_and_p3_skips_isolated_accounts_by_default() {
    let root = unique_temp_dir("t5-cache");
    let data_dir = root.join("data");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&home_dir).expect("home");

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
            .with_agy_usage_probe(true),
        ),
        Some(AGY_USAGE_PROBE_CACHE_TTL),
    );

    let s1 = setup_cache.get_status(&data_dir, false, false).await;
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
        2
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

    let isolated_account = json!({
        "id": "acc-isolated",
        "providerKind": "agy",
        "authMode": "subscription_cli",
        "profileIsolation": "isolated_dir",
        "profileDir": "profiles/acc-isolated"
    });
    let setup_env =
        SetupProbeEnv::for_isolated_path(bin_dir.clone(), home_dir.clone(), Duration::from_secs(2))
            .with_agy_usage_probe(true);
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
        4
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

    let cap_before = snapshot_value(&ProbeCtx::default());

    let env = SetupProbeEnv::for_isolated_path(bin_dir, home_dir, Duration::from_secs(2))
        .with_agy_usage_probe(true);
    let check_in = SupportedProvider::Agy.probe_setup(&env).await;
    assert_eq!(check_in.logged_in, Some(true));
    let cap_after_in = snapshot_value(&ProbeCtx::default());

    fs::write(&state_file, "out").expect("state out");
    let check_out = SupportedProvider::Agy.probe_setup(&env).await;
    assert_eq!(check_out.logged_in, Some(false));
    let cap_after_out = snapshot_value(&ProbeCtx::default());

    assert_eq!(cap_before, cap_after_in);
    assert_eq!(cap_before, cap_after_out);

    let _ = fs::set_permissions(&oauth_cred, fs::Permissions::from_mode(0o600));
    let _ = fs::set_permissions(&token_cred, fs::Permissions::from_mode(0o600));
    let _ = fs::remove_dir_all(&root);
}
