#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::agy_account::{
    AGY_HOST_LOGIN_GUIDANCE, AGY_HOST_SHARED_CACHE_KEY, AGY_MIN_USAGE_FETCH_INTERVAL_SECS,
    AGY_MULTI_ACCOUNT_CAPABILITIES, AgyAccountIdentity, AgyAcpConnectionBinding,
    AgyAcpReconnectDecision, AgyAcpSessionTracker, AgyIdentityBlockReason, AgyIdentitySource,
    AgyIsolationStatus, AgyProfileKind, AgyReconnectReason, AgyUsageProvenance,
    AgyVerificationState, agy_supports_concurrent_multi_account, agy_supports_individual_logout,
    agy_supports_multi_account, assess_agy_account_profile, canonical_agy_account_scope_key,
    compute_agy_profile_fingerprint, evaluate_acp_reconnect, isolated_acp_home,
    reject_agy_individual_logout,
};
use af_desk_server::agy_acp::{
    AGY_ACP_ARGS, AcpTurnPlan, AgyAcpErrorCategory, classify_acp_error_category,
    classify_acp_error_code, extract_acp_non_secret_identity, run_agy_pm_turn_with_auth_records,
    run_agy_pm_turn_with_default_sandbox_and_host,
};
use af_desk_server::providers::SupportedProvider;
use af_desk_server::providers::agy::{AgyUsageProvenanceRequest, probe_agy_usage_with_provenance};
use af_desk_server::providers::agy_sandbox_profile::{
    AgyPmSandboxHostContext, AgyPmSandboxSupport,
};
use af_desk_server::providers::agy_usage_probe::{
    AgyProvenanceCachePolicy, AgyProvenanceUsageCache, AgyUsageDataSource, AgyUsageFailureKind,
    AgyUsageProbeOptions, AgyUsageProbeOutputInput, AgyUsageUnavailableReason, AgyUsageValidity,
    parse_agy_usage_probe_report,
};
use af_desk_server::session_runner::{ToolProfile, TurnPermissionPolicy};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::process::Command as TokioCommand;

const TOKEN: &str = "agy-1987-e2e-token-0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn shutdown(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn unique_temp_dir(label: &str) -> TempDirGuard {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-agy-1987-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    TempDirGuard(dir)
}

fn write_executable(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    fs::write(path, body).expect("write executable");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
}

fn minimal_acp_plan(
    prompt: &str,
    policy: TurnPermissionPolicy,
    profile: ToolProfile,
) -> AcpTurnPlan {
    AcpTurnPlan {
        dialect: af_desk_server::agy_acp::AcpDialect::Antigravity { asks_user: false },
        private_store: false,
        provider: SupportedProvider::Agy,
        prompt: prompt.to_string(),
        fallback_prompt: None,
        resume_session_id: None,
        surface_session_not_found: false,
        model: None,
        effort: None,
        tool_profile: profile,
        permission_policy: policy,
        web_url: false,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        question_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
        attachments: Vec::new(),
        extra_readable_dirs: Vec::new(),
        extra_attachment_roots: Vec::new(),
        require_inline_image: false,
    }
}

#[path = "../support/server_bin.rs"]
mod server_bin;

fn resolve_server_binary() -> PathBuf {
    server_bin::resolve_server_binary()
}

fn spawn_isolated_server(
    root: &Path,
    data_dir: &Path,
    bin_dir: &Path,
    fake_home: &Path,
) -> (u16, ChildGuard) {
    let server_bin = resolve_server_binary();
    let lock_home = root.join("lock");
    fs::create_dir_all(&lock_home).expect("mkdir lock");
    let migrations_dir = af_desk_db::test_support::migrations_dir();
    let child = af_desk_server::git_env::command_std_without_git_env(server_bin)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--lock-home",
            lock_home.to_str().expect("lock utf8"),
            "--data-dir",
            data_dir.to_str().expect("data utf8"),
            "--migrations-dir",
            migrations_dir.to_str().expect("migrations utf8"),
        ])
        .env("AFDESK_TOKEN", TOKEN)
        .env("AFDESK_TEST", "1")
        .env("AFDESK_ISOLATED_BIN_DIR", bin_dir)
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("HOME", fake_home)
        .env("PATH", bin_dir)
        .env_remove("AGY_HOME")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn af-desk-server");
    let mut guard = ChildGuard(Some(child));
    let stdout = guard
        .0
        .as_mut()
        .and_then(|c| c.stdout.take())
        .expect("stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "server exited before ready");
    let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
    let url = ready["url"].as_str().expect("url");
    let parsed = url::Url::parse(url).expect("parse url");
    let port = parsed.port().expect("port");
    (port, guard)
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
        .map(|v| serde_json::to_vec(&v).expect("encode json"))
        .unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TOKEN}"));
    if !bytes.is_empty() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build req");
    let resp = sender.send_request(req).await.expect("send req");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

#[test]
fn fail_closed_agy_capabilities_and_profile_assessment_restrict_to_single_host_login() {
    const {
        assert!(AGY_MULTI_ACCOUNT_CAPABILITIES.official_login);
        assert!(!AGY_MULTI_ACCOUNT_CAPABILITIES.identity_verification);
        assert!(!AGY_MULTI_ACCOUNT_CAPABILITIES.isolated_multi_profile);
        assert!(!AGY_MULTI_ACCOUNT_CAPABILITIES.individual_logout);
        assert!(!AGY_MULTI_ACCOUNT_CAPABILITIES.concurrent_multi_account);
        assert!(!AGY_MULTI_ACCOUNT_CAPABILITIES.per_account_usage_source);
        assert!(AGY_MULTI_ACCOUNT_CAPABILITIES.latest_version_check);
        assert!(!AGY_MULTI_ACCOUNT_CAPABILITIES.opt_in_auto_update);
        assert!(!agy_supports_multi_account());
        assert!(!agy_supports_individual_logout());
        assert!(!agy_supports_concurrent_multi_account());
        assert!(AGY_MIN_USAGE_FETCH_INTERVAL_SECS == 300);
    }

    let (logout_code, _) = reject_agy_individual_logout();
    assert_eq!(logout_code, "account_logout_unsupported");

    let root = unique_temp_dir("caps");
    let data_dir = root.0.join("data");
    let home_dir = root.0.join("home");
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&home_dir).unwrap();

    let host_uninit = assess_agy_account_profile(&data_dir, &home_dir, None, None);
    assert_eq!(host_uninit.account_id, "default:agy");
    assert_eq!(host_uninit.profile_kind, AgyProfileKind::HostSingleLogin);
    assert_eq!(host_uninit.isolation_status, AgyIsolationStatus::HostShared);
    assert_eq!(
        host_uninit.verification_state,
        AgyVerificationState::NeedsLogin
    );
    assert_eq!(host_uninit.identity_source, AgyIdentitySource::None);
    assert_eq!(
        host_uninit.usage_provenance,
        AgyUsageProvenance::HostSingleLogin
    );
    assert!(!host_uninit.supports_multi_account);
    assert!(!host_uninit.supports_individual_logout);
    assert_eq!(host_uninit.guidance_message, AGY_HOST_LOGIN_GUIDANCE);

    let host_agy_dir = home_dir.join(".gemini/antigravity-cli");
    fs::create_dir_all(&host_agy_dir).unwrap();
    fs::write(host_agy_dir.join("installation_id"), "host-instance").unwrap();
    let host_init = assess_agy_account_profile(&data_dir, &home_dir, None, None);
    assert_eq!(
        host_init.verification_state,
        AgyVerificationState::Unverified
    );
    assert_eq!(host_init.identity_source, AgyIdentitySource::None);

    let iso_account = json!({
        "id": "acc-agy-isolated",
        "providerKind": "agy",
        "authMode": "subscription_cli",
        "profileIsolation": "isolated_dir",
        "profileDir": "profiles/acc-agy-isolated"
    });
    let iso_profile = data_dir.join("profiles/acc-agy-isolated");
    let iso_state = isolated_acp_home(&iso_profile).unwrap().join("review");
    fs::create_dir_all(&iso_profile).unwrap();
    fs::create_dir_all(&iso_state).unwrap();
    fs::write(iso_state.join("installation_id"), "iso-instance").unwrap();

    let iso = assess_agy_account_profile(&data_dir, &home_dir, None, Some(&iso_account));
    assert_eq!(iso.profile_kind, AgyProfileKind::IsolatedAcpProfile);
    assert_eq!(iso.isolation_status, AgyIsolationStatus::Unsupported);
    assert_eq!(iso.verification_state, AgyVerificationState::Unsupported);
    assert_eq!(iso.identity_source, AgyIdentitySource::None);
    assert_eq!(
        iso.usage_provenance,
        AgyUsageProvenance::UnavailableUnverifiedIdentity
    );
    assert!(!iso.supports_multi_account);
    assert!(!iso.supports_individual_logout);
    assert!(!iso.supports_concurrent_multi_account);
    assert_eq!(iso.guidance_message, AGY_HOST_LOGIN_GUIDANCE);

    let api_key_account = json!({
        "id": "acc-agy-api",
        "providerKind": "agy",
        "authMode": "api_key"
    });
    let api = assess_agy_account_profile(&data_dir, &home_dir, None, Some(&api_key_account));
    assert_eq!(api.profile_kind, AgyProfileKind::ApiKey);
    assert_eq!(api.usage_provenance, AgyUsageProvenance::UnavailableApiKey);
}

