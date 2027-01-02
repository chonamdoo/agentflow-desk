#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::KNOWN_PROVIDER_IDS;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::providers::{ModelRefreshPolicy, SupportedProvider};
use af_desk_server::server::spawn_server_isolated;
use af_desk_server::setup_status::SetupProbeEnv;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "setup-onboarding-test-token-0123456789abcdef0123456789";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-desk-setup-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn write_fake_bin(dir: &Path, name: &str, script: &str) {
    let path = dir.join(name);
    fs::write(&path, script).expect("write fake bin");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod fake bin");
}

fn disable_live_discovery_in_settings(data_dir: &Path) {
    let disabled: Vec<&str> = KNOWN_PROVIDER_IDS
        .iter()
        .copied()
        .filter(|id| {
            SupportedProvider::from_id(id).ok().is_none_or(|provider| {
                provider.descriptor().models.refresh == ModelRefreshPolicy::BackgroundStale
            })
        })
        .collect();
    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string(&json!({
            "providers": {
                "disabled": disabled
            }
        }))
        .expect("serialize settings"),
    )
    .expect("write settings");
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
        .map(|v| serde_json::to_vec(&v).expect("encode"))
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

fn test_config(data_dir: PathBuf, lock_dir: PathBuf) -> Config {
    Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        attach_port: None,
        token: TEST_TOKEN.to_string(),
        version: "0.0.0-test".to_string(),
        data_dir: Some(data_dir),
        migrations_dir: Some(migrations_dir()),
        web_dir: None,
        lock_home: lock_dir,
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        instance_id: "inst-setup-test".to_string(),
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    }
}

const NON_PROVIDER_SETUP_TOOLS: [&str; 3] = ["gh", "git", "node"];

fn assert_setup_check_id_sets(status: &Value) {
    let checks = status["checks"].as_array().expect("checks array");
    let active_providers: BTreeSet<&str> = SupportedProvider::ALL.iter().map(|p| p.id()).collect();
    assert_eq!(active_providers.len(), SupportedProvider::ALL.len());
    let non_provider_tools: BTreeSet<&str> = NON_PROVIDER_SETUP_TOOLS.iter().copied().collect();
    assert_eq!(non_provider_tools.len(), NON_PROVIDER_SETUP_TOOLS.len());
    assert!(active_providers.is_disjoint(&non_provider_tools));
    let retired_providers: BTreeSet<&str> = KNOWN_PROVIDER_IDS
        .iter()
        .copied()
        .filter(|id| !active_providers.contains(id))
        .collect();
    for retired in &retired_providers {
        assert!(
            SupportedProvider::from_id(retired).is_err(),
            "retired provider must not resolve as active: {retired}"
        );
    }

    let mut actual_ids = BTreeSet::new();
    let mut actual_providers = BTreeSet::new();
    let mut actual_tools = BTreeSet::new();
    let mut unexpected = BTreeSet::new();
    for check in checks {
        let id = check["id"].as_str().expect("check id");
        assert!(actual_ids.insert(id), "duplicate setup check id: {id}");
        assert!(
            !retired_providers.contains(id),
            "retired provider must not appear in setup checks: {id}"
        );
        if active_providers.contains(id) {
            actual_providers.insert(id);
        } else if non_provider_tools.contains(id) {
            actual_tools.insert(id);
        } else {
            unexpected.insert(id);
        }
    }
    assert!(
        unexpected.is_empty(),
        "unexpected setup check ids: {unexpected:?}"
    );
    assert_eq!(
        actual_providers, active_providers,
        "active provider setup checks mismatch"
    );
    assert_eq!(
        actual_tools, non_provider_tools,
        "non-provider setup tool checks mismatch"
    );
    assert_eq!(
        checks.len(),
        active_providers.len() + non_provider_tools.len()
    );
}

