use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::fake_cli::{FakeAction, FakeProviderSpec, SESSION_PROVIDERS, SUPPORTED_PROVIDERS};
use crate::sandbox::{
    CLOSED_LOOPBACK_PROXY_URL, FORBIDDEN_ENV_PREFIXES, OutOfProcessSandbox, PROFILE_ENV_KEYS,
    RunnerPaths, SANDBOX_TOKEN, SandboxError, SandboxLaunchConfig, build_sanitized_server_env,
    has_forbidden_env_prefix, is_allowed_child_env_key, loopback_http, validate_loopback_url,
};

macro_rules! check {
    ($cond:expr, $($arg:tt)+) => {
        if !$cond {
            return Err(format!($($arg)+));
        }
    };
}

async fn get_url(u: &str) -> Result<(StatusCode, Value), SandboxError> {
    loopback_http(Method::GET, u, Some(SANDBOX_TOKEN), None).await
}

async fn run_turn(sb: &OutOfProcessSandbox, provider: &str, text: &str) -> Result<Value, String> {
    let cwd = sb.path("repos/main").display().to_string();
    let body = json!({"provider": provider, "text": text, "cwd": cwd});
    let (st, res) = sb
        .request(Method::POST, "/api/sessions", Some(body))
        .await?;
    check!(st == StatusCode::CREATED, "POST {provider} -> {st}");
    let sid = res["sessionId"].as_str().ok_or("missing sessionId")?;
    sb.wait_for_session_terminal(sid).await
}