#[tokio::test]
async fn usage_provenance_enforces_300s_floor_coalescing_retry_after_and_blocks_isolated_cloning() {
    let root = unique_temp_dir("usage-prov");
    let data_dir = root.0.join("data");
    let home_dir = root.0.join("home");
    let bin_dir = root.0.join("bin");
    fs::create_dir_all(data_dir.join("profiles/acc-iso-a")).unwrap();
    fs::create_dir_all(&home_dir).unwrap();
    fs::create_dir_all(&bin_dir).unwrap();

    let hit_log = root.0.join("usage.hits");
    write_executable(
        &bin_dir.join("agy"),
        &format!(
            "#!/bin/sh\n\
if [ \"$1\" = \"--version\" ]; then\n\
  echo 'agy 1.6.1'\n\
  exit 0\n\
fi\n\
/bin/sleep 0.15\n\
printf '%s\\n' \"$*\" >> '{}'\n\
echo '{{\"status\":\"success\",\"command\":{{\"name\":\"usage\",\"data\":{{\"groups\":[{{\"name\":\"g\",\"buckets\":[{{\"id\":\"5h\",\"window\":\"5h\",\"remaining_fraction\":0.75,\"resetsAt\":\"2099-01-01T00:00:00Z\"}}]}}]}}}}}}'\n\
exit 0\n",
            hit_log.display()
        ),
    );

    let cache = AgyProvenanceUsageCache::default();
    let bin_path = bin_dir.display().to_string();
    let opts =
        AgyUsageProbeOptions::for_test(true, Duration::from_secs(3), Duration::from_secs(300));
    let policy = AgyProvenanceCachePolicy::production();

    let iso_account = json!({
        "id": "acc-iso-a",
        "providerKind": "agy",
        "authMode": "subscription_cli",
        "profileIsolation": "isolated_dir",
        "profileDir": "profiles/acc-iso-a"
    });
    let iso_report = probe_agy_usage_with_provenance(
        &cache,
        &AgyUsageProvenanceRequest {
            data_dir: &data_dir,
            home: &home_dir,
            env_path: Some(&bin_path),
            account: Some(&iso_account),
            auth_generation: 1,
            options: opts,
            cache_policy: policy,
        },
    )
    .await;
    assert_eq!(iso_report.data_source, AgyUsageDataSource::Unavailable);
    assert_eq!(iso_report.validity, AgyUsageValidity::Unavailable);
    assert_eq!(
        iso_report.unavailable_reason,
        Some(AgyUsageUnavailableReason::IdentityUnverified)
    );
    assert!(!iso_report.account_confirmed);
    assert!(!iso_report.identity_verified);
    assert!(iso_report.windows.is_empty());
    assert!(!iso_report.triggers_login_command);
    assert!(iso_report.preserves_prior_records);
    assert!(!hit_log.exists());

    let host_req = AgyUsageProvenanceRequest {
        data_dir: &data_dir,
        home: &home_dir,
        env_path: Some(&bin_path),
        account: None,
        auth_generation: 1,
        options: opts,
        cache_policy: policy,
    };
    let (h1, h2, h3, h4) = tokio::join!(
        probe_agy_usage_with_provenance(&cache, &host_req),
        probe_agy_usage_with_provenance(&cache, &host_req),
        probe_agy_usage_with_provenance(&cache, &host_req),
        probe_agy_usage_with_provenance(&cache, &host_req),
    );
    assert_eq!(h1.data_source, AgyUsageDataSource::OfficialCli);
    assert_eq!(h1.validity, AgyUsageValidity::Fresh);
    assert!(h1.account_confirmed);
    assert!(!h1.identity_verified);
    assert_eq!(h1.windows.len(), 1);
    assert!((h1.windows[0].used_percent.unwrap() - 25.0).abs() < 1e-6);
    assert_eq!(h2.windows, h1.windows);
    assert_eq!(h3.windows, h1.windows);
    assert_eq!(h4.windows, h1.windows);
    assert!(h1.fetched_at.is_some());
    assert!(h1.next_fetch_allowed_at.is_some());
    assert_eq!(fs::read_to_string(&hit_log).unwrap().lines().count(), 1);

    let repeated = probe_agy_usage_with_provenance(&cache, &host_req).await;
    assert_eq!(repeated.windows, h1.windows);
    assert_eq!(fs::read_to_string(&hit_log).unwrap().lines().count(), 1);

    let host_alias = json!({
        "id": "host-alias-custom",
        "providerKind": "agy",
        "authMode": "subscription_cli",
        "profileIsolation": "host_default"
    });
    assert_eq!(
        canonical_agy_account_scope_key(AgyProfileKind::HostSingleLogin, "host-alias-custom"),
        AGY_HOST_SHARED_CACHE_KEY
    );
    let alias_cached = probe_agy_usage_with_provenance(
        &cache,
        &AgyUsageProvenanceRequest {
            account: Some(&host_alias),
            ..host_req
        },
    )
    .await;
    assert_eq!(alias_cached.account_id, "host-alias-custom");
    assert_eq!(alias_cached.windows, h1.windows);
    assert_eq!(fs::read_to_string(&hit_log).unwrap().lines().count(), 1);

    let iso_after_host = probe_agy_usage_with_provenance(
        &cache,
        &AgyUsageProvenanceRequest {
            data_dir: &data_dir,
            home: &home_dir,
            env_path: Some(&bin_path),
            account: Some(&iso_account),
            auth_generation: 1,
            options: opts,
            cache_policy: policy,
        },
    )
    .await;
    assert_eq!(iso_after_host.data_source, AgyUsageDataSource::Unavailable);
    assert!(iso_after_host.windows.is_empty());
    assert_eq!(
        iso_after_host.unavailable_reason,
        Some(AgyUsageUnavailableReason::IdentityUnverified)
    );

    let next_gen = cache.bump_generation(AGY_HOST_SHARED_CACHE_KEY);
    assert_eq!(next_gen, 2);
    let host_gen2 = probe_agy_usage_with_provenance(
        &cache,
        &AgyUsageProvenanceRequest {
            auth_generation: next_gen,
            ..host_req
        },
    )
    .await;
    assert_eq!(host_gen2.auth_generation, 2);
    assert_eq!(fs::read_to_string(&hit_log).unwrap().lines().count(), 2);

    let ok_with_stderr_warn = parse_agy_usage_probe_report(&AgyUsageProbeOutputInput {
        account_id: "default:agy",
        auth_generation: 2,
        exit_code: Some(0),
        timed_out: false,
        spawn_error: None,
        stdout: r#"{"status":"success","command":{"name":"usage","data":{"groups":[{"name":"g","buckets":[{"id":"5h","window":"5h","remaining_fraction":0.6}]}]}}}"#,
        stderr: "warning: permission denied reading optional cache file",
        min_interval: Duration::from_secs(300),
    });
    assert!(ok_with_stderr_warn.account_confirmed);
    assert_eq!(ok_with_stderr_warn.windows.len(), 1);
    assert_eq!(ok_with_stderr_warn.failure_kind, None);

    let port_4290_err = parse_agy_usage_probe_report(&AgyUsageProbeOutputInput {
        account_id: "default:agy",
        auth_generation: 2,
        exit_code: Some(1),
        timed_out: false,
        spawn_error: None,
        stdout: "",
        stderr: "dial tcp 127.0.0.1:4290: connection refused",
        min_interval: Duration::from_secs(300),
    });
    assert_eq!(
        port_4290_err.failure_kind,
        Some(AgyUsageFailureKind::TransientFetchFailed)
    );

    let empty_confirmed = parse_agy_usage_probe_report(&AgyUsageProbeOutputInput {
        account_id: "default:agy",
        auth_generation: 2,
        exit_code: Some(0),
        timed_out: false,
        spawn_error: None,
        stdout: r#"{"status":"success","command":{"name":"usage","data":{"groups":[]}}}"#,
        stderr: "",
        min_interval: Duration::from_secs(300),
    });
    assert!(empty_confirmed.account_confirmed);
    assert_eq!(empty_confirmed.data_source, AgyUsageDataSource::OfficialCli);
    assert_eq!(empty_confirmed.validity, AgyUsageValidity::Unavailable);
    assert_eq!(
        empty_confirmed.unavailable_reason,
        Some(AgyUsageUnavailableReason::NotSupported)
    );
    assert!(empty_confirmed.windows.is_empty());

    let denied = parse_agy_usage_probe_report(&AgyUsageProbeOutputInput {
        account_id: "default:agy",
        auth_generation: 2,
        exit_code: Some(1),
        timed_out: false,
        spawn_error: None,
        stdout: "",
        stderr: "403 Forbidden: PERMISSION_DENIED usage query denied by organization policy",
        min_interval: Duration::from_secs(300),
    });
    assert_eq!(
        denied.failure_kind,
        Some(AgyUsageFailureKind::UsageQueryDenied)
    );
    assert_eq!(
        denied.unavailable_reason,
        Some(AgyUsageUnavailableReason::FetchFailed)
    );
    assert!(!denied.triggers_login_command);
    assert!(denied.preserves_prior_records);

    let restricted = parse_agy_usage_probe_report(&AgyUsageProbeOutputInput {
        account_id: "default:agy",
        auth_generation: 2,
        exit_code: Some(1),
        timed_out: false,
        spawn_error: None,
        stdout: "",
        stderr: "unsupported model for quota probe",
        min_interval: Duration::from_secs(300),
    });
    assert_eq!(
        restricted.failure_kind,
        Some(AgyUsageFailureKind::ModelOrModeRestricted)
    );
    assert_eq!(
        restricted.unavailable_reason,
        Some(AgyUsageUnavailableReason::NotSupported)
    );
    assert!(!restricted.triggers_login_command);

    let rate_limited = parse_agy_usage_probe_report(&AgyUsageProbeOutputInput {
        account_id: "default:agy",
        auth_generation: 2,
        exit_code: Some(1),
        timed_out: false,
        spawn_error: None,
        stdout: "",
        stderr: "HTTP 429 Too Many Requests\nRetry-After: 420",
        min_interval: Duration::from_secs(300),
    });
    assert_eq!(
        rate_limited.failure_kind,
        Some(AgyUsageFailureKind::RateLimited {
            retry_after_secs: Some(420),
        })
    );
    assert_eq!(
        rate_limited.unavailable_reason,
        Some(AgyUsageUnavailableReason::RateLimited)
    );
    assert_eq!(rate_limited.retry_after_secs, Some(420));
    assert!(!rate_limited.triggers_login_command);

    let transient_sign_in = parse_agy_usage_probe_report(&AgyUsageProbeOutputInput {
        account_id: "default:agy",
        auth_generation: 2,
        exit_code: Some(1),
        timed_out: false,
        spawn_error: None,
        stdout: "",
        stderr: "Error: Please sign in to view account usage.",
        min_interval: Duration::from_secs(300),
    });
    assert_eq!(
        transient_sign_in.failure_kind,
        Some(AgyUsageFailureKind::TransientFetchFailed)
    );
    assert_eq!(
        transient_sign_in.unavailable_reason,
        Some(AgyUsageUnavailableReason::FetchFailed)
    );
    assert!(!transient_sign_in.triggers_login_command);
    assert!(transient_sign_in.preserves_prior_records);

    let expired = parse_agy_usage_probe_report(&AgyUsageProbeOutputInput {
        account_id: "default:agy",
        auth_generation: 2,
        exit_code: Some(1),
        timed_out: false,
        spawn_error: None,
        stdout: "",
        stderr: "Error: Not logged in. Run agy --login.",
        min_interval: Duration::from_secs(300),
    });
    assert_eq!(expired.failure_kind, Some(AgyUsageFailureKind::AuthExpired));
    assert_eq!(
        expired.unavailable_reason,
        Some(AgyUsageUnavailableReason::AuthFailed)
    );
    assert!(!expired.triggers_login_command);
    assert!(expired.preserves_prior_records);
}