#[tokio::test]
async fn setup_status_login_complete_and_realtime_settings_updated_end_to_end() {
    let root = unique_temp_dir("e2e");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&lock_dir).expect("lock");
    fs::create_dir_all(&bin_dir).expect("bin");
    fs::create_dir_all(&home_dir).expect("home");
    disable_live_discovery_in_settings(&data_dir);

    let agy_spawned_marker = root.join("agy-spawned");
    let claude_counter = root.join("claude.count");
    let codex_state = root.join("codex.state");
    fs::write(&codex_state, "out").expect("codex out");

    write_fake_bin(
        &bin_dir,
        "claude",
        &format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo '2.1.300 (Claude Code)'\n  exit 0\nfi\necho 1 >> '{}'\necho '{{\"loggedIn\":true,\"authMethod\":\"oauth\",\"email\":\"owner@example.com\"}}'\n",
            claude_counter.display()
        ),
    );
    write_fake_bin(
        &bin_dir,
        "codex",
        &format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo 'codex-cli 0.160.0'\n  exit 0\nfi\nread -r st < '{}'\nif [ \"$st\" = \"in\" ]; then\n  echo 'Logged in using ChatGPT'\n  exit 0\nfi\necho 'Not logged in'\nexit 1\n",
            codex_state.display()
        ),
    );
    write_fake_bin(
        &bin_dir,
        "agy",
        &format!(
            "#!/bin/sh\necho spawned > '{}'\nexit 1\n",
            agy_spawned_marker.display()
        ),
    );
    write_fake_bin(
        &bin_dir,
        "gh",
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo 'gh version 2.60.0'\n  exit 0\nfi\necho '{\"hosts\":{\"github.com\":[{\"state\":\"success\",\"active\":true,\"login\":\"desk-dev\"}]}}'\n",
    );
    write_fake_bin(
        &bin_dir,
        "git",
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo 'git version 2.45.0'\n  exit 0\nfi\nif [ \"$3\" = \"user.name\" ]; then\n  echo 'Desk Dev'\n  exit 0\nfi\nif [ \"$3\" = \"user.email\" ]; then\n  echo 'desk@example.com'\n  exit 0\nfi\nexit 1\n",
    );
    write_fake_bin(&bin_dir, "node", "#!/bin/sh\necho 'v24.1.0'\n");

    let srv = spawn_server_isolated(
        test_config(data_dir.clone(), lock_dir),
        home_dir.clone(),
        bin_dir.clone(),
    )
    .await
    .expect("spawn server");
    srv.set_test_setup_probe_env(
        Some(
            SetupProbeEnv::for_isolated_path(bin_dir.clone(), home_dir, Duration::from_secs(2))
                .with_class_b_off(true),
        ),
        Some(Duration::from_secs(60)),
    );
    let port = srv.port();
    let mut events_rx = srv.subscribe_realtime_events();

    let (st, initial) = http_req(port, Method::GET, "/api/setup/status", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(initial["setupCompleted"], json!(false));
    assert_eq!(initial["ready"], json!(true));
    assert_eq!(initial["warnings"], json!([]));
    assert!(!agy_spawned_marker.exists());

    assert_setup_check_id_sets(&initial);
    let checks = initial["checks"].as_array().expect("checks array");

    let claude = checks.iter().find(|c| c["id"] == "claude").expect("claude");
    assert_eq!(claude["state"], "ok");
    assert_eq!(claude["installed"], json!(true));
    assert_eq!(claude["loggedIn"], json!(true));
    assert_eq!(claude["account"], "owner@example.com");

    let codex = checks.iter().find(|c| c["id"] == "codex").expect("codex");
    assert_eq!(codex["state"], "missing");
    assert_eq!(codex["installed"], json!(true));
    assert_eq!(codex["loggedIn"], json!(false));
    assert_eq!(codex["fix"]["command"], "codex login");

    let agy = checks.iter().find(|c| c["id"] == "agy").expect("agy");
    assert_eq!(agy["state"], "unknown");
    assert_eq!(agy["installed"], json!(true));
    assert_eq!(agy["loggedIn"], Value::Null);
    assert_eq!(agy["message"], "세션 시작 시 확인");
    assert_eq!(agy["fix"]["command"], "agy acp --login");

    let grok = checks
        .iter()
        .find(|c| c["id"] == SupportedProvider::Grok.id())
        .expect("grok");
    assert_eq!(grok["state"], "missing");
    assert_eq!(grok["installed"], json!(false));
    assert_eq!(grok["loggedIn"], Value::Null);
    assert_eq!(
        grok["fix"]["command"],
        SupportedProvider::Grok.descriptor().setup.install.command
    );

    fs::write(&codex_state, "in").expect("codex in");
    let (st, cached) = http_req(port, Method::GET, "/api/setup/status", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_setup_check_id_sets(&cached);
    let cached_codex = cached["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .find(|c| c["id"] == "codex")
        .expect("codex");
    assert_eq!(cached_codex["state"], "missing");
    assert_eq!(
        fs::read_to_string(&claude_counter)
            .expect("hits")
            .lines()
            .count(),
        1
    );

    let (st, refreshed) = http_req(port, Method::GET, "/api/setup/status?refresh=1", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_setup_check_id_sets(&refreshed);
    assert!(!agy_spawned_marker.exists());
    let refreshed_codex = refreshed["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .find(|c| c["id"] == "codex")
        .expect("codex");
    assert_eq!(refreshed_codex["state"], "ok");
    assert_eq!(refreshed_codex["loggedIn"], json!(true));
    assert_eq!(refreshed_codex["authMethod"], "ChatGPT");
    assert_eq!(
        fs::read_to_string(&claude_counter)
            .expect("hits")
            .lines()
            .count(),
        2
    );

    for (tool, expected_cmd, expected_args) in [
        ("claude", "claude auth login", json!(["auth", "login"])),
        ("codex", "codex login", json!(["login"])),
        ("agy", "agy acp --login", json!(["acp", "--login"])),
        ("grok", "grok login", json!(["login"])),
        ("gh", "gh auth login", json!(["auth", "login"])),
    ] {
        let (st, payload) = http_req(
            port,
            Method::POST,
            &format!("/api/setup/login/{tool}"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(payload["tool"], tool);
        assert_eq!(payload["command"], expected_cmd);
        assert_eq!(payload["args"], expected_args);
    }

    let (st, bad_tool) = http_req(
        port,
        Method::POST,
        "/api/setup/login/unknown",
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_tool["error"]["code"], "unknown_tool");

    let (st, completed) =
        http_req(port, Method::POST, "/api/setup/complete", Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(completed["setupCompleted"], json!(true));
    assert_eq!(completed["setup"]["completed"], json!(true));
    assert!(completed["setup"]["completedAt"].as_str().is_some());

    let realtime_event = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match events_rx.recv().await {
                Ok(ev) if ev.event_type == "settings.updated" => return ev,
                Ok(_) => continue,
                Err(err) => panic!("realtime stream closed before settings.updated: {err}"),
            }
        }
    })
    .await
    .expect("settings.updated broadcast within 2s");
    assert_eq!(
        realtime_event.payload["settings"]["setupCompleted"],
        json!(true)
    );
    assert_eq!(
        realtime_event.payload["settings"]["setup"]["completed"],
        json!(true)
    );

    let (st, after_complete) = http_req(port, Method::GET, "/api/setup/status", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_setup_check_id_sets(&after_complete);
    assert_eq!(after_complete["setupCompleted"], json!(true));

    let custom_completed_at = "2026-12-01T12:00:00.000Z";
    let (st, patched_at) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "setup": { "completed": true, "completedAt": custom_completed_at } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(patched_at["setup"]["completedAt"], custom_completed_at);

    let (st, settings_after_patch) = http_req(port, Method::GET, "/api/settings", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        settings_after_patch["setup"]["completedAt"],
        custom_completed_at
    );

    let grok_spawned_marker = root.join("grok-spawned");
    write_fake_bin(
        &bin_dir,
        "grok",
        &format!(
            "#!/bin/sh\necho \"$*\" >> '{}'\nexit 1\n",
            grok_spawned_marker.display()
        ),
    );
    let (st, snap) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(!grok_spawned_marker.exists());
    assert_eq!(snap["settings"]["setupCompleted"], json!(true));
    assert_eq!(snap["settings"]["setup"]["completed"], json!(true));
    assert_eq!(
        snap["settings"]["setup"]["completedAt"],
        custom_completed_at
    );
    if let Some(agy_snap) = snap["runner"]["providers"]
        .as_array()
        .and_then(|arr| arr.iter().find(|p| p["id"] == "agy"))
    {
        assert_eq!(agy_snap["capabilities"]["discoveryStatus"], "pending");
    }

    let (st, reset) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "setup": { "completed": false } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(reset["setupCompleted"], json!(false));
    assert_eq!(reset["setup"]["completed"], json!(false));
    assert_eq!(reset["setup"]["completedAt"], Value::Null);

    let (st, after_reset) = http_req(port, Method::GET, "/api/setup/status", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_setup_check_id_sets(&after_reset);
    assert_eq!(after_reset["setupCompleted"], json!(false));
    let (st, settings_after_reset) = http_req(port, Method::GET, "/api/settings", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(settings_after_reset["setup"]["completedAt"], Value::Null);

    srv.shutdown().await;
    assert!(!grok_spawned_marker.exists());
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn setup_status_reports_not_ready_when_no_provider_is_installed_and_ready_for_agy_only() {
    let root = unique_temp_dir("ready-modes");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&lock_dir).expect("lock");
    fs::create_dir_all(&bin_dir).expect("bin");
    fs::create_dir_all(&home_dir).expect("home");
    disable_live_discovery_in_settings(&data_dir);

    let srv = spawn_server_isolated(
        test_config(data_dir, lock_dir),
        home_dir.clone(),
        bin_dir.clone(),
    )
    .await
    .expect("spawn server");
    srv.set_test_setup_probe_env(
        Some(
            SetupProbeEnv::for_isolated_path(
                bin_dir.clone(),
                home_dir.clone(),
                Duration::from_secs(2),
            )
            .with_class_b_off(true),
        ),
        Some(Duration::from_secs(60)),
    );
    let port = srv.port();

    let (st, empty_status) = http_req(port, Method::GET, "/api/setup/status", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(empty_status["ready"], json!(false));

    let agy_marker = root.join("agy-called");
    write_fake_bin(
        &bin_dir,
        "agy",
        &format!("#!/bin/sh\necho called > '{}'\n", agy_marker.display()),
    );

    let (st, agy_only) = http_req(port, Method::GET, "/api/setup/status?refresh=1", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(agy_only["ready"], json!(true));
    assert_eq!(agy_only["warnings"], json!([]));
    assert!(!agy_marker.exists());

    let agy = agy_only["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .find(|c| c["id"] == "agy")
        .expect("agy");
    assert_eq!(agy["state"], "unknown");
    assert_eq!(agy["installed"], json!(true));
    assert_eq!(agy["message"], "세션 시작 시 확인");

    write_fake_bin(
        &bin_dir,
        "agy",
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'agy 1.6.7'; exit 0; fi\nif [ \"$1\" = \"usage\" ] && [ \"$2\" = \"--json\" ]; then echo 'Error: Please sign in to view account usage. Launch the CLI without arguments to sign in.' >&2; exit 1; fi\nexit 1\n",
    );
    srv.set_test_setup_probe_env(
        Some(
            SetupProbeEnv::for_isolated_path(
                bin_dir.clone(),
                home_dir.clone(),
                Duration::from_secs(2),
            )
            .with_class_b_off(false),
        ),
        Some(Duration::from_secs(60)),
    );
    let (st, agy_transient) =
        http_req(port, Method::GET, "/api/setup/status?refresh=1", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(agy_transient["ready"], json!(true));
    let transient_agy = agy_transient["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .find(|c| c["id"] == "agy")
        .expect("agy");
    assert_eq!(transient_agy["state"], "unknown");
    assert_eq!(transient_agy["loggedIn"], Value::Null);
    assert_eq!(transient_agy["loginDeferredToSession"], json!(true));
    assert_eq!(transient_agy["message"], "세션 시작 시 확인");

    write_fake_bin(
        &bin_dir,
        "agy",
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'agy 1.5.25'; exit 0; fi\nif [ \"$1\" = \"usage\" ] && [ \"$2\" = \"--json\" ]; then echo '{\"status\":\"SUCCESS\",\"command\":{\"name\":\"usage\",\"data\":{\"groups\":[]}}}'; exit 0; fi\nexit 1\n",
    );
    srv.set_test_setup_probe_env(
        Some(
            SetupProbeEnv::for_isolated_path(bin_dir, home_dir, Duration::from_secs(2))
                .with_class_b_off(false),
        ),
        Some(Duration::from_secs(60)),
    );
    let (st, agy_probed) = http_req(port, Method::GET, "/api/setup/status?refresh=1", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(agy_probed["ready"], json!(true));
    let probed_agy = agy_probed["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .find(|c| c["id"] == "agy")
        .expect("agy");
    assert_eq!(probed_agy["state"], "ok");
    assert_eq!(probed_agy["loggedIn"], json!(true));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

fn find_check<'a>(status: &'a Value, id: &str) -> &'a Value {
    status["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .find(|c| c["id"] == id)
        .expect("check present")
}

#[tokio::test]
async fn setup_status_reports_broken_installs_without_running_cli_and_omits_broken_when_healthy() {
    let root = unique_temp_dir("broken-install");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    for dir in [&data_dir, &lock_dir, &bin_dir, &home_dir] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    disable_live_discovery_in_settings(&data_dir);

    let marker = root.join("cli-called");
    let claude = bin_dir.join("claude");
    let codex = bin_dir.join("codex");
    let agy = bin_dir.join("agy");
    std::os::unix::fs::symlink("gone/cli.js", &claude).expect("dangling claude");
    fs::write(
        &codex,
        format!("#!/bin/sh\necho codex >> '{}'\n", marker.display()),
    )
    .expect("write codex");
    fs::set_permissions(&codex, fs::Permissions::from_mode(0o644)).expect("chmod codex");
    let agy_partner = bin_dir.join("agy-loop");
    std::os::unix::fs::symlink(&agy_partner, &agy).expect("agy loop");
    std::os::unix::fs::symlink(&agy, &agy_partner).expect("agy loop back");

    let srv = spawn_server_isolated(
        test_config(data_dir, lock_dir),
        home_dir.clone(),
        bin_dir.clone(),
    )
    .await
    .expect("spawn server");
    srv.set_test_setup_probe_env(
        Some(
            SetupProbeEnv::for_isolated_path(
                bin_dir.clone(),
                home_dir.clone(),
                Duration::from_secs(2),
            )
            .with_class_b_off(true),
        ),
        Some(Duration::from_secs(60)),
    );
    let port = srv.port();

    let (st, status) = http_req(port, Method::GET, "/api/setup/status", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(status["ready"], json!(false));
    let expected = [
        (
            "claude",
            &claude,
            "dangling_link",
            "없는 파일을 가리킵니다",
            Some(bin_dir.join("gone/cli.js").display().to_string()),
        ),
        (
            "codex",
            &codex,
            "not_executable",
            "실행 권한이 없습니다",
            None,
        ),
        (
            "agy",
            &agy,
            "dangling_link",
            "없는 파일을 가리킵니다",
            Some(agy_partner.display().to_string()),
        ),
    ];
    for (id, path, code, reason, target) in expected {
        let check = find_check(&status, id);
        let mut entry = json!({"path": path.display().to_string(), "code": code, "reason": reason});
        if let Some(target) = target {
            entry["target"] = json!(target);
        }
        assert_eq!(check["broken"], json!([entry]), "{id}: {check}");
        assert_eq!(check["installed"], json!(false), "{id}");
        assert_eq!(check["state"], "error", "{id}");
        assert_eq!(check["executablePath"], Value::Null, "{id}");
        assert_eq!(check["version"], Value::Null, "{id}");
        assert_eq!(check["loggedIn"], Value::Null, "{id}");
        assert!(check.get("detail").is_none(), "{id}: {check}");
        assert_eq!(check["fix"]["kind"], "install", "{id}");
        let message = check["message"].as_str().expect("message");
        assert!(
            message.contains("설치되어 있지만 깨졌습니다")
                && message.contains(&format!("`{}` {reason}", path.display()))
                && message.ends_with("다시 설치하거나 남은 shim을 지우세요"),
            "{id}: {message}"
        );
        assert!(fs::symlink_metadata(path).is_ok(), "{id} copy kept");
    }
    assert!(!marker.exists(), "broken installs must not run the CLI");

    fs::remove_file(&claude).expect("remove dangling claude");
    write_fake_bin(
        &bin_dir,
        "claude",
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo '2.1.300 (Claude Code)'; exit 0; fi\necho '{\"loggedIn\":true,\"authMethod\":\"oauth\"}'\n",
    );
    let (st, healed) = http_req(port, Method::GET, "/api/setup/status?refresh=1", None).await;
    assert_eq!(st, StatusCode::OK);
    let claude_check = find_check(&healed, "claude");
    assert_eq!(claude_check["installed"], json!(true));
    assert!(claude_check.get("broken").is_none(), "{claude_check}");
    assert_eq!(find_check(&healed, "codex")["state"], "error");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn manual_agy_setup_reuses_host_windows_without_another_cli_call() {
    let root = unique_temp_dir("manual-agy-observation");
    let data = root.join("data");
    let lock = root.join("lock");
    let bin = root.join("bin");
    let home = root.join("home");
    for dir in [&data, &lock, &bin, &home] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    let calls = root.join("calls");
    let reply = root.join("reply");
    let result = json!({"status":"SUCCESS","command":{"name":"usage","data":{"groups":[{
        "name":"g","buckets":[
          {"id":"weekly","remaining_percent":37},
          {"id":"5h","remaining_percent":0},
          {"id":"expired","remaining_percent":92,"reset_time":"2020-01-01T00:00:00Z"}
        ]
    }]}}});
    fs::write(&reply, result.to_string()).expect("reply");
    write_fake_bin(
        &bin,
        "agy",
        &format!(
            "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'agy 1.5.31'; exit 0; fi\n[ \"$*\" = 'usage --json' ] || exit 1\necho hit >> '{}'\n/bin/cat '{}'\n",
            calls.display(),
            reply.display()
        ),
    );
    let server = af_desk_server::server::spawn_server_isolated(
        test_config(data.clone(), lock),
        home.clone(),
        bin.clone(),
    )
    .await
    .expect("isolated server");
    let env =
        SetupProbeEnv::for_isolated_path(bin, home, Duration::from_secs(2)).with_class_b_off(false);
    server.set_test_setup_probe_env(Some(env.clone()), None);
    let port = server.port();
    let setup = "/api/setup/status?refresh=1";
    let usage = "/api/usage/limits";
    assert_eq!(
        http_req(port, Method::GET, "/api/setup/status", None)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        http_req(port, Method::GET, usage, None).await.1["windows"],
        json!([])
    );
    assert!(!calls.exists());
    for id in ["isolated-a", "isolated-b"] {
        let account = json!({
            "id":id, "providerKind":"agy", "label":id, "authMode":"subscription_cli",
            "enabled":true, "profileIsolation":"isolated_dir"
        });
        let (st, _) = http_req(port, Method::POST, "/api/provider-accounts", Some(account)).await;
        assert_eq!(st, StatusCode::CREATED);
    }
    let (st, status) = http_req(port, Method::GET, setup, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(find_check(&status, "agy")["loggedIn"], true);
    assert!(find_check(&status, "agy").get("windows").is_none());
    let mut first = None;
    for order in [["isolated-b", "isolated-a"], ["isolated-a", "isolated-b"]] {
        let (st, _) = http_req(
            port,
            Method::POST,
            "/api/provider-accounts/reorder",
            Some(json!({"orderedIds":order})),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            http_req(port, Method::GET, setup, None).await.0,
            StatusCode::OK
        );
        let (st, limits) = http_req(port, Method::GET, usage, None).await;
        assert_eq!(st, StatusCode::OK);
        let entries = limits["summary"]["entries"].as_array().expect("entries");
        let host = entries
            .iter()
            .find(|e| e["accountId"] == "default:agy")
            .expect("host");
        assert_eq!(host["source"], "host");
        assert_eq!(host["remainingPercent"], 0);
        assert_eq!(host["manualRefreshAllowed"], true);
        for id in ["isolated-a", "isolated-b"] {
            let row = entries
                .iter()
                .find(|e| e["accountId"] == id)
                .expect("account");
            assert_eq!(row["source"], "account");
            assert_eq!(row["state"], "unknown");
            assert!(row["remainingPercent"].is_null());
            assert_eq!(row["unavailableReason"], "identity_unverified");
            assert_eq!(row["manualRefreshAllowed"], false);
        }
        let rows = limits["windows"].as_array().expect("windows");
        assert_eq!(rows.len(), 2, "{limits}");
        assert!(
            rows.iter()
                .all(|row| row["accountId"] == "default:agy" && row["provider"] == "agy")
        );
        assert!(
            rows.iter()
                .any(|row| row["windowId"] == "weekly" && row["usedPercent"] == 63.0)
        );
        assert!(rows.iter().any(|row| row["windowId"] == "5h"
            && row["usedPercent"] == 100.0
            && row["status"] == "limited"));
        assert_eq!(rows, first.get_or_insert_with(|| rows.clone()));
    }
    assert_eq!(fs::read_to_string(&calls).expect("calls"), "hit\n");
    let state = server.state();
    state
        .batch2_state
        .setup_status_cache
        .invalidate_provider("codex");
    assert_eq!(
        http_req(port, Method::GET, "/api/setup/status", None)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        http_req(port, Method::GET, usage, None).await.1["windows"],
        json!(first)
    );
    assert_eq!(fs::read_to_string(&calls).expect("calls"), "hit\n");
    for (body, logged_in) in [
        (r#"{"loggedIn":false}"#, json!(false)),
        ("invalid", Value::Null),
    ] {
        fs::write(&reply, body).expect("replace synthetic reply");
        state
            .batch2_state
            .setup_status_cache
            .invalidate_provider("agy");
        assert_eq!(
            http_req(port, Method::GET, usage, None).await.1["windows"],
            json!([])
        );
        let (_, status) = http_req(port, Method::GET, setup, None).await;
        assert_eq!(find_check(&status, "agy")["loggedIn"], logged_in);
        assert_eq!(
            http_req(port, Method::GET, usage, None).await.1["windows"],
            json!([])
        );
    }
    drop(state);
    fs::write(&reply, result.to_string()).expect("reply");
    let (_, recovered) = http_req(port, Method::GET, setup, None).await;
    assert_eq!(find_check(&recovered, "agy")["loggedIn"], true);
    let (_, limits) = http_req(port, Method::GET, usage, None).await;
    assert_eq!(limits["windows"].as_array().expect("windows").len(), 2);
    server.set_test_setup_probe_env(Some(env), Some(Duration::ZERO));
    assert_eq!(
        http_req(port, Method::GET, setup, None).await.0,
        StatusCode::OK
    );
    assert_eq!(
        http_req(port, Method::GET, usage, None).await.1["windows"],
        json!([])
    );
    fs::write(
        data.join("settings.json"),
        r#"{"providers":{"disabled":["agy"]}}"#,
    )
    .expect("disable");
    assert_eq!(
        http_req(port, Method::GET, setup, None).await.0,
        StatusCode::OK
    );
    assert_eq!(
        fs::read_to_string(&calls).expect("calls").lines().count(),
        5
    );
    server.shutdown().await;
    fs::remove_dir_all(root).expect("cleanup");
}

#[cfg(unix)]
#[tokio::test]
async fn host_cli_usage_summary_synthesizes_three_providers_respects_disabled_db_and_manual_agy() {
    let root = unique_temp_dir("host-cli-usage-summary");
    let data = root.join("data");
    let lock = root.join("lock");
    let bin = root.join("bin");
    let home = root.join("home");
    for dir in [&data, &lock, &bin, &home] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    let agy_host_dir = home.join(".gemini").join("antigravity-cli");
    fs::create_dir_all(&agy_host_dir).expect("mkdir agy host");
    fs::write(agy_host_dir.join("installation_id"), "host-agy-install")
        .expect("write agy installation_id");
    let agy_calls = root.join("agy-usage-calls");
    write_fake_bin(
        &bin,
        "claude",
        "#!/bin/sh\nif [ \"$1\" = --version ]; then echo '2.1.353 (Claude Code)'; exit 0; fi\nif [ \"$1\" = auth ] && [ \"$2\" = status ]; then echo '{\"loggedIn\":true,\"authMethod\":\"claude.ai\",\"email\":\"host@example.com\"}'; exit 0; fi\nexit 0\n",
    );
    write_fake_bin(
        &bin,
        "codex",
        "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'codex-cli 0.118.0'; exit 0; fi\nif [ \"$1\" = login ] && [ \"$2\" = status ]; then echo 'Logged in using ChatGPT'; exit 0; fi\nexit 0\n",
    );
    let agy_reply = json!({"status":"SUCCESS","command":{"name":"usage","data":{"groups":[{
        "name":"g","buckets":[{"id":"weekly","remaining_percent":62}]
    }]}}});
    let agy_logged_out_reply = json!({
        "status": "UNAUTHENTICATED",
        "error": { "message": "Not logged in. Run agy acp --login" }
    });
    write_fake_bin(
        &bin,
        "agy",
        &format!(
            "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'agy 1.5.31'; exit 0; fi\nif [ \"$*\" = 'usage --json' ]; then echo hit >> '{}'; if [ -f \"$HOME/.gemini/antigravity-cli/installation_id\" ]; then printf '%s\\n' '{}'; exit 0; fi; printf '%s\\n' '{}'; exit 1; fi\nexit 1\n",
            agy_calls.display(),
            agy_reply,
            agy_logged_out_reply
        ),
    );
    let server = af_desk_server::server::spawn_server_isolated(
        test_config(data.clone(), lock),
        home.clone(),
        bin.clone(),
    )
    .await
    .expect("isolated server");
    let env =
        SetupProbeEnv::for_isolated_path(bin, home, Duration::from_secs(2)).with_class_b_off(false);
    server.set_test_setup_probe_env(Some(env), None);
    let port = server.port();

    let (st_before, before) = http_req(port, Method::GET, "/api/usage/limits", None).await;
    assert_eq!(st_before, StatusCode::OK);
    assert_eq!(before["summary"]["entries"], json!([]));

    let (st_setup, setup_body) = http_req(port, Method::GET, "/api/setup/status", None).await;
    assert_eq!(st_setup, StatusCode::OK);
    assert_eq!(find_check(&setup_body, "claude")["loggedIn"], true);
    assert_eq!(find_check(&setup_body, "codex")["loggedIn"], true);
    assert_eq!(find_check(&setup_body, "agy")["installed"], true);
    assert!(!agy_calls.exists());

    let (st_limits, limits) = http_req(port, Method::GET, "/api/usage/limits", None).await;
    assert_eq!(st_limits, StatusCode::OK);
    let entries = limits["summary"]["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 3, "{entries:?}");
    for (id, expected_reason, expected_manual_refresh) in [
        ("default:claude", Value::Null, false),
        ("default:codex", Value::Null, false),
        ("default:agy", json!("manual_only"), true),
    ] {
        let row = entries
            .iter()
            .find(|e| e["accountId"] == id)
            .unwrap_or_else(|| panic!("missing {id}: {entries:?}"));
        assert_eq!(row["source"], "host");
        assert_eq!(row["state"], "unknown");
        assert_eq!(row["validity"], "unavailable");
        assert_eq!(row["unavailableReason"], expected_reason);
        assert_eq!(row["manualRefreshAllowed"], expected_manual_refresh);
    }
    assert!(!agy_calls.exists());
    server
        .state()
        .batch2_state
        .setup_status_cache
        .invalidate_provider("codex");
    let (_, invalidated) = http_req(port, Method::GET, "/api/usage/limits", None).await;
    assert!(
        invalidated["summary"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["accountId"] != "default:codex"),
        "{invalidated}"
    );
    assert_eq!(
        http_req(port, Method::GET, "/api/setup/status", None)
            .await
            .0,
        StatusCode::OK
    );

    fs::write(
        data.join("settings.json"),
        r#"{"providers":{"disabled":["codex"]}}"#,
    )
    .expect("disable codex");
    let (_, after_disable) = http_req(port, Method::GET, "/api/usage/limits", None).await;
    let disabled_entries = after_disable["summary"]["entries"]
        .as_array()
        .expect("entries");
    assert_eq!(disabled_entries.len(), 2, "{disabled_entries:?}");
    assert!(
        disabled_entries
            .iter()
            .all(|e| e["provider"] != "codex" && e["accountId"] != "default:codex")
    );
    let _ = fs::remove_file(data.join("settings.json"));

    let (st_create, _) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "acc-claude-team",
            "providerKind": "claude",
            "label": "Team Claude",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "enabled": true
        })),
    )
    .await;
    assert_eq!(st_create, StatusCode::CREATED);
    let (_, after_db) = http_req(port, Method::GET, "/api/usage/limits", None).await;
    let db_entries = after_db["summary"]["entries"].as_array().expect("entries");
    assert_eq!(db_entries.len(), 3, "{db_entries:?}");
    let claude_team = db_entries
        .iter()
        .find(|e| e["accountId"] == "acc-claude-team" && e["source"] == "account")
        .expect("acc-claude-team");
    assert_eq!(claude_team["unavailableReason"], "identity_unverified");
    assert_eq!(claude_team["manualRefreshAllowed"], false);
    assert!(
        db_entries
            .iter()
            .all(|e| e["accountId"] != "default:claude")
    );
    let codex_host = db_entries
        .iter()
        .find(|e| e["accountId"] == "default:codex" && e["source"] == "host")
        .expect("default:codex");
    assert!(codex_host["unavailableReason"].is_null());
    assert_eq!(codex_host["manualRefreshAllowed"], false);
    let agy_host = db_entries
        .iter()
        .find(|e| e["accountId"] == "default:agy" && e["source"] == "host")
        .expect("default:agy");
    assert_eq!(agy_host["unavailableReason"], "manual_only");
    assert_eq!(agy_host["manualRefreshAllowed"], true);

    let (st_disable_acc, _) = http_req(
        port,
        Method::PATCH,
        "/api/provider-accounts/acc-claude-team",
        Some(json!({ "enabled": false })),
    )
    .await;
    assert_eq!(st_disable_acc, StatusCode::OK);
    let (_, after_inactive_db) = http_req(port, Method::GET, "/api/usage/limits", None).await;
    let inactive_entries = after_inactive_db["summary"]["entries"]
        .as_array()
        .expect("entries");
    assert!(
        inactive_entries
            .iter()
            .any(|e| e["accountId"] == "default:claude" && e["source"] == "host")
    );
    assert!(
        inactive_entries
            .iter()
            .all(|e| e["accountId"] != "acc-claude-team")
    );

    let (st_auto_reject, auto_err) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/default:agy/probe",
        None,
    )
    .await;
    assert_eq!(st_auto_reject, StatusCode::BAD_REQUEST);
    assert_eq!(auto_err["error"]["code"], "manual_refresh_required");
    assert!(!agy_calls.exists());

    let (st_manual, manual_resp) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/default:agy/probe?refresh=manual",
        None,
    )
    .await;
    assert_eq!(st_manual, StatusCode::OK);
    assert_eq!(manual_resp["id"], "default:agy");
    assert_eq!(manual_resp["ok"], true);
    assert!(!agy_calls.exists());

    let (st_refresh, _) = http_req(port, Method::GET, "/api/setup/status?refresh=1", None).await;
    assert_eq!(st_refresh, StatusCode::OK);
    let (_, after_manual_agy) = http_req(port, Method::GET, "/api/usage/limits", None).await;
    let agy_entry = after_manual_agy["summary"]["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .find(|e| e["accountId"] == "default:agy")
        .expect("default:agy");
    assert_eq!(agy_entry["source"], "host");
    assert_eq!(agy_entry["state"], "available");
    assert_eq!(agy_entry["validity"], "fresh");
    assert_eq!(agy_entry["remainingPercent"], 62);
    assert!(agy_entry["unavailableReason"].is_null());
    assert_eq!(agy_entry["manualRefreshAllowed"], true);
    assert_eq!(fs::read_to_string(&agy_calls).expect("agy calls"), "hit\n");

    fs::remove_file(agy_host_dir.join("installation_id")).expect("remove agy installation_id");
    let (st_signed_out_probe, signed_out_probe) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/default:agy/probe?refresh=manual",
        None,
    )
    .await;
    assert_eq!(st_signed_out_probe, StatusCode::OK);
    assert_eq!(signed_out_probe["id"], "default:agy");
    assert_eq!(signed_out_probe["ok"], false);
    let (_, after_sign_out) = http_req(port, Method::GET, "/api/usage/limits", None).await;
    let signed_out_agy = after_sign_out["summary"]["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .find(|e| e["accountId"] == "default:agy")
        .expect("default:agy");
    assert_eq!(signed_out_agy["manualRefreshAllowed"], false);
    assert_eq!(fs::read_to_string(&agy_calls).expect("agy calls"), "hit\n");

    write_fake_bin(
        &root.join("bin"),
        "grok",
        r#"#!/bin/sh
case "$1" in
  --version) echo 'grok 2.0.31' ;;
  whoami) if [ "$2" = --format ]; then echo '{"isAuthenticated":true,"userId":"host-user"}'; else echo 'Logged in'; fi ;;
  usage) echo '{"usedPercent":24}' ;;
  *) exit 1 ;;
esac
"#,
    );
    server
        .state()
        .batch2_state
        .setup_status_cache
        .invalidate_provider("grok");
    let (status, confirmed) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts/default:grok/probe?refresh=manual",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{confirmed}");
    assert_eq!(
        confirmed["status"]["usage"]["limitingRemainingPercent"], 76.0,
        "{confirmed}"
    );
    let (_, current) = http_req(port, Method::GET, "/api/usage/limits", None).await;
    assert!(
        current["summary"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["accountId"] == "default:grok" && e["limitingRemainingPercent"] == 76.0),
        "{current}"
    );

    server.shutdown().await;
    fs::remove_dir_all(root).expect("cleanup");
}

#[cfg(unix)]
#[tokio::test]
async fn cold_host_agy_usage_summary_reports_manual_only_and_narrows_after_manual_refresh() {
    let root = unique_temp_dir("cold-host-agy-manual-only");
    let data = root.join("data");
    let lock = root.join("lock");
    let lock_after_restart = root.join("lock-restart");
    let bin = root.join("bin");
    let home = root.join("home");
    for dir in [&data, &lock, &lock_after_restart, &bin, &home] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    let agy_calls = root.join("agy-usage-calls");
    write_fake_bin(
        &bin,
        "claude",
        "#!/bin/sh\nif [ \"$1\" = --version ]; then echo '2.1.353 (Claude Code)'; exit 0; fi\nif [ \"$1\" = auth ] && [ \"$2\" = status ]; then echo '{\"loggedIn\":true,\"authMethod\":\"claude.ai\",\"email\":\"host@example.com\"}'; exit 0; fi\nexit 0\n",
    );
    write_fake_bin(
        &bin,
        "codex",
        "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'codex-cli 0.118.0'; exit 0; fi\nif [ \"$1\" = login ] && [ \"$2\" = status ]; then echo 'Logged in using ChatGPT'; exit 0; fi\nexit 0\n",
    );
    let agy_reply = json!({"status":"SUCCESS","command":{"name":"usage","data":{"groups":[{
        "name":"g","buckets":[
          {"id":"5h","remaining_percent":64},
          {"id":"weekly","remaining_percent":63}
        ]
    }]}}});
    write_fake_bin(
        &bin,
        "agy",
        &format!(
            "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'agy 1.6.1'; exit 0; fi\nif [ \"$*\" = 'usage --json' ]; then echo hit >> '{}'; printf '%s\\n' '{}'; exit 0; fi\nexit 1\n",
            agy_calls.display(),
            agy_reply
        ),
    );
    let env = SetupProbeEnv::for_isolated_path(bin.clone(), home.clone(), Duration::from_secs(2))
        .with_class_b_off(false);

    let server = af_desk_server::server::spawn_server_isolated(
        test_config(data.clone(), lock),
        home.clone(),
        bin.clone(),
    )
    .await
    .expect("isolated server");
    server.set_test_setup_probe_env(Some(env.clone()), None);
    let port = server.port();

    let (st_setup, setup_body) = http_req(port, Method::GET, "/api/setup/status", None).await;
    assert_eq!(st_setup, StatusCode::OK);
    assert_eq!(find_check(&setup_body, "agy")["installed"], true);
    assert_eq!(
        http_req(port, Method::GET, "/api/snapshot", None).await.0,
        StatusCode::OK
    );
    assert!(!agy_calls.exists());

    let (st_cold, cold_limits) = http_req(port, Method::GET, "/api/usage/limits", None).await;
    assert_eq!(st_cold, StatusCode::OK);
    assert_eq!(cold_limits["windows"], json!([]));
    let cold_entries = cold_limits["summary"]["entries"]
        .as_array()
        .expect("entries");
    for (id, provider, expected_reason, expected_manual_refresh) in [
        ("default:agy", "agy", json!("manual_only"), true),
        ("default:claude", "claude", Value::Null, false),
        ("default:codex", "codex", Value::Null, false),
    ] {
        let row = cold_entries
            .iter()
            .find(|e| e["accountId"] == id)
            .unwrap_or_else(|| panic!("missing {id}: {cold_entries:?}"));
        assert_eq!(row["provider"], provider);
        assert_eq!(row["source"], "host");
        assert_eq!(row["state"], "unknown");
        assert_eq!(row["validity"], "unavailable");
        assert_eq!(row["unavailableReason"], expected_reason);
        assert_eq!(row["manualRefreshAllowed"], expected_manual_refresh);
    }
    assert!(!agy_calls.exists());

    let (st_refresh, refreshed_setup) =
        http_req(port, Method::GET, "/api/setup/status?refresh=1", None).await;
    assert_eq!(st_refresh, StatusCode::OK);
    assert_eq!(find_check(&refreshed_setup, "agy")["loggedIn"], true);

    let (st_after, after_limits) = http_req(port, Method::GET, "/api/usage/limits", None).await;
    assert_eq!(st_after, StatusCode::OK);
    let agy_after = after_limits["summary"]["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .find(|e| e["accountId"] == "default:agy")
        .expect("default:agy");
    assert_eq!(agy_after["provider"], "agy");
    assert_eq!(agy_after["source"], "host");
    assert_eq!(agy_after["state"], "available");
    assert_eq!(agy_after["validity"], "fresh");
    assert_eq!(agy_after["remainingPercent"], 63);
    assert!(agy_after["unavailableReason"].is_null());
    assert_eq!(agy_after["manualRefreshAllowed"], true);
    assert_eq!(fs::read_to_string(&agy_calls).expect("agy calls"), "hit\n");

    let (st_repeat, _) = http_req(port, Method::GET, "/api/setup/status?refresh=1", None).await;
    assert_eq!(st_repeat, StatusCode::OK);
    assert_eq!(fs::read_to_string(&agy_calls).expect("agy calls"), "hit\n");

    server.set_test_setup_probe_env(Some(env.clone()), Some(Duration::ZERO));
    let (st_expired_setup, _) = http_req(port, Method::GET, "/api/setup/status", None).await;
    assert_eq!(st_expired_setup, StatusCode::OK);
    let (st_expired_limits, expired_limits) =
        http_req(port, Method::GET, "/api/usage/limits", None).await;
    assert_eq!(st_expired_limits, StatusCode::OK);
    assert_eq!(expired_limits["windows"], json!([]));
    let expired_entries = expired_limits["summary"]["entries"]
        .as_array()
        .expect("entries");
    for (id, expected_reason, expected_manual_refresh) in [
        ("default:agy", json!("manual_only"), true),
        ("default:claude", Value::Null, false),
        ("default:codex", Value::Null, false),
    ] {
        let row = expired_entries
            .iter()
            .find(|e| e["accountId"] == id)
            .unwrap_or_else(|| panic!("missing {id} after expiry: {expired_entries:?}"));
        assert_eq!(row["source"], "host");
        assert_eq!(row["state"], "unknown");
        assert_eq!(row["validity"], "unavailable");
        assert_eq!(row["unavailableReason"], expected_reason);
        assert_eq!(row["manualRefreshAllowed"], expected_manual_refresh);
    }
    assert_eq!(fs::read_to_string(&agy_calls).expect("agy calls"), "hit\n");

    let probes_path = data.join("provider-account-probes.json");
    fs::write(
        &probes_path,
        serde_json::to_string(&json!({
            "legacy:agy": {
                "authState": "needs_login",
                "lastCheckedAt": "2026-12-21T00:00:00Z"
            }
        }))
        .expect("serialize signed-out probe"),
    )
    .expect("write signed-out probe");
    let (st_signed_out, signed_out_limits) =
        http_req(port, Method::GET, "/api/usage/limits", None).await;
    assert_eq!(st_signed_out, StatusCode::OK);
    let signed_out_entries = signed_out_limits["summary"]["entries"]
        .as_array()
        .expect("entries");
    let agy_signed_out = signed_out_entries
        .iter()
        .find(|e| e["accountId"] == "default:agy")
        .expect("default:agy signed out");
    assert_eq!(agy_signed_out["state"], "unknown");
    assert_eq!(agy_signed_out["unavailableReason"], "auth_failed");
    assert_eq!(agy_signed_out["manualRefreshAllowed"], false);
    let claude_signed_out_side = signed_out_entries
        .iter()
        .find(|e| e["accountId"] == "default:claude")
        .expect("default:claude");
    assert!(claude_signed_out_side["unavailableReason"].is_null());
    assert_eq!(claude_signed_out_side["manualRefreshAllowed"], false);
    assert_eq!(fs::read_to_string(&agy_calls).expect("agy calls"), "hit\n");
    fs::remove_file(&probes_path).expect("remove signed-out probe");

    server.shutdown().await;

    let restarted = af_desk_server::server::spawn_server_isolated(
        test_config(data.clone(), lock_after_restart),
        home,
        bin,
    )
    .await
    .expect("restarted isolated server");
    restarted.set_test_setup_probe_env(Some(env), None);
    let restart_port = restarted.port();

    let (st_restart_setup, _) =
        http_req(restart_port, Method::GET, "/api/setup/status", None).await;
    assert_eq!(st_restart_setup, StatusCode::OK);
    assert_eq!(fs::read_to_string(&agy_calls).expect("agy calls"), "hit\n");

    let (st_restart_limits, restart_limits) =
        http_req(restart_port, Method::GET, "/api/usage/limits", None).await;
    assert_eq!(st_restart_limits, StatusCode::OK);
    let restart_entries = restart_limits["summary"]["entries"]
        .as_array()
        .expect("entries");
    for (id, provider, expected_reason, expected_manual_refresh) in [
        ("default:agy", "agy", json!("manual_only"), true),
        ("default:claude", "claude", Value::Null, false),
        ("default:codex", "codex", Value::Null, false),
    ] {
        let row = restart_entries
            .iter()
            .find(|e| e["accountId"] == id)
            .unwrap_or_else(|| panic!("missing {id} after restart: {restart_entries:?}"));
        assert_eq!(row["provider"], provider);
        assert_eq!(row["source"], "host");
        assert_eq!(row["state"], "unknown");
        assert_eq!(row["validity"], "unavailable");
        assert_eq!(row["unavailableReason"], expected_reason);
        assert_eq!(row["manualRefreshAllowed"], expected_manual_refresh);
    }
    assert_eq!(fs::read_to_string(&agy_calls).expect("agy calls"), "hit\n");

    restarted.shutdown().await;
    fs::remove_dir_all(root).expect("cleanup");
}

#[tokio::test]
async fn setup_recovery_binds_opt_in_refusal_and_retry_to_the_installation() {
    let root = unique_temp_dir("setup-recovery");
    let data = root.join("data");
    let lock = root.join("lock");
    let bin = root.join("bin");
    let home = root.join("home");
    for dir in [&data, &lock, &bin, &home] {
        fs::create_dir_all(dir).unwrap();
    }
    disable_live_discovery_in_settings(&data);
    let server = spawn_server_isolated(test_config(data.clone(), lock), home.clone(), bin.clone())
        .await
        .unwrap();
    server.set_test_setup_probe_env(
        Some(
            SetupProbeEnv::for_isolated_path(bin, home, Duration::from_secs(2))
                .with_class_b_off(true),
        ),
        Some(Duration::from_secs(60)),
    );
    let port = server.port();
    let get = "/api/setup/status?recovery=1";
    let post = "/api/setup/complete";
    let (st, initial) = http_req(port, Method::GET, get, None).await;
    assert_eq!(st, StatusCode::OK);
    let scope = initial["setupRecoveryScope"].as_str().unwrap();
    assert_eq!(scope.len(), 64);
    assert_eq!(initial["setupCompleted"], false);
    let (_, ordinary) = http_req(port, Method::GET, "/api/setup/status", None).await;
    assert!(ordinary.get("setupRecoveryScope").is_none());
    let (st, rejected) = http_req(
        port,
        Method::POST,
        post,
        Some(json!({"setupRecoveryScope":"wrong"})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(rejected["error"]["code"], "setup_scope_changed");
    let (_, unchanged) = http_req(port, Method::GET, get, None).await;
    assert_eq!(unchanged["setupCompleted"], false);
    let body = json!({"setupRecoveryScope":scope});
    let settings = data.join("settings.json");
    let saved = fs::read(&settings).unwrap();
    fs::write(&settings, "{").unwrap();
    let (st, error) = http_req(port, Method::POST, post, Some(body.clone())).await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error["error"]["code"], "setup_save_failed");
    assert_eq!(error["error"]["setupRecoveryScope"], scope);
    let (_, unknown) = http_req(port, Method::GET, get, None).await;
    assert!(unknown.get("setupRecoveryScope").is_none());
    fs::write(settings, saved).unwrap();
    let (st, done) = http_req(port, Method::POST, post, Some(body)).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(done["setupCompleted"], true);
    let (_, final_status) = http_req(port, Method::GET, get, None).await;
    assert_eq!(final_status["setupCompleted"], true);
    assert_eq!(final_status["setupRecoveryScope"], scope);
    server.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn host_agy_usage_summary_resolves_freshest_probe_across_aliases_and_restart() {
    let root = unique_temp_dir("host-agy-alias-freshness");
    let data = root.join("data");
    let lock = root.join("lock");
    let lock_after_restart = root.join("lock-restart");
    let bin = root.join("bin");
    let home = root.join("home");
    for dir in [&data, &lock, &lock_after_restart, &bin, &home] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    let agy_calls = root.join("agy-usage-calls");
    write_fake_bin(
        &bin,
        "claude",
        "#!/bin/sh\nif [ \"$1\" = --version ]; then echo '2.1.353 (Claude Code)'; exit 0; fi\nif [ \"$1\" = auth ] && [ \"$2\" = status ]; then echo '{\"loggedIn\":true,\"authMethod\":\"claude.ai\",\"email\":\"host@example.com\"}'; exit 0; fi\nexit 0\n",
    );
    write_fake_bin(
        &bin,
        "agy",
        &format!(
            "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'agy 1.6.1'; exit 0; fi\nif [ \"$*\" = 'usage --json' ]; then echo hit >> '{}'; exit 0; fi\nexit 1\n",
            agy_calls.display()
        ),
    );
    let env = SetupProbeEnv::for_isolated_path(bin.clone(), home.clone(), Duration::from_secs(2))
        .with_class_b_off(false);

    let server = af_desk_server::server::spawn_server_isolated(
        test_config(data.clone(), lock),
        home.clone(),
        bin.clone(),
    )
    .await
    .expect("isolated server");
    server.set_test_setup_probe_env(Some(env.clone()), None);
    let port = server.port();

    let (st_setup, _) = http_req(port, Method::GET, "/api/setup/status", None).await;
    assert_eq!(st_setup, StatusCode::OK);
    assert!(!agy_calls.exists());

    let probes_path = data.join("provider-account-probes.json");
    let find_entry = |body: &Value, id: &str| {
        body["summary"]["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .find(|e| e["accountId"] == id)
            .cloned()
            .unwrap_or_else(|| panic!("missing {id}: {body}"))
    };

    for (probes_json, expected_reason, expected_manual_refresh) in [
        (
            json!({
                "legacy:agy": {
                    "authState": "needs_login",
                    "lastCheckedAt": "2026-12-21T00:00:00Z"
                },
                "default:agy": {
                    "authState": "ready",
                    "lastCheckedAt": "2026-12-21T01:00:00Z"
                },
                "acc-other-agy": {
                    "authState": "needs_login",
                    "lastCheckedAt": "2026-12-21T05:00:00Z"
                }
            }),
            "manual_only",
            true,
        ),
        (
            json!({
                "default:agy": {
                    "authState": "ready",
                    "lastCheckedAt": "2026-12-21T00:00:00Z"
                },
                "legacy:agy": {
                    "authState": "needs_login",
                    "lastCheckedAt": "2026-12-21T01:00:00Z"
                }
            }),
            "auth_failed",
            false,
        ),
        (
            json!({
                "default:agy": {
                    "authState": "ready",
                    "lastCheckedAt": "2026-12-21T02:00:00Z"
                },
                "legacy:agy": {
                    "authState": "needs_login",
                    "lastCheckedAt": "2026-12-21T11:00:00+09:00"
                }
            }),
            "manual_only",
            true,
        ),
        (
            json!({
                "legacy:agy": {
                    "authState": "ready",
                    "lastCheckedAt": "2026-12-21T00:00:00Z"
                },
                "default:agy": {
                    "authState": "ready",
                    "lastCheckedAt": "2026-12-21T03:00:00Z",
                    "loginExpiresAt": "2020-01-01T00:00:00Z"
                }
            }),
            "auth_failed",
            false,
        ),
        (
            json!({
                "default:agy": {
                    "authState": "ready",
                    "lastCheckedAt": "2026-12-21T04:00:00Z"
                },
                "legacy:agy": {
                    "authState": "needs_login",
                    "lastCheckedAt": "not-a-timestamp"
                }
            }),
            "auth_failed",
            false,
        ),
    ] {
        fs::write(
            &probes_path,
            serde_json::to_string(&probes_json).expect("serialize probes"),
        )
        .expect("write probes");
        let (st, limits) = http_req(port, Method::GET, "/api/usage/limits", None).await;
        assert_eq!(st, StatusCode::OK);
        let agy = find_entry(&limits, "default:agy");
        assert_eq!(agy["state"], "unknown");
        assert_eq!(agy["unavailableReason"], expected_reason);
        assert_eq!(agy["manualRefreshAllowed"], expected_manual_refresh);
        let claude = find_entry(&limits, "default:claude");
        assert!(claude["unavailableReason"].is_null());
        assert_eq!(claude["manualRefreshAllowed"], false);
    }

    fs::write(
        &probes_path,
        serde_json::to_string(&json!({
            "legacy:agy": {
                "authState": "needs_login",
                "lastCheckedAt": "2026-12-21T00:00:00Z"
            },
            "default:agy": {
                "authState": "ready",
                "lastCheckedAt": "2026-12-21T01:00:00Z"
            }
        }))
        .expect("serialize restart probes"),
    )
    .expect("write restart probes");

    server.shutdown().await;

    let restarted = af_desk_server::server::spawn_server_isolated(
        test_config(data.clone(), lock_after_restart),
        home,
        bin,
    )
    .await
    .expect("restarted isolated server");
    restarted.set_test_setup_probe_env(Some(env), None);
    let restart_port = restarted.port();

    let (st_restart_setup, _) =
        http_req(restart_port, Method::GET, "/api/setup/status", None).await;
    assert_eq!(st_restart_setup, StatusCode::OK);
    let (st_restart_limits, restart_limits) =
        http_req(restart_port, Method::GET, "/api/usage/limits", None).await;
    assert_eq!(st_restart_limits, StatusCode::OK);
    let agy_after_restart = find_entry(&restart_limits, "default:agy");
    assert_eq!(agy_after_restart["state"], "unknown");
    assert_eq!(agy_after_restart["unavailableReason"], "manual_only");
    assert_eq!(agy_after_restart["manualRefreshAllowed"], true);
    let claude_after_restart = find_entry(&restart_limits, "default:claude");
    assert!(claude_after_restart["unavailableReason"].is_null());
    assert_eq!(claude_after_restart["manualRefreshAllowed"], false);
    assert!(!agy_calls.exists());

    restarted.shutdown().await;
    fs::remove_dir_all(root).expect("cleanup");
}