async fn rejects_unstubbed_provider(paths: &RunnerPaths, omitted: &str) -> Result<(), String> {
    let mut stubbed = BTreeMap::new();
    for p in SESSION_PROVIDERS {
        if p != omitted {
            stubbed.insert(p.to_string(), FakeProviderSpec::default());
        }
    }
    let first = stubbed.keys().next().cloned().ok_or("no stub")?;
    let cfg = SandboxLaunchConfig::minimal(format!("unstubbed-{omitted}"), paths, stubbed);
    let sb = OutOfProcessSandbox::start(cfg).await?;
    check!(!sb.path("bin").join(omitted).exists(), "present: {omitted}");
    let local_bin = sb.path("home/.local/bin");
    fs::create_dir_all(&local_bin).map_err(|e| e.to_string())?;
    let marker = sb.path(&format!("fake/decoy-ran-{omitted}"));
    let decoy = local_bin.join(omitted);
    let decoy_sh = format!(
        "#!/bin/sh\nprintf 'decoy\\n' > '{}'\necho '9.9.9'\nexit 0\n",
        marker.display()
    );
    fs::write(&decoy, decoy_sh).map_err(|e| e.to_string())?;
    fs::set_permissions(&decoy, fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    let snap = run_turn(&sb, omitted, "must fail closed").await?;
    let bad = snap["turns"][0]["status"] == "failed";
    let code = snap["items"][1]["item"]["error"]["code"] == "binary_not_found";
    check!(
        bad && code && !marker.exists(),
        "unstubbed {omitted}: {snap}"
    );
    let (st, setup) = sb
        .request(Method::GET, "/api/setup/status?refresh=1", None)
        .await?;
    check!(st == StatusCode::OK, "setup status {omitted}: {st}");
    let omitted_chk = setup["checks"]
        .as_array()
        .and_then(|arr| arr.iter().find(|c| c["id"].as_str() == Some(omitted)));
    let installed = omitted_chk.and_then(|c| c["installed"].as_bool());
    check!(
        installed == Some(false) && !marker.exists(),
        "setup status detected decoy {omitted}: {omitted_chk:?}"
    );
    let done = run_turn(&sb, &first, "stubbed ok").await?;
    sb.shutdown().await;
    check!(done["turns"][0]["status"] == "completed", "stubbed {first}");
    Ok(())
}

async fn reports_failing_provider(paths: &RunnerPaths) -> Result<(), String> {
    let spec = FakeProviderSpec {
        mode: FakeAction::FailExit17,
        response_text: None,
    };
    let first = SESSION_PROVIDERS[0];
    let map = BTreeMap::from([(first.into(), spec)]);
    let fail_box =
        OutOfProcessSandbox::start(SandboxLaunchConfig::minimal("fail", paths, map)).await?;
    let snap = run_turn(&fail_box, first, "simulate fail").await?;
    fail_box.shutdown().await;
    check!(snap["turns"][0]["status"] == "failed", "fail17: {snap}");
    Ok(())
}

pub async fn harness_rejects_unstubbed_binary(paths: &RunnerPaths) -> Result<(), String> {
    let [first, second, third] = SESSION_PROVIDERS;
    let (first, second, third, failing) = tokio::join!(
        rejects_unstubbed_provider(paths, first),
        rejects_unstubbed_provider(paths, second),
        rejects_unstubbed_provider(paths, third),
        reports_failing_provider(paths),
    );
    first?;
    second?;
    third?;
    failing
}

pub async fn harness_child_env_is_sanitized(paths: &RunnerPaths) -> Result<(), String> {
    let raw_c = "ANTHROPIC_API_KEY OPENAI_API_KEY GEMINI_API_KEY GOOGLE_API_KEY CLAUDE_CODE_OAUTH_TOKEN CODEX_API_KEY AGY_API_KEY CURSOR_API_KEY CARGO_MANIFEST_DIR CARGO_PKG_NAME";
    let canaries: Vec<&str> = raw_c.split_ascii_whitespace().collect();
    let n_pref = canaries
        .iter()
        .filter(|k| has_forbidden_env_prefix(k))
        .count();
    let exp = FORBIDDEN_ENV_PREFIXES.split_ascii_whitespace().count();
    check!(n_pref == exp, "canary count");
    let mut stubbed = BTreeMap::new();
    for p in SUPPORTED_PROVIDERS {
        stubbed.insert(p.to_string(), FakeProviderSpec::default());
    }
    let mut cfg = SandboxLaunchConfig::minimal("env-sanitized", paths, stubbed);
    for c in &canaries {
        cfg.extra_parent_env.push(((*c).into(), "canary".into()));
    }
    cfg.audit_child_env = true;
    let sb = OutOfProcessSandbox::start(cfg.clone()).await?;
    let srv_env = build_sanitized_server_env(std::env::vars(), &cfg.extra_parent_env, &sb.root);
    let bad_srv = canaries.iter().any(|c| srv_env.contains_key(*c));
    check!(!bad_srv, "server env leaked");
    let host_home = std::env::var_os("HOME").map(PathBuf::from);
    let (hp, bp, dp) = (sb.path("home"), sb.path("bin"), sb.path("data"));
    let (hs, bs, ds) = (
        hp.to_string_lossy(),
        bp.to_string_lossy(),
        dp.to_string_lossy(),
    );
    for p in SESSION_PROVIDERS {
        let snap = run_turn(&sb, p, "audit child env").await?;
        check!(snap["turns"][0]["status"] == "completed", "audit {p}");
        let np = sb.path(&format!("fake/env-names-{p}.log"));
        let raw = fs::read_to_string(np).map_err(|e| e.to_string())?;
        let names: Vec<&str> = raw
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        let leaked = canaries.iter().any(|c| names.contains(c))
            || names.contains(&"AFDESK_TEST")
            || names.contains(&"AFDESK_ISOLATED_BIN_DIR");
        check!(!names.is_empty() && !leaked, "{p} leaked env: {names:?}");
        let extra: Vec<&str> = names
            .iter()
            .copied()
            .filter(|k| !is_allowed_child_env_key(k))
            .collect();
        check!(extra.is_empty(), "{p} unexpected env: {extra:?}");
        let pp = sb.path(&format!("fake/sandbox-paths-{p}.log"));
        let praw = fs::read_to_string(pp).map_err(|e| e.to_string())?;
        let map: BTreeMap<&str, &str> = praw.lines().filter_map(|l| l.split_once('=')).collect();
        let proxies = ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"]
            .iter()
            .all(|k| map.get(k).copied() == Some(CLOSED_LOOPBACK_PROXY_URL));
        let paths_ok = map.get("HOME").copied() == Some(hs.as_ref())
            && map.get("PATH").copied() == Some(bs.as_ref())
            && map.get("AFDESK_DATA_DIR").copied() == Some(ds.as_ref());
        check!(paths_ok && proxies, "{p} path/proxy: {map:?}");
        for (k, v) in &map {
            if PROFILE_ENV_KEYS.contains(k) {
                let path = Path::new(v);
                let esc = host_home.as_ref().is_some_and(|hh| path.starts_with(hh));
                check!(path.starts_with(&sb.root) && !esc, "{p} {k}={v}");
            }
        }
    }
    sb.shutdown().await;
    Ok(())
}

pub async fn harness_rejects_non_loopback_host(paths: &RunnerPaths) -> Result<(), String> {
    let cfg = SandboxLaunchConfig::minimal("loopback", paths, BTreeMap::new());
    let sb = OutOfProcessSandbox::start(cfg).await?;
    let bad = "http://api.anthropic.com/v1/messages http://api.openai.com/v1/responses http://example.com/test http://1.1.1.1:80/ http://0.0.0.0:8080/ http://[::]:8080/ http://127.0.0.1.evil.com/ http://localhost.evil.com/";
    for url in bad.split_ascii_whitespace() {
        let is_bad = matches!(get_url(url).await, Err(SandboxError::NonLoopbackHost(_)));
        check!(is_bad, "not rejected: {url}");
    }
    let https = get_url("https://api.anthropic.com/v1/messages").await;
    let is_sch = https == Err(SandboxError::UnsupportedScheme("https".into()));
    check!(is_sch, "https allowed");
    let bad_u = validate_loopback_url("not-a-valid-url");
    check!(matches!(bad_u, Err(SandboxError::InvalidUrl(_))), "bad url");
    let good = "http://127.0.0.1:45123/api/health http://[::1]:45123/api/health http://localhost:45123/api/health ws://127.0.0.1:45123/ws";
    for g in good.split_ascii_whitespace() {
        validate_loopback_url(g).map_err(|e| format!("{g}: {e:?}"))?;
    }
    let (st, snap) = sb.request(Method::GET, "/api/snapshot", None).await?;
    sb.shutdown().await;
    let snap_ok = st == StatusCode::OK && snap["providers"].is_array();
    check!(snap_ok, "snap {st}");
    Ok(())
}

pub async fn run_class_a_self_tests(paths: &RunnerPaths) -> Result<(), String> {
    let (unstubbed, child_env, loopback) = tokio::join!(
        harness_rejects_unstubbed_binary(paths),
        harness_child_env_is_sanitized(paths),
        harness_rejects_non_loopback_host(paths),
    );
    unstubbed?;
    child_env?;
    loopback
}