#[test]
fn acp_error_classification_separates_auth_expiry_model_restriction_and_permission_denial() {
    for raw in [
        "Authentication required",
        "HTTP 401 Unauthorized",
        "OAuth session expired",
        "invalid_grant: token expired",
        "Error: not logged in",
        "PERMISSION_DENIED: insufficient authentication scopes, please re-authenticate",
    ] {
        assert_eq!(
            classify_acp_error_code(raw),
            "auth_required",
            "expected auth_required for {raw}"
        );
        assert_eq!(
            classify_acp_error_category(raw),
            AgyAcpErrorCategory::AuthExpired,
            "expected AuthExpired for {raw}"
        );
    }

    for raw in [
        "unsupported model: gemini-restricted",
        "model not available for this account",
        "model_not_found: unknown model id",
        "Antigravity 세션이 플레이스홀더 모델(MODEL_PLACEHOLDER_1)에 연결되어 작업을 계속할 수 없습니다.",
    ] {
        assert_eq!(
            classify_acp_error_code(raw),
            "unsupported_model",
            "expected unsupported_model for {raw}"
        );
        assert_eq!(
            classify_acp_error_category(raw),
            AgyAcpErrorCategory::ModelRestricted,
            "expected ModelRestricted for {raw}"
        );
    }

    for raw in [
        "403 Forbidden: workspace write blocked",
        "PERMISSION_DENIED: tool execution denied by policy",
        "permission mode not supported",
        "Antigravity 읽기 전용 격리를 위한 plan 모드를 에이전트가 지원하지 않습니다",
        "Antigravity 권한 모드를 더 강한 모드로 대체할 수 없습니다 (현재 모드: auto)",
    ] {
        assert_eq!(
            classify_acp_error_code(raw),
            "cli_failed",
            "expected registered cli_failed (never auth_required) for {raw}"
        );
        assert_eq!(
            classify_acp_error_category(raw),
            AgyAcpErrorCategory::PermissionDenied,
            "expected PermissionDenied for {raw}"
        );
    }

    assert_eq!(
        classify_acp_error_code("author metadata missing in response"),
        "cli_failed"
    );
    assert_eq!(
        classify_acp_error_category("author metadata missing in response"),
        AgyAcpErrorCategory::GeneralFailure
    );

    for raw in [
        "RESOURCE_EXHAUSTED quota exceeded until 2099-01-01T00:00:00Z",
        "429 RESOURCE_EXHAUSTED: model not available until 2099-01-01T00:00:00Z",
    ] {
        assert_eq!(classify_acp_error_code(raw), "usage_limit_reached");
        assert_eq!(
            classify_acp_error_category(raw),
            AgyAcpErrorCategory::QuotaExceeded
        );
    }
}

#[tokio::test]
async fn acp_never_upgrades_unsupported_permission_mode_to_stronger_mode() {
    let root = unique_temp_dir("perm-mode");
    let data_dir = root.0.join("data");
    let bin_dir = root.0.join("bin");
    let ws_dir = root.0.join("ws");
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&bin_dir).unwrap();
    fs::create_dir_all(&ws_dir).unwrap();

    let prompt_log = root.0.join("prompts.log");
    let fake_no_default = bin_dir.join("agy-no-default");
    write_executable(
        &fake_no_default,
        &format!(
            r#"#!/usr/bin/env python3
import json, sys
for line in sys.stdin:
    msg = json.loads(line)
    mid = msg.get("id")
    method = msg.get("method")
    if method == "initialize":
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{"protocolVersion":1,"agentCapabilities":{{"loadSession":True}}}}}}
    elif method == "session/new":
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{"sessionId":"s-1","modes":{{"currentModeId":"yolo-unrestricted","availableModes":[{{"id":"yolo-unrestricted","name":"Unrestricted"}},{{"id":"accept-edits","name":"Accept edits"}}]}}}}}}
    elif method == "session/prompt":
        with open("{}", "a") as f:
            f.write("PROMPT_SENT\n")
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{"stopReason":"end_turn"}}}}
    else:
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{}}}}
    sys.stdout.write(json.dumps(resp) + "\n")
    sys.stdout.flush()
"#,
            prompt_log.display()
        ),
    );

    let host_ctx = AgyPmSandboxHostContext {
        data_dir: Some(data_dir.clone()),
        ..Default::default()
    };
    let mut cmd = TokioCommand::new(&fake_no_default);
    cmd.args(AGY_ACP_ARGS);
    let plan = minimal_acp_plan(
        "do not run in auto",
        TurnPermissionPolicy::Supervised,
        ToolProfile::WriteWorker,
    );
    let err = run_agy_pm_turn_with_default_sandbox_and_host(
        cmd,
        &plan,
        &ws_dir,
        Some(&host_ctx),
        false,
        AgyPmSandboxSupport::Supported,
    )
    .await
    .expect_err("must reject unknown escalated mode outside allowlist when default unsupported");
    assert_eq!(err.code, "cli_failed");
    assert_eq!(
        classify_acp_error_category(&err.message),
        AgyAcpErrorCategory::PermissionDenied
    );
    assert!(!prompt_log.exists());

    let mode_log = root.0.join("modes.log");
    let fake_with_default = bin_dir.join("agy-with-default");
    write_executable(
        &fake_with_default,
        &format!(
            r#"#!/usr/bin/env python3
import json, sys
for line in sys.stdin:
    msg = json.loads(line)
    mid = msg.get("id")
    method = msg.get("method")
    if method == "initialize":
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{"protocolVersion":1,"agentCapabilities":{{"loadSession":True}}}}}}
    elif method == "session/new":
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{"sessionId":"s-2","modes":{{"currentModeId":"auto","availableModes":[{{"id":"default","name":"Default"}},{{"id":"auto","name":"Auto"}}]}}}}}}
    elif method == "session/set_mode":
        mode_id = msg.get("params", {{}}).get("modeId")
        with open("{}", "a") as f:
            f.write(str(mode_id) + "\n")
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{"currentModeId":mode_id}}}}
    elif method == "session/prompt":
        notif = {{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"s-2","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"safe-default-ok"}}}}}}}}
        sys.stdout.write(json.dumps(notif) + "\n")
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{"stopReason":"end_turn"}}}}
    else:
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{}}}}
    sys.stdout.write(json.dumps(resp) + "\n")
    sys.stdout.flush()
"#,
            mode_log.display()
        ),
    );

    let mut cmd_ok = TokioCommand::new(&fake_with_default);
    cmd_ok.args(AGY_ACP_ARGS);
    let out = run_agy_pm_turn_with_default_sandbox_and_host(
        cmd_ok,
        &plan,
        &ws_dir,
        Some(&host_ctx),
        false,
        AgyPmSandboxSupport::Supported,
    )
    .await
    .expect("must downgrade escalated mode to default");
    assert_eq!(out.text, "safe-default-ok");
    assert_eq!(fs::read_to_string(&mode_log).unwrap().trim(), "default");
}

#[tokio::test]
async fn acp_prevents_reusing_old_connection_after_switch_and_verifies_identity_on_reconnect() {
    let id_a = AgyAccountIdentity {
        subject: "acct-alpha".to_string(),
        organization: Some("org-one".to_string()),
        source: AgyIdentitySource::AcpSession,
    };
    let id_b = AgyAccountIdentity {
        subject: "acct-beta".to_string(),
        organization: Some("org-two".to_string()),
        source: AgyIdentitySource::AcpSession,
    };
    let fp_a = compute_agy_profile_fingerprint(AgyProfileKind::HostSingleLogin, "/tmp/a", false);
    let fp_b = compute_agy_profile_fingerprint(AgyProfileKind::HostSingleLogin, "/tmp/b", false);

    let bind_a_g1 = AgyAcpConnectionBinding {
        account_id: "acc-a".to_string(),
        auth_generation: 1,
        profile_fingerprint: fp_a.clone(),
        identity: Some(id_a.clone()),
    };
    let bind_a_g2 = AgyAcpConnectionBinding {
        account_id: "acc-a".to_string(),
        auth_generation: 2,
        profile_fingerprint: fp_a.clone(),
        identity: Some(id_a.clone()),
    };
    let bind_b_g1 = AgyAcpConnectionBinding {
        account_id: "acc-b".to_string(),
        auth_generation: 1,
        profile_fingerprint: fp_b.clone(),
        identity: Some(id_b.clone()),
    };
    let bind_b_shared_identity = AgyAcpConnectionBinding {
        account_id: "acc-b".to_string(),
        auth_generation: 1,
        profile_fingerprint: fp_b,
        identity: Some(id_a.clone()),
    };

    assert_eq!(
        evaluate_acp_reconnect(Some(&bind_a_g1), &bind_b_g1, false),
        AgyAcpReconnectDecision::ReconnectFresh {
            reason: AgyReconnectReason::AccountSwitched,
        }
    );
    assert_eq!(
        evaluate_acp_reconnect(Some(&bind_a_g1), &bind_a_g2, false),
        AgyAcpReconnectDecision::ReconnectFresh {
            reason: AgyReconnectReason::AuthGenerationChanged,
        }
    );
    assert_eq!(
        evaluate_acp_reconnect(Some(&bind_a_g1), &bind_b_shared_identity, false),
        AgyAcpReconnectDecision::BlockUnverifiedIdentity {
            reason: AgyIdentityBlockReason::SharedUnderlyingIdentityAcrossAccounts,
        }
    );
    assert_eq!(
        evaluate_acp_reconnect(Some(&bind_a_g2), &bind_a_g1, false),
        AgyAcpReconnectDecision::BlockUnverifiedIdentity {
            reason: AgyIdentityBlockReason::StaleAuthGeneration,
        }
    );

    let tracker = AgyAcpSessionTracker::default();
    assert!(tracker.record_connected("desk-s1", bind_a_g1.clone(), Some("acp-old-1".to_string())));
    assert_eq!(
        tracker.resolve_turn_resume("desk-s1", &bind_a_g1, false),
        Ok(Some("acp-old-1".to_string()))
    );
    assert_eq!(
        tracker.resolve_turn_resume("desk-s1", &bind_a_g2, false),
        Ok(None)
    );
    assert_eq!(
        tracker.resolve_turn_resume("desk-s1", &bind_a_g1, false),
        Err(AgyIdentityBlockReason::StaleAuthGeneration)
    );
    assert!(!tracker.record_connected("desk-s1", bind_a_g1.clone(), Some("stale-1".to_string())));
    assert_eq!(
        tracker.tracked_binding("desk-s1").unwrap().auth_generation,
        2
    );

    tracker.invalidate_account("acc-a");
    assert!(tracker.is_session_invalidated("desk-s1", "acc-a"));
    let bind_a_g3 = AgyAcpConnectionBinding {
        auth_generation: 3,
        ..bind_a_g2.clone()
    };
    assert_eq!(
        tracker.resolve_turn_resume("desk-s1", &bind_a_g3, false),
        Ok(None)
    );

    let unverified_after_dc = AgyAcpConnectionBinding {
        identity: None,
        ..bind_a_g3.clone()
    };
    assert_eq!(
        tracker.resolve_turn_resume("desk-s1", &unverified_after_dc, true),
        Err(AgyIdentityBlockReason::IdentityUnverifiedAfterDisconnect)
    );

    assert_eq!(
        extract_acp_non_secret_identity(&json!({
            "_meta": { "antigravity": { "tier": { "id": "free" } } }
        })),
        None
    );
    assert_eq!(
        extract_acp_non_secret_identity(&json!({
            "_meta": {
                "antigravity": {
                    "account": {
                        "subject": "acct-alpha",
                        "organization": "org-one"
                    }
                }
            }
        })),
        Some(id_a.clone())
    );

    let root = unique_temp_dir("reconnect-id");
    let bin_dir = root.0.join("bin");
    let ws_dir = root.0.join("ws");
    fs::create_dir_all(&bin_dir).unwrap();
    fs::create_dir_all(&ws_dir).unwrap();

    let resume_log = root.0.join("resume-methods.log");
    let fake_acp = bin_dir.join("agy-switch-guard");
    write_executable(
        &fake_acp,
        &format!(
            r#"#!/usr/bin/env python3
import json, sys
for line in sys.stdin:
    msg = json.loads(line)
    mid = msg.get("id")
    method = msg.get("method")
    if method == "initialize":
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{"protocolVersion":1,"agentCapabilities":{{"loadSession":True,"sessionCapabilities":{{"resume":{{}}}}}}}}}}
    elif method == "session/resume":
        with open("{}", "a") as f:
            f.write("RESUME\n")
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{"sessionId":msg.get("params",{{}}).get("sessionId","s-1")}}}}
    elif method == "session/new":
        with open("{}", "a") as f:
            f.write("NEW\n")
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{"sessionId":"s-switch-1"}}}}
    elif method == "session/prompt":
        notif = {{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"s-switch-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"turn-ok"}}}}}}}}
        sys.stdout.write(json.dumps(notif) + "\n")
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{"stopReason":"end_turn"}}}}
    else:
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{}}}}
    sys.stdout.write(json.dumps(resp) + "\n")
    sys.stdout.flush()
"#,
            resume_log.display(),
            resume_log.display()
        ),
    );

    let records = AgyProvenanceUsageCache::default();
    let first_plan = minimal_acp_plan(
        "first account turn",
        TurnPermissionPolicy::WorkspaceAutoEdit,
        ToolProfile::WriteWorker,
    );
    let mut cmd_first = TokioCommand::new(&fake_acp);
    cmd_first
        .args(AGY_ACP_ARGS)
        .env("AGY_HOME", root.0.join("home-a"));
    let first_out = run_agy_pm_turn_with_auth_records(
        cmd_first,
        &first_plan,
        &ws_dir,
        None,
        false,
        AgyPmSandboxSupport::Supported,
        &records,
    )
    .await
    .expect("first turn succeeds");
    assert_eq!(first_out.text, "turn-ok");

    let mut switched_plan = minimal_acp_plan(
        "switched profile turn",
        TurnPermissionPolicy::WorkspaceAutoEdit,
        ToolProfile::WriteWorker,
    );
    switched_plan.resume_session_id = Some("s-switch-1".to_string());
    let mut cmd_switched = TokioCommand::new(&fake_acp);
    cmd_switched
        .args(AGY_ACP_ARGS)
        .env("AGY_HOME", root.0.join("home-b"));
    let switched_out = run_agy_pm_turn_with_auth_records(
        cmd_switched,
        &switched_plan,
        &ws_dir,
        None,
        false,
        AgyPmSandboxSupport::Supported,
        &records,
    )
    .await
    .expect("switched profile turn opens fresh session");
    assert_eq!(switched_out.text, "turn-ok");
    let methods: Vec<String> = fs::read_to_string(&resume_log)
        .unwrap()
        .lines()
        .map(ToString::to_string)
        .collect();
    assert_eq!(methods, vec!["NEW".to_string(), "NEW".to_string()]);

    records
        .acp_sessions()
        .invalidate_account(AGY_HOST_SHARED_CACHE_KEY);
    let mut post_logout_plan = minimal_acp_plan(
        "post disconnect unverified turn",
        TurnPermissionPolicy::WorkspaceAutoEdit,
        ToolProfile::WriteWorker,
    );
    post_logout_plan.resume_session_id = Some("s-switch-1".to_string());
    let mut cmd_post_logout = TokioCommand::new(&fake_acp);
    cmd_post_logout
        .args(AGY_ACP_ARGS)
        .env("AGY_HOME", root.0.join("home-b"));
    let post_logout_err = run_agy_pm_turn_with_auth_records(
        cmd_post_logout,
        &post_logout_plan,
        &ws_dir,
        None,
        false,
        AgyPmSandboxSupport::Supported,
        &records,
    )
    .await
    .expect_err("unverified reconnect after disconnect must fail closed before spawning CLI");
    assert_eq!(post_logout_err.code, "account_identity_unverified");
    let methods_after_logout: Vec<String> = fs::read_to_string(&resume_log)
        .unwrap()
        .lines()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        methods_after_logout,
        vec!["NEW".to_string(), "NEW".to_string()]
    );
}

#[tokio::test]
async fn login_failure_of_one_acp_provider_leaves_the_other_providers_resumable() {
    let root = unique_temp_dir("provider-keys");
    let ws_dir = root.0.join("ws");
    fs::create_dir_all(&ws_dir).unwrap();
    let signed_out = root.0.join("signed-out");
    let opened = root.0.join("opened");
    let fake_acp = root.0.join("bin/acp-cli");
    write_executable(
        &fake_acp,
        &format!(
            r#"#!/usr/bin/env python3
import json, os, sys
for line in sys.stdin:
    msg = json.loads(line)
    mid = msg.get("id")
    method = msg.get("method")
    if method == "initialize":
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{"protocolVersion":1,"agentCapabilities":{{"loadSession":True,"sessionCapabilities":{{"resume":{{}}}}}}}}}}
    elif method in ("session/new", "session/resume") and os.path.exists("{signed_out}"):
        resp = {{"jsonrpc":"2.0","id":mid,"error":{{"code":-32000,"message":"Authentication required"}}}}
    elif method in ("session/new", "session/resume"):
        sid = (msg.get("params") or {{}}).get("sessionId", "fresh-1")
        with open("{opened}", "w") as f:
            f.write(method)
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{"sessionId":sid}}}}
    elif method == "session/prompt":
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{"stopReason":"end_turn"}}}}
        notif = {{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":sid,"update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"turn-ok"}}}}}}}}
        sys.stdout.write(json.dumps(notif) + "\n")
    else:
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{}}}}
    sys.stdout.write(json.dumps(resp) + "\n")
    sys.stdout.flush()
"#,
            signed_out = signed_out.display(),
            opened = opened.display(),
        ),
    );
    let records = AgyProvenanceUsageCache::default();
    let turn = async |provider: SupportedProvider, resume: Option<&str>| {
        let mut plan = minimal_acp_plan(
            "hello",
            TurnPermissionPolicy::WorkspaceAutoEdit,
            ToolProfile::WriteWorker,
        );
        plan.provider = provider;
        plan.resume_session_id = resume.map(ToString::to_string);
        let mut command = TokioCommand::new(&fake_acp);
        command
            .args(AGY_ACP_ARGS)
            .env("AGY_HOME", root.0.join("home"));
        run_agy_pm_turn_with_auth_records(
            command,
            &plan,
            &ws_dir,
            None,
            false,
            AgyPmSandboxSupport::Supported,
            &records,
        )
        .await
        .map(|output| output.text)
        .map_err(|err| err.code)
    };
    let failing = SupportedProvider::Codex;
    let others: Vec<SupportedProvider> = SupportedProvider::ALL
        .into_iter()
        .filter(|provider| ![failing, SupportedProvider::Agy].contains(provider))
        .collect();
    assert!(!others.is_empty());

    fs::write(&signed_out, "").unwrap();
    assert_eq!(turn(failing, None).await, Err("auth_required".to_string()));
    fs::remove_file(&signed_out).unwrap();

    for provider in others {
        let resume = format!("old-{}", provider.id());
        assert_eq!(
            turn(provider, Some(&resume)).await,
            Ok("turn-ok".to_string())
        );
        assert_eq!(
            fs::read_to_string(&opened).unwrap(),
            "session/resume",
            "{}",
            provider.id()
        );
    }
    assert_eq!(
        turn(failing, Some("old-failing")).await,
        Ok("turn-ok".to_string())
    );
    assert_eq!(fs::read_to_string(&opened).unwrap(), "session/new");
}

#[tokio::test]
async fn real_server_agy_accounts_preserve_isolation_across_restart_and_disconnect() {
    let root = unique_temp_dir("real-server");
    let data_dir = root.0.join("data");
    let bin_dir = root.0.join("bin");
    let fake_home = root.0.join("home");
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&bin_dir).unwrap();
    fs::create_dir_all(&fake_home).unwrap();

    let spawn_marker = root.0.join("agy-spawn.marker");
    write_executable(
        &bin_dir.join("agy"),
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexit 0\n",
            spawn_marker.display()
        ),
    );

    let (port, mut server) = spawn_isolated_server(&root.0, &data_dir, &bin_dir, &fake_home);

    for (id, label, dir) in [
        ("acc-agy-a", "계정 1", "profiles/acc-agy-a"),
        ("acc-agy-b", "계정 2", "profiles/acc-agy-b"),
    ] {
        let (st, _) = http_req(
            port,
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": id,
                "providerKind": "agy",
                "label": label,
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir",
                "profileDir": dir,
                "enabled": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
    }

    let (st_cmd_a, cmd_a) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/acc-agy-a/login-command",
        None,
    )
    .await;
    assert_eq!(st_cmd_a, StatusCode::OK);
    let (st_cmd_b, cmd_b) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/acc-agy-b/login-command",
        None,
    )
    .await;
    assert_eq!(st_cmd_b, StatusCode::OK);
    assert_ne!(cmd_a["profileDir"], cmd_b["profileDir"]);
    assert_ne!(cmd_a["command"], cmd_b["command"]);
    assert!(
        cmd_a["command"]
            .as_str()
            .unwrap()
            .contains("agy acp --login")
    );
    assert_eq!(
        cmd_a["envKeys"],
        json!(["AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "AGY_HOME", "HOME"])
    );
    assert!(!cmd_a["command"].as_str().unwrap().contains("acc-agy-b"));
    assert!(!cmd_b["command"].as_str().unwrap().contains("acc-agy-a"));

    let state_a = isolated_acp_home(&data_dir.join("profiles/acc-agy-a"))
        .unwrap()
        .join("review");
    fs::create_dir_all(&state_a).unwrap();
    fs::write(state_a.join("installation_id"), "inst-a").unwrap();

    let (st_pa, probe_a) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/acc-agy-a/probe?refresh=manual",
        Some(json!({ "refresh": "manual" })),
    )
    .await;
    assert_eq!(st_pa, StatusCode::OK);
    assert_eq!(probe_a["status"]["authState"], "unknown");
    assert_eq!(probe_a["status"]["isolationStatus"], "unsupported");
    assert_eq!(probe_a["status"]["verificationState"], "unsupported");
    assert_eq!(probe_a["status"]["identitySource"], "none");
    assert_eq!(probe_a["status"]["quotaSnapshot"]["status"], "manual_only");

    let (st_pb, probe_b) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/acc-agy-b/probe?refresh=manual",
        Some(json!({ "refresh": "manual" })),
    )
    .await;
    assert_eq!(st_pb, StatusCode::OK);
    assert_eq!(probe_b["status"]["authState"], "needs_login");
    assert_eq!(probe_b["status"]["isolationStatus"], "unsupported");
    assert_eq!(probe_b["status"]["verificationState"], "unsupported");
    assert_eq!(probe_b["status"]["identitySource"], "none");
    assert_eq!(probe_b["status"]["quotaSnapshot"]["status"], "manual_only");
    assert!(!spawn_marker.exists());

    server.shutdown();
    let (port2, mut server2) = spawn_isolated_server(&root.0, &data_dir, &bin_dir, &fake_home);

    let (st_list, list) = http_req(port2, Method::GET, "/api/provider-accounts", None).await;
    assert_eq!(st_list, StatusCode::OK);
    let accts = list["accounts"].as_array().expect("accounts");
    assert_eq!(
        accts.iter().find(|a| a["id"] == "acc-agy-a").unwrap()["status"]["authState"],
        "unknown"
    );
    assert_eq!(
        accts.iter().find(|a| a["id"] == "acc-agy-b").unwrap()["status"]["authState"],
        "needs_login"
    );

    let (st_del_b, _) = http_req(
        port2,
        Method::DELETE,
        "/api/provider-accounts/acc-agy-b",
        None,
    )
    .await;
    assert_eq!(st_del_b, StatusCode::OK);

    let (st_list_after, list_after) =
        http_req(port2, Method::GET, "/api/provider-accounts", None).await;
    assert_eq!(st_list_after, StatusCode::OK);
    let remaining = list_after["accounts"].as_array().expect("remaining");
    assert!(remaining.iter().any(|a| a["id"] == "acc-agy-a"));
    assert!(!remaining.iter().any(|a| a["id"] == "acc-agy-b"));
    assert!(state_a.join("installation_id").is_file());

    server2.shutdown();
}

struct LoginFixture {
    root: TempDirGuard,
    data_dir: PathBuf,
    bin_dir: PathBuf,
    fake_home: PathBuf,
    project_dir: PathBuf,
}

impl LoginFixture {
    fn new(label: &str) -> Self {
        let root = unique_temp_dir(label);
        let fixture = Self {
            data_dir: root.0.join("data"),
            bin_dir: root.0.join("bin"),
            fake_home: root.0.join("home"),
            project_dir: root.0.join("project"),
            root,
        };
        for dir in [
            &fixture.data_dir,
            &fixture.bin_dir,
            &fixture.fake_home,
            &fixture.project_dir,
        ] {
            fs::create_dir_all(dir).unwrap();
        }
        fixture.set_logged_in(true);
        fixture.set_identity(None);
        write_executable(
            &fixture.bin_dir.join("agy"),
            &LOGIN_FAKE_AGY.replace("__DIR__", &fixture.root.0.display().to_string()),
        );
        fixture
    }

    fn set_logged_in(&self, logged_in: bool) {
        self.set_login_state(if logged_in { "in" } else { "out" });
    }

    fn set_login_state(&self, state: &str) {
        fs::write(self.root.0.join("login"), format!("{state}\n")).unwrap();
    }

    fn set_identity(&self, subject: Option<&str>) {
        let meta = subject.map_or_else(
            || json!({}),
            |subject| {
                json!({ "antigravity": { "account": {
                    "subject": subject,
                    "organization": "org-one"
                } } })
            },
        );
        fs::write(self.root.0.join("meta"), format!("{meta}\n")).unwrap();
    }

    fn start(&self) -> (u16, ChildGuard) {
        spawn_isolated_server(&self.root.0, &self.data_dir, &self.bin_dir, &self.fake_home)
    }

    fn take_session_calls(&self) -> Vec<String> {
        let log = self.root.0.join("calls");
        let calls = fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .map(ToString::to_string)
            .collect();
        fs::write(&log, "").unwrap();
        calls
    }

    async fn create_project(&self, port: u16) -> String {
        let (status, body) = http_req(
            port,
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "login", "path": self.project_dir.display().to_string() })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        body["project"]["id"].as_str().unwrap().to_string()
    }

    async fn open_chat(&self, port: u16, project_id: &str) -> String {
        let (status, body) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "provider": "agy",
                "role": "agent",
                "text": "first question",
                "cwd": self.project_dir.display().to_string()
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let id = body["sessionId"].as_str().unwrap().to_string();
        wait_for_last_turn(port, &id, 1).await;
        id
    }
}

const LOGIN_FAKE_AGY: &str = r#"#!/bin/sh
DIR='__DIR__'
[ "$1" = "acp" ] || exit 0
read -r login < "$DIR/login"
read -r meta < "$DIR/meta"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | /usr/bin/sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"_meta":%s,"agentCapabilities":{"loadSession":true,"sessionCapabilities":{"resume":{},"close":{}}}}}\n' "$id" "$meta" ;;
    *'"method":"session/new"'*|*'"method":"session/resume"'*|*'"method":"session/load"'*)
      if [ "$login" = "out" ]; then
        printf '%s\n' "auth-failed" >> "$DIR/calls"
        printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32000,"message":"Authentication required"}}\n' "$id"
        continue
      fi
      if [ "$login" = "broken" ]; then
        printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32000,"message":"internal failure"}}\n' "$id"
        continue
      fi
      case "$line" in
        *'"method":"session/new"'*)
          count=0
          [ -f "$DIR/count" ] && read -r count < "$DIR/count"
          count=$((count + 1))
          printf '%s\n' "$count" > "$DIR/count"
          sid="conv-$count"
          printf 'new %s\n' "$sid" >> "$DIR/calls" ;;
        *)
          sid=$(printf '%s' "$line" | /usr/bin/sed -n 's/.*"sessionId":"\([^"]*\)".*/\1/p')
          printf 'resume %s\n' "$sid" >> "$DIR/calls" ;;
      esac
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"%s"}}\n' "$id" "$sid" ;;
    *'"method":"session/prompt"'*)
      case "$line" in
        *'[Previous Conversation Handoff]'*) printf 'handoff\n' >> "$DIR/calls" ;;
      esac
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"answer"}}}}\n' "$sid"
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id" ;;
    *'"method":"session/close"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      exit 0 ;;
    *)
      [ -n "$id" ] && printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id" ;;
  esac
done
"#;

async fn wait_for_last_turn(port: u16, session_id: &str, turns: usize) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let (status, snapshot) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{session_id}/snapshot"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{snapshot}");
        let settled = snapshot["turns"].as_array().is_some_and(|all| {
            all.len() == turns
                && all.iter().all(|turn| {
                    !matches!(
                        turn["status"].as_str(),
                        Some("running" | "starting" | "queued")
                    )
                })
        });
        if settled && !matches!(snapshot["session"]["status"].as_str(), Some("running")) {
            return snapshot;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "turn {turns} did not settle: {snapshot}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

async fn send_chat(port: u16, session_id: &str, text: &str, turns: usize) -> Value {
    let (status, body) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{session_id}/messages"),
        Some(json!({ "text": text })),
    )
    .await;
    assert!(status.is_success(), "{status} {body}");
    wait_for_last_turn(port, session_id, turns).await
}

#[tokio::test]
async fn real_server_login_failure_never_resumes_a_chat_without_a_confirmed_identity() {
    for (before, after) in [(None, None), (Some("acct-alpha"), Some("acct-beta"))] {
        let fixture = LoginFixture::new("login");
        fixture.set_identity(before);
        let (port, mut server) = fixture.start();
        let project = fixture.create_project(port).await;
        let failing = fixture.open_chat(port, &project).await;
        let waiting = fixture.open_chat(port, &project).await;
        let control = fixture.open_chat(port, &project).await;
        server.shutdown();

        let (port, mut server) = fixture.start();
        fixture.take_session_calls();
        send_chat(port, &control, "before login failure", 2).await;
        assert_eq!(fixture.take_session_calls(), ["resume conv-3"]);

        fixture.set_logged_in(false);
        let snapshot = send_chat(port, &failing, "logged out", 2).await;
        assert_eq!(snapshot["turns"][1]["status"], "failed");
        assert_eq!(snapshot["turns"][1]["error"]["code"], "auth_required");
        fixture.set_logged_in(true);
        fixture.set_identity(after);
        fixture.take_session_calls();

        for (chat, turns, fresh) in [(&failing, 3, "conv-4"), (&waiting, 2, "conv-5")] {
            send_chat(port, chat, "after login", turns).await;
            let expected_calls = if before.is_some() {
                vec![format!("new {fresh}")]
            } else {
                vec![format!("new {fresh}"), "handoff".to_string()]
            };
            assert_eq!(fixture.take_session_calls(), expected_calls);
            send_chat(port, chat, "next question", turns + 1).await;
            assert_eq!(fixture.take_session_calls(), [format!("resume {fresh}")]);
        }

        let tracked = send_chat(port, &control, "after login", 3).await;
        if before.is_some() {
            assert_eq!(tracked["turns"][2]["status"], "failed");
            assert_eq!(
                tracked["turns"][2]["error"]["code"],
                "account_identity_unverified"
            );
            assert_eq!(fixture.take_session_calls(), ["new conv-6"]);
            let retried = send_chat(port, &control, "same chat again", 4).await;
            assert_ne!(retried["turns"][3]["status"], "failed", "{retried}");
            assert_eq!(fixture.take_session_calls(), ["new conv-7"]);
            send_chat(port, &control, "next question", 5).await;
            assert_eq!(fixture.take_session_calls(), ["resume conv-7"]);
            fixture.set_logged_in(false);
            send_chat(port, &control, "logged out again", 6).await;
            fixture.set_logged_in(true);
            fixture.take_session_calls();
            let renewed = send_chat(port, &control, "after second login", 7).await;
            assert_ne!(renewed["turns"][6]["status"], "failed", "{renewed}");
            assert_eq!(fixture.take_session_calls(), ["new conv-8"]);
        } else {
            assert_eq!(fixture.take_session_calls(), ["new conv-6", "handoff"]);
        }
        server.shutdown();
    }
}

#[tokio::test]
async fn real_server_keeps_a_blocked_chat_blocked_after_a_quoted_message() {
    let fixture = LoginFixture::new("quote");
    fixture.set_identity(Some("acct-alpha"));
    let (port, mut server) = fixture.start();
    let (status, body) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "sessions": { "conversationQuote": true } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let project = fixture.create_project(port).await;
    let source = fixture.open_chat(port, &project).await;
    let chat = fixture.open_chat(port, &project).await;
    fixture.set_logged_in(false);
    send_chat(port, &chat, "logged out", 2).await;
    fixture.set_logged_in(true);
    fixture.set_identity(Some("acct-beta"));
    let blocked = send_chat(port, &chat, "after login", 3).await;
    assert_eq!(
        blocked["turns"][2]["error"]["code"],
        "account_identity_unverified"
    );

    let (_, snapshot) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{source}/snapshot"),
        None,
    )
    .await;
    let item = snapshot["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|row| &row["item"])
        .find(|item| item["kind"] == "user_message")
        .and_then(|item| item["id"].as_str())
        .expect("quoted item");
    let (status, quoted) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{source}/items/{item}/source"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{quoted}");
    let (status, body) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{chat}/messages"),
        Some(json!({ "text": "with a quote", "quoteRefs": [{
            "sessionId": source,
            "itemId": item,
            "contentRevision": quoted["contentRevision"],
            "contentSha256": quoted["contentSha256"]
        }] })),
    )
    .await;
    assert!(status.is_success(), "{status} {body}");
    wait_for_last_turn(port, &chat, 4).await;
    let next = send_chat(port, &chat, "after the quote", 5).await;
    assert_eq!(next["turns"][4]["status"], "completed", "{next}");

    fixture.set_logged_in(false);
    send_chat(port, &chat, "logged out again", 6).await;
    fixture.set_logged_in(true);
    fixture.take_session_calls();
    let renewed = send_chat(port, &chat, "after second login", 7).await;
    assert_eq!(renewed["turns"][6]["status"], "completed", "{renewed}");
    let calls = fixture.take_session_calls();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(calls[0].starts_with("new conv-"), "{calls:?}");
    server.shutdown();
}

#[test]
fn blocked_conversations_outlive_the_tracking_limit() {
    let tracker = AgyAcpSessionTracker::default();
    let binding = AgyAcpConnectionBinding {
        account_id: "agy:host".to_string(),
        auth_generation: 1,
        profile_fingerprint: "host".to_string(),
        identity: None,
    };
    tracker.record_connected("blocked", binding.clone(), Some("conv-0".to_string()));
    tracker.block_history("blocked");
    for index in 0..1100 {
        tracker.record_connected(&format!("chat-{index}"), binding.clone(), None);
    }
    assert!(tracker.is_history_blocked("blocked"));
    assert!(tracker.tracked_binding("chat-0").is_none());
    assert!(tracker.tracked_binding("chat-1099").is_some());
}

async fn send_bot_message(port: u16, text: &str, answers: usize) -> Value {
    let (status, body) = http_req(
        port,
        Method::POST,
        "/api/bots/login-bot/messages",
        Some(json!({ "content": text, "clientMessageId": format!("login-bot-{answers}") })),
    )
    .await;
    assert!(status.is_success(), "{status} {body}");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let (status, thread) =
            http_req(port, Method::GET, "/api/bots/login-bot/messages", None).await;
        assert_eq!(status, StatusCode::OK, "{thread}");
        let settled: Vec<&Value> = thread["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|message| {
                message["role"] == "assistant"
                    && matches!(message["phase"].as_str(), Some("done" | "failed"))
            })
            .collect();
        if settled.len() == answers {
            return settled[answers - 1].clone();
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "bot answer {answers} did not settle: {thread}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

#[test]
fn chat_finished_under_an_older_login_still_awaits_an_identity_check() {
    let records = AgyProvenanceUsageCache::default();
    let tracker = records.acp_sessions();
    let binding = |auth_generation| AgyAcpConnectionBinding {
        account_id: AGY_HOST_SHARED_CACHE_KEY.to_string(),
        auth_generation,
        profile_fingerprint: "profile".to_string(),
        identity: Some(AgyAccountIdentity {
            subject: "acct-alpha".to_string(),
            organization: None,
            source: AgyIdentitySource::AcpSession,
        }),
    };
    let current = records.bump_generation(AGY_HOST_SHARED_CACHE_KEY);
    tracker.record_connected("chat", binding(current - 1), Some("conv".to_string()));
    assert!(tracker.awaits_identity_check("chat", &binding(current)));

    tracker.record_connected("chat", binding(current), Some("conv".to_string()));
    assert!(!tracker.awaits_identity_check("chat", &binding(current)));

    tracker.block_history("chat");
    tracker.record_connected("chat", binding(current), Some("conv".to_string()));
    assert!(tracker.is_history_blocked("chat"));
}

#[tokio::test]
async fn real_server_checks_identity_again_after_an_interrupted_attempt() {
    for (after, same_identity) in [("acct-beta", false), ("acct-alpha", true)] {
        let fixture = LoginFixture::new("login-interrupted");
        fixture.set_identity(Some("acct-alpha"));
        let (port, mut server) = fixture.start();
        let project = fixture.create_project(port).await;
        let chat = fixture.open_chat(port, &project).await;
        fixture.set_logged_in(false);
        let expired = send_chat(port, &chat, "logged out", 2).await;
        assert_eq!(expired["turns"][1]["error"]["code"], "auth_required");
        fixture.set_identity(Some(after));
        fixture.set_login_state("broken");
        let broken = send_chat(port, &chat, "interrupted", 3).await;
        assert_eq!(broken["turns"][2]["status"], "failed");
        fixture.set_logged_in(true);
        fixture.take_session_calls();

        let checked = send_chat(port, &chat, "after login", 4).await;
        if same_identity {
            assert_ne!(checked["turns"][3]["status"], "failed", "{checked}");
            assert_eq!(fixture.take_session_calls(), ["new conv-2", "handoff"]);
        } else {
            assert_eq!(
                checked["turns"][3]["error"]["code"],
                "account_identity_unverified"
            );
            assert_eq!(fixture.take_session_calls(), ["new conv-2"]);
            send_chat(port, &chat, "same chat again", 5).await;
            assert_eq!(fixture.take_session_calls(), ["new conv-3"]);
        }
        server.shutdown();
    }
}

#[tokio::test]
async fn real_server_login_failure_restarts_a_bot_chat_with_its_history() {
    for (before, after, continues) in [
        (None, None, true),
        (Some("acct-alpha"), Some("acct-alpha"), true),
        (Some("acct-alpha"), Some("acct-beta"), false),
    ] {
        let fixture = LoginFixture::new("login-bot");
        fixture.set_identity(before);
        let (port, mut server) = fixture.start();
        let (status, body) = http_req(
            port,
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "login-bot",
                "slug": "login-bot",
                "displayName": "Login Bot",
                "role": "assistant",
                "instructionsMd": "answer briefly",
                "executionMode": "single_pass",
                "writeMode": "workspace_write",
                "agentHarness": "agy"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let answer = send_bot_message(port, "first question", 1).await;
        assert_eq!(answer["phase"], "done", "{answer}");
        assert_eq!(fixture.take_session_calls(), ["new conv-1"]);

        let project = fixture.create_project(port).await;
        let failing = fixture.open_chat(port, &project).await;
        fixture.set_logged_in(false);
        send_chat(port, &failing, "logged out", 2).await;
        fixture.set_logged_in(true);
        fixture.set_identity(after);
        fixture.take_session_calls();

        let answer = send_bot_message(port, "after login", 2).await;
        let calls = fixture.take_session_calls();
        if continues {
            assert_eq!(answer["phase"], "done", "{answer}");
            assert_eq!(calls, ["new conv-3", "new conv-4", "handoff"]);
            send_bot_message(port, "next question", 3).await;
            assert_eq!(fixture.take_session_calls(), ["resume conv-4"]);
        } else {
            assert_eq!(answer["phase"], "failed", "{answer}");
            assert_eq!(calls, ["new conv-3"]);
        }
        server.shutdown();
    }
}

#[tokio::test]
async fn expired_login_seen_by_usage_probe_blocks_resume_in_the_same_auth_records() {
    let root = unique_temp_dir("usage-expired");
    let data_dir = root.0.join("data");
    let home_dir = root.0.join("home");
    let bin_dir = root.0.join("bin");
    for dir in [&data_dir, &home_dir, &bin_dir] {
        fs::create_dir_all(dir).unwrap();
    }
    write_executable(
        &bin_dir.join("agy"),
        "#!/bin/sh\n\
if [ \"$1\" = \"--version\" ]; then\n\
  echo 'agy 1.6.1'\n\
  exit 0\n\
fi\n\
echo 'Error: Not logged in. Run agy --login.' >&2\n\
exit 1\n",
    );
    let bin_path = bin_dir.display().to_string();
    let binding = AgyAcpConnectionBinding {
        account_id: AGY_HOST_SHARED_CACHE_KEY.to_string(),
        auth_generation: 0,
        profile_fingerprint: "fp-host".to_string(),
        identity: None,
    };
    let expired = AgyProvenanceUsageCache::default();
    let other = AgyProvenanceUsageCache::default();
    for records in [&expired, &other] {
        assert!(records.acp_sessions().record_connected(
            "chat-1",
            binding.clone(),
            Some("conv-1".to_string())
        ));
    }
    let report = probe_agy_usage_with_provenance(
        &expired,
        &AgyUsageProvenanceRequest {
            data_dir: &data_dir,
            home: &home_dir,
            env_path: Some(&bin_path),
            account: None,
            auth_generation: 0,
            options: AgyUsageProbeOptions::production(),
            cache_policy: AgyProvenanceCachePolicy::production(),
        },
    )
    .await;
    assert_eq!(report.failure_kind, Some(AgyUsageFailureKind::AuthExpired));
    assert_eq!(expired.current_generation(AGY_HOST_SHARED_CACHE_KEY), 1);
    for chat in ["chat-1", "chat-not-seen-yet"] {
        assert!(
            expired
                .acp_sessions()
                .is_session_invalidated(chat, AGY_HOST_SHARED_CACHE_KEY)
        );
        assert!(
            !other
                .acp_sessions()
                .is_session_invalidated(chat, AGY_HOST_SHARED_CACHE_KEY)
        );
    }
}

#[tokio::test]
async fn real_server_same_identity_relogin_resumes_unvisited_sessions() {
    let fixture = LoginFixture::new("relogin-same");
    fixture.set_identity(Some("acct-alpha"));
    let (port, mut server) = fixture.start();
    let project = fixture.create_project(port).await;
    let unvisited_a = fixture.open_chat(port, &project).await;
    let unvisited_b = fixture.open_chat(port, &project).await;
    let failing = fixture.open_chat(port, &project).await;
    let control = fixture.open_chat(port, &project).await;
    server.shutdown();

    let (port, mut server) = fixture.start();
    fixture.take_session_calls();
    send_chat(port, &control, "warm alpha identity", 2).await;
    assert_eq!(fixture.take_session_calls(), ["resume conv-4"]);

    fixture.set_logged_in(false);
    let failed = send_chat(port, &failing, "logged out", 2).await;
    assert_eq!(failed["turns"][1]["error"]["code"], "auth_required");

    fixture.set_login_state("broken");
    fixture.take_session_calls();
    let broken = send_chat(port, &unvisited_a, "still broken", 2).await;
    assert_eq!(broken["turns"][1]["status"], "failed");

    fixture.set_logged_in(true);
    fixture.set_identity(Some("acct-beta"));
    fixture.take_session_calls();
    let wrong_failing = send_chat(port, &failing, "wrong account retry", 3).await;
    assert_eq!(wrong_failing["turns"][2]["status"], "completed");
    assert_eq!(fixture.take_session_calls(), ["new conv-5"]);
    let wrong_unvisited = send_chat(port, &unvisited_a, "wrong account unvisited", 3).await;
    assert_eq!(wrong_unvisited["turns"][2]["status"], "completed");
    assert_eq!(fixture.take_session_calls(), ["new conv-6"]);

    fixture.set_identity(Some("acct-alpha"));
    fixture.take_session_calls();
    let same_unvisited = send_chat(port, &unvisited_b, "same account unvisited", 2).await;
    assert_eq!(same_unvisited["turns"][1]["status"], "completed");
    assert_eq!(fixture.take_session_calls(), ["resume conv-2"]);
    server.shutdown();

    let fixture_retry = LoginFixture::new("relogin-after-retry");
    fixture_retry.set_identity(Some("acct-alpha"));
    let (port, mut server) = fixture_retry.start();
    let project = fixture_retry.create_project(port).await;
    let unvisited = fixture_retry.open_chat(port, &project).await;
    let failing = fixture_retry.open_chat(port, &project).await;
    let control = fixture_retry.open_chat(port, &project).await;
    server.shutdown();

    let (port, mut server) = fixture_retry.start();
    fixture_retry.take_session_calls();
    send_chat(port, &control, "warm alpha identity", 2).await;
    assert_eq!(fixture_retry.take_session_calls(), ["resume conv-3"]);

    fixture_retry.set_logged_in(false);
    let failed = send_chat(port, &failing, "logged out", 2).await;
    assert_eq!(failed["turns"][1]["error"]["code"], "auth_required");

    fixture_retry.set_logged_in(true);
    fixture_retry.set_identity(Some("acct-alpha"));
    fixture_retry.take_session_calls();
    let retried = send_chat(port, &failing, "same account retry", 3).await;
    assert_eq!(retried["turns"][2]["status"], "completed");
    assert_eq!(fixture_retry.take_session_calls(), ["resume conv-2"]);

    let resumed = send_chat(port, &unvisited, "same account unvisited", 2).await;
    assert_eq!(resumed["turns"][1]["status"], "completed");
    assert_eq!(fixture_retry.take_session_calls(), ["resume conv-1"]);
    server.shutdown();
}

#[tokio::test]
async fn real_server_restart_auth_failure_before_any_visit_resumes_on_same_identity_relogin() {
    let fixture = LoginFixture::new("restart-case-a");
    fixture.set_identity(Some("acct-alpha"));
    let (port, mut server) = fixture.start();
    let project = fixture.create_project(port).await;
    let session = fixture.open_chat(port, &project).await;
    server.shutdown();

    let (port, mut server) = fixture.start();
    fixture.set_logged_in(false);
    fixture.take_session_calls();
    let failed = send_chat(port, &session, "logged out right after restart", 2).await;
    assert_eq!(failed["turns"][1]["error"]["code"], "auth_required");

    fixture.set_logged_in(true);
    fixture.set_identity(Some("acct-alpha"));
    fixture.take_session_calls();
    let resumed = send_chat(port, &session, "same account after relogin", 3).await;
    assert_eq!(resumed["turns"][2]["status"], "completed", "{resumed}");
    assert_eq!(fixture.take_session_calls(), ["resume conv-1"]);
    server.shutdown();
}

#[tokio::test]
async fn real_server_restart_logged_out_init_without_identity_resumes_on_same_identity_relogin() {
    let fixture = LoginFixture::new("restart-missing-id");
    fixture.set_identity(Some("acct-alpha"));
    let (port, mut server) = fixture.start();
    let project = fixture.create_project(port).await;
    let session = fixture.open_chat(port, &project).await;
    server.shutdown();

    let (port, mut server) = fixture.start();
    fixture.set_logged_in(false);
    fixture.set_identity(None);
    fixture.take_session_calls();
    let failed = send_chat(port, &session, "logged out with no init identity", 2).await;
    assert_eq!(failed["turns"][1]["error"]["code"], "auth_required");

    fixture.set_logged_in(true);
    fixture.set_identity(Some("acct-alpha"));
    fixture.take_session_calls();
    let resumed = send_chat(port, &session, "same account after relogin", 3).await;
    assert_eq!(resumed["turns"][2]["status"], "completed", "{resumed}");
    assert_eq!(fixture.take_session_calls(), ["resume conv-1"]);
    server.shutdown();
}

#[tokio::test]
async fn real_server_cross_account_unvisited_session_never_resumes_under_other_identity() {
    let fixture = LoginFixture::new("cross-acct-unvisited");
    fixture.set_identity(Some("acct-alpha"));
    let (port, mut server) = fixture.start();
    let project = fixture.create_project(port).await;
    let chat_a = fixture.open_chat(port, &project).await;

    fixture.set_identity(Some("acct-beta"));
    let chat_b = fixture.open_chat(port, &project).await;
    server.shutdown();

    let (port, mut server) = fixture.start();
    fixture.set_identity(Some("acct-alpha"));
    fixture.take_session_calls();
    send_chat(port, &chat_a, "warm alpha only", 2).await;
    assert_eq!(fixture.take_session_calls(), ["resume conv-1"]);

    fixture.set_logged_in(false);
    let failed = send_chat(port, &chat_a, "alpha auth failed", 3).await;
    assert_eq!(failed["turns"][2]["error"]["code"], "auth_required");

    fixture.set_logged_in(true);
    fixture.set_identity(Some("acct-alpha"));
    fixture.take_session_calls();
    let retried_a = send_chat(port, &chat_a, "alpha relogin", 4).await;
    assert_eq!(retried_a["turns"][3]["status"], "completed", "{retried_a}");
    assert_eq!(fixture.take_session_calls(), ["new conv-3", "handoff"]);

    let visited_b = send_chat(port, &chat_b, "unvisited beta under alpha", 2).await;
    assert_eq!(visited_b["turns"][1]["status"], "completed", "{visited_b}");
    let calls_b = fixture.take_session_calls();
    assert_eq!(calls_b, ["new conv-4"]);
    server.shutdown();
}
