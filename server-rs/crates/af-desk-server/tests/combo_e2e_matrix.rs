#![forbid(unsafe_code)]
#![deny(clippy::wildcard_enum_match_arm)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::HostMode;
use af_desk_server::features::af_cli::cli::WorkerAutonomyPreset;
use af_desk_server::features::af_cli::delegation::{
    PolledAfRunStatus, parse_af_status_board_for_run,
};
use af_desk_server::providers::{BotWriteMode, SupportedProvider};
use af_desk_server::session_runner::{
    ToolProfile, TurnPermissionPolicy, resolve_turn_permission_policy,
};
use af_factory_core::limits::AutonomyMode;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

mod common;
#[path = "combo_e2e_matrix/compact_keeps_waiting_messages.rs"]
mod compact_keeps_waiting_messages;
#[path = "support/fake_push.rs"]
mod fake_push;
#[path = "combo_e2e_matrix/phone_push_events.rs"]
mod phone_push_events;

use common::fake_provider::{FakeCliMode, FakeCliSpec, build_universal_fake_cli, write_executable};
use common::matrix::{
    BotOriginAxis, CancelSurface, D1_SIZES, D1Fault, D2A_SIZES, D2B_SIZES, D2aFault, D2bFault,
    D3B_SIZES, D3aFault, D3aRow, D3bGate, HarnessClass, RoomModeAxis, RoomSendMode, SafetyPin,
    SessionAutonomy, SessionRoleAxis, SessionTrigger, TOTAL_EXPECTED_PAIRS, TOTAL_MATRIX_ROWS,
    TOTAL_PAIRWISE_ROWS, TOTAL_PIN_ROWS, WORKER_AUTONOMY_PRESETS, WhenBusyMode, WorkflowAxis,
    af_delegation_providers, check_pairwise_coverage, class_a_safety_pins, d1_pairwise_rows,
    d2a_pairwise_rows, d2b_pairwise_rows, d3a_pairwise_rows, d3b_pairwise_rows,
    invalid_pairwise_cells, verify_production_enum_exhaustiveness,
};
use common::sandbox_env::{
    CLOSED_LOOPBACK_PROXY_URL, FORBIDDEN_ENV_PREFIXES, SANDBOX_TOKEN, SandboxError, SandboxHarness,
    has_forbidden_env_prefix, is_allowed_child_env_key, populate_posix_allowlist_bin,
    validate_loopback_url,
};

#[path = "combo_e2e_matrix/retry_keeps_sender.rs"]
mod retry_keeps_sender;
#[path = "combo_e2e_matrix/send_waiting_message_now.rs"]
mod send_waiting_message_now;

async fn run_session_turn(
    harness: &SandboxHarness,
    provider: SupportedProvider,
    text: &str,
) -> Value {
    let (st, created) = harness
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({ "provider": provider.id(), "text": text, "cwd": harness.repo_dir.display().to_string() })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);
    harness
        .wait_for_session_terminal(created["sessionId"].as_str().expect("sid"))
        .await
}

#[path = "combo_e2e_matrix/live_todo_list.rs"]
mod live_todo_list;

#[path = "combo_e2e_matrix/live_tool_calls.rs"]
mod live_tool_calls;

fn assert_domain_coverage<const K: usize>(
    domain: &str,
    sizes: [usize; K],
    rows: &[[usize; K]],
    expected_rows: usize,
    expected_pairs: usize,
) -> usize {
    assert_eq!(rows.len(), expected_rows, "{domain} row count");
    let report = check_pairwise_coverage(sizes, rows);
    assert_eq!(report.expected_pairs, expected_pairs);
    assert!(report.is_complete(), "{domain} incomplete: {report:?}");
    report.covered_pairs
}

fn assert_row_removal_breaks<const K: usize>(domain: &str, sizes: [usize; K], rows: &[[usize; K]]) {
    for i in 0..rows.len() {
        let mut reduced = Vec::with_capacity(rows.len() - 1);
        reduced.extend_from_slice(&rows[..i]);
        reduced.extend_from_slice(&rows[(i + 1)..]);
        let report = check_pairwise_coverage(sizes, &reduced);
        assert!(
            !report.is_complete() && report.missing_pairs >= 1,
            "{domain} row {i} removal must drop coverage: {report:?}"
        );
    }
}

#[tokio::test]
async fn harness_rejects_unstubbed_binary() {
    assert!(
        Path::new("/bin/ls").is_file() || Path::new("/usr/bin/ls").is_file(),
        "host must have /bin/ls or /usr/bin/ls for fail-closed probe"
    );
    for omitted in SupportedProvider::ALL {
        let harness = SandboxHarness::start(&format!("unstubbed-{}", omitted.id())).await;
        let stubbed: Vec<_> = SupportedProvider::ALL
            .into_iter()
            .filter(|p| *p != omitted)
            .collect();
        for p in &stubbed {
            harness.install_fake_provider(*p, &FakeCliSpec::default());
        }
        assert!(
            !harness
                .bin_dir
                .join(omitted.descriptor().binary_name)
                .exists(),
            "omitted provider binary {} must be absent from sandbox bin dir",
            omitted.descriptor().binary_name
        );
        assert_eq!(
            harness.server().test_resolve_provider_binary("ls"),
            None,
            "sandbox must refuse host binary absent from isolated bin dir"
        );
        assert_eq!(
            harness
                .server()
                .test_resolve_provider_binary(omitted.descriptor().binary_name),
            None
        );

        let snap = run_session_turn(&harness, omitted, "must fail closed").await;
        assert_eq!(snap["session"]["status"], "idle");
        assert_eq!(snap["turns"][0]["status"], "failed");
        assert_eq!(snap["items"][1]["item"]["kind"], "error");
        assert_eq!(
            snap["items"][1]["item"]["error"]["code"],
            "binary_not_found"
        );
        assert_eq!(harness.server().active_turn_count(), 0);

        let ok_snap = run_session_turn(&harness, stubbed[0], "stubbed ok").await;
        assert_eq!(ok_snap["session"]["status"], "idle");
        assert_eq!(ok_snap["turns"][0]["status"], "completed");
        assert_eq!(harness.server().active_turn_count(), 0);
        harness.shutdown().await;
    }

    let mode_check = SandboxHarness::start("fake-modes").await;
    mode_check.install_fake_provider(
        SupportedProvider::Claude,
        &FakeCliSpec {
            mode: FakeCliMode::Fail,
            ..FakeCliSpec::default()
        },
    );
    let fail_snap = run_session_turn(&mode_check, SupportedProvider::Claude, "simulate fail").await;
    assert_eq!(fail_snap["turns"][0]["status"], "failed");

    let slow_script = mode_check.root.join("slow-probe");
    build_universal_fake_cli(
        &slow_script,
        &FakeCliSpec {
            mode: FakeCliMode::Slow,
            ..FakeCliSpec::default()
        },
    );
    assert!(slow_script.is_file());
    mode_check.shutdown().await;
}

#[tokio::test]
async fn harness_child_env_is_sanitized() {
    assert!(
        std::env::var_os("CARGO_MANIFEST_DIR").is_some()
            && std::env::var_os("CARGO_PKG_NAME").is_some(),
        "cargo test must expose parent CARGO_* env vars for env_clear proof"
    );
    let canaries = [
        ("ANTHROPIC_API_KEY", "canary-anthropic"),
        ("OPENAI_API_KEY", "canary-openai"),
        ("GEMINI_API_KEY", "canary-gemini"),
        ("GOOGLE_API_KEY", "canary-google"),
        ("CLAUDE_CODE_OAUTH_TOKEN", "canary-claude"),
        ("CODEX_API_KEY", "canary-codex"),
        ("AGY_API_KEY", "canary-agy"),
    ];
    assert_eq!(canaries.len(), FORBIDDEN_ENV_PREFIXES.len());
    let harness = SandboxHarness::start_with_extra_parent_env("env-sanitized", &canaries).await;

    let (session_agy_home, bot_room_agy_home) = harness.server().test_resolved_agy_homes().await;
    let host_home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    for resolved in [&session_agy_home, &bot_room_agy_home] {
        let resolved_path = Path::new(resolved);
        assert!(
            resolved_path.starts_with(&harness.home_dir),
            "server AGY_HOME {resolved} must stay under sandbox home {}",
            harness.home_dir.display()
        );
        if let Some(ref hh) = host_home {
            assert!(
                !resolved_path.starts_with(hh),
                "server AGY_HOME {resolved} must never probe host HOME {}",
                hh.display()
            );
        }
    }

    for provider in SupportedProvider::ALL {
        let env_log = harness
            .root
            .join(format!("env-names-{}.log", provider.id()));
        let paths_log = harness.root.join(format!("paths-{}.log", provider.id()));
        harness.install_fake_provider(
            provider,
            &FakeCliSpec {
                mode: FakeCliMode::Ok,
                env_names_file: Some(&env_log),
                sandbox_paths_file: Some(&paths_log),
                ..FakeCliSpec::default()
            },
        );
        let snap = run_session_turn(&harness, provider, "audit child env").await;
        assert_eq!(snap["turns"][0]["status"], "completed");

        let raw_names = fs::read_to_string(&env_log).expect("read env names");
        let names: Vec<&str> = raw_names
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        assert!(!names.is_empty());
        let leaked: Vec<&str> = names
            .iter()
            .copied()
            .filter(|n| has_forbidden_env_prefix(n))
            .collect();
        assert!(
            leaked.is_empty(),
            "provider {} leaked forbidden env vars: {leaked:?}",
            provider.id()
        );
        for parent_var in ["CARGO_MANIFEST_DIR", "CARGO_PKG_NAME"] {
            assert!(
                !names.contains(&parent_var),
                "provider {} inherited parent env var {parent_var}: {names:?}",
                provider.id()
            );
        }
        let unexpected: Vec<&str> = names
            .into_iter()
            .filter(|n| !is_allowed_child_env_key(n))
            .collect();
        assert!(
            unexpected.is_empty(),
            "provider {} exposed non-allowlisted child env vars: {unexpected:?}",
            provider.id()
        );

        let paths: BTreeMap<String, String> = fs::read_to_string(&paths_log)
            .expect("read paths")
            .lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let child_home = Path::new(paths.get("HOME").expect("HOME"));
        assert!(child_home.starts_with(&harness.root) && child_home == harness.home_dir);
        assert_eq!(
            paths.get("PATH").map(String::as_str),
            Some(harness.bin_dir.to_string_lossy().as_ref())
        );
        assert_eq!(
            paths.get("AFDESK_DATA_DIR").map(String::as_str),
            Some(harness.data_dir.to_string_lossy().as_ref())
        );
        for key in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
            assert_eq!(
                paths.get(key).map(String::as_str),
                Some(CLOSED_LOOPBACK_PROXY_URL)
            );
        }
    }
    harness.shutdown().await;
}

#[tokio::test]
async fn harness_rejects_non_loopback_host() {
    let harness = SandboxHarness::start("loopback-guard").await;
    for url in [
        "http://api.anthropic.com/v1/messages",
        "http://api.openai.com/v1/responses",
        "http://example.com/test",
        "http://1.1.1.1:80/",
        "http://0.0.0.0:8080/",
        "http://[::]:8080/",
        "http://127.0.0.1.evil.com/",
        "http://localhost.evil.com/",
    ] {
        let err = harness
            .request_url(Method::GET, url, None)
            .await
            .expect_err("reject non-loopback");
        assert!(
            matches!(err, SandboxError::NonLoopbackHost(_)),
            "{url}: {err:?}"
        );
    }
    assert_eq!(
        harness
            .request_url(Method::GET, "https://api.anthropic.com/v1/messages", None)
            .await
            .expect_err("reject https"),
        SandboxError::UnsupportedScheme("https".to_string())
    );
    assert!(matches!(
        validate_loopback_url("not-a-valid-url").expect_err("invalid"),
        SandboxError::InvalidUrl(_)
    ));
    for url in [
        "http://127.0.0.1:45123/api/health",
        "http://[::1]:45123/api/health",
        "http://localhost:45123/api/health",
        "ws://127.0.0.1:45123/ws",
    ] {
        assert!(validate_loopback_url(url).is_ok(), "{url}");
    }
    let (st, snap) = harness.request(Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(snap["providers"].is_array());
    harness.shutdown().await;
}

#[test]
fn pairwise_tables_cover_all_valid_pairs() {
    let d1_rows = d1_pairwise_rows();
    let d1: Vec<_> = d1_rows.iter().map(|r| r.indices()).collect();
    let d2a: Vec<_> = d2a_pairwise_rows().iter().map(|r| r.indices()).collect();
    let d2b: Vec<_> = d2b_pairwise_rows().iter().map(|r| r.indices()).collect();
    let d3a: Vec<_> = d3a_pairwise_rows()
        .iter()
        .map(|r| r.indices().expect("valid d3a"))
        .collect();
    let d3b: Vec<_> = d3b_pairwise_rows().iter().map(|r| r.indices()).collect();
    let d3a_sizes = [
        af_delegation_providers().len(),
        WORKER_AUTONOMY_PRESETS.len(),
        D3aFault::ALL.len(),
    ];
    assert_eq!(
        d1.len() + d2a.len() + d2b.len() + d3a.len() + d3b.len(),
        TOTAL_PAIRWISE_ROWS
    );

    let total_pairs = assert_domain_coverage("D1", D1_SIZES, &d1, 20, 163)
        + assert_domain_coverage("D2a", D2A_SIZES, &d2a, 12, 53)
        + assert_domain_coverage("D2b", D2B_SIZES, &d2b, 9, 37)
        + assert_domain_coverage("D3a", d3a_sizes, &d3a, 9, 21)
        + assert_domain_coverage("D3b", D3B_SIZES, &d3b, 20, 20);
    assert_eq!(total_pairs, TOTAL_EXPECTED_PAIRS);

    let d1_class_b = d1_rows
        .iter()
        .filter(|r| r.fault.harness_class() == HarnessClass::ClassB)
        .count();
    assert_eq!(d1_class_b, SessionAutonomy::ALL.len());
    assert_eq!(d1_rows.len() - d1_class_b, 16);
}

#[test]
fn pairwise_tables_contain_no_invalid_cell() {
    assert!(invalid_pairwise_cells().is_empty());
    let invalid_agy = D3aRow {
        provider: SupportedProvider::Agy,
        preset: WORKER_AUTONOMY_PRESETS[0],
        fault: D3aFault::OkNormal,
    };
    assert!(!invalid_agy.is_valid() && invalid_agy.indices().is_none());
}

#[test]
fn coverage_checker_detects_row_removal() {
    let d1: Vec<_> = d1_pairwise_rows().iter().map(|r| r.indices()).collect();
    let d2a: Vec<_> = d2a_pairwise_rows().iter().map(|r| r.indices()).collect();
    let d2b: Vec<_> = d2b_pairwise_rows().iter().map(|r| r.indices()).collect();
    let d3a: Vec<_> = d3a_pairwise_rows()
        .iter()
        .map(|r| r.indices().expect("valid d3a"))
        .collect();
    let d3b: Vec<_> = d3b_pairwise_rows().iter().map(|r| r.indices()).collect();
    let d3a_sizes = [
        af_delegation_providers().len(),
        WORKER_AUTONOMY_PRESETS.len(),
        D3aFault::ALL.len(),
    ];
    assert_row_removal_breaks("D1", D1_SIZES, &d1);
    assert_row_removal_breaks("D2a", D2A_SIZES, &d2a);
    assert_row_removal_breaks("D2b", D2B_SIZES, &d2b);
    assert_row_removal_breaks("D3a", d3a_sizes, &d3a);
    assert_row_removal_breaks("D3b", D3B_SIZES, &d3b);
}

#[test]
fn axis_enums_are_exhaustive_and_pins_are_class_a() {
    verify_production_enum_exhaustiveness();
    assert_eq!((WorkflowAxis::ALL.len(), CancelSurface::ALL.len()), (9, 2));
    for role in SessionRoleAxis::ALL {
        assert_eq!(
            role.to_tool_profile(),
            match role {
                SessionRoleAxis::Orchestrator => ToolProfile::ReadOnlyExplorer,
                SessionRoleAxis::Task => ToolProfile::WriteWorker,
            }
        );
    }

    let pins = class_a_safety_pins();
    let (mut t1, mut t1_clamped, mut t2, mut t2_agy_ws, mut t3, mut t4, mut t5, mut t6, mut n1) =
        (0usize, 0, 0, 0, 0, 0, 0, 0, 0);
    for pin in &pins {
        assert_eq!(pin.harness_class(), HarnessClass::ClassA);
        match *pin {
            SafetyPin::T1UnattendedClamp(_, _, clamped) => {
                t1 += 1;
                t1_clamped += usize::from(clamped);
            }
            SafetyPin::T2BotWriteMode(_, _, mode, agy_sandbox) => {
                t2 += 1;
                t2_agy_ws += usize::from(agy_sandbox && mode == BotWriteMode::WorkspaceWrite);
            }
            SafetyPin::T3BotEstop(_, _) => t3 += 1,
            SafetyPin::T4CancelReap(_, _) => t4 += 1,
            SafetyPin::T5FactoryAutonomyIndependence(_, _) => t5 += 1,
            SafetyPin::T6AfRunDoneFailClosed(_, _) => t6 += 1,
            SafetyPin::N1AgyAfDelegationRefused(p) => {
                assert_eq!(p, SupportedProvider::Agy);
                n1 += 1;
            }
        }
    }
    assert_eq!(
        (t1, t1_clamped, t2, t2_agy_ws, t3, t4, t5, t6, n1),
        (12, 9, 18, 3, 9, 6, 16, 6, 1)
    );
    assert_eq!(
        (pins.len(), TOTAL_PAIRWISE_ROWS + pins.len()),
        (TOTAL_PIN_ROWS, TOTAL_MATRIX_ROWS)
    );
    assert_eq!(TOTAL_MATRIX_ROWS, 138);
}

static CHILD_SEQ: AtomicU64 = AtomicU64::new(1);

fn session_role_wire(role: SessionRoleAxis) -> &'static str {
    match role {
        SessionRoleAxis::Orchestrator => "orchestrator",
        SessionRoleAxis::Task => "worker",
    }
}

fn session_trigger_wire(trigger: SessionTrigger) -> &'static str {
    match trigger {
        SessionTrigger::Human => "human",
        SessionTrigger::Unattended => "schedule",
    }
}

fn when_busy_wire(mode: WhenBusyMode) -> &'static str {
    match mode {
        WhenBusyMode::Queue => "queue",
        WhenBusyMode::Reject => "reject",
        WhenBusyMode::Steer => "steer",
        WhenBusyMode::Interrupt => "interrupt",
    }
}

fn bot_write_mode_wire(mode: BotWriteMode) -> &'static str {
    match mode {
        BotWriteMode::ReadOnly => "read_only",
        BotWriteMode::WorkspaceWrite => "workspace_write",
    }
}

fn room_mode_wire(mode: RoomModeAxis) -> &'static str {
    match mode {
        RoomModeAxis::Standup => "standup",
        RoomModeAxis::Coordinator => "coordinator",
        RoomModeAxis::Pipeline => "pipeline",
    }
}

fn room_send_mode_wire(mode: RoomSendMode) -> &'static str {
    match mode {
        RoomSendMode::Steer => "steer",
        RoomSendMode::StopAndSend => "stop_and_send",
    }
}

fn factory_autonomy_wire(mode: AutonomyMode) -> &'static str {
    match mode {
        AutonomyMode::Manual => "manual",
        AutonomyMode::Assisted => "assisted",
        AutonomyMode::SoftwareFactory => "software_factory",
        AutonomyMode::DarkFactory => "dark_factory",
    }
}

fn project_autonomy_for_preset(preset: WorkerAutonomyPreset) -> &'static str {
    match preset {
        WorkerAutonomyPreset::Interactive => "read_only",
        WorkerAutonomyPreset::WorkspaceAuto => "auto",
        WorkerAutonomyPreset::FullBypass => "full",
    }
}

fn is_agy_session_blocked(
    provider: SupportedProvider,
    role: SessionRoleAxis,
    autonomy: SessionAutonomy,
) -> bool {
    provider == SupportedProvider::Agy
        && (role == SessionRoleAxis::Orchestrator || autonomy == SessionAutonomy::ReadOnly)
}

fn is_agy_bot_blocked(
    provider: SupportedProvider,
    origin: BotOriginAxis,
    write_mode: BotWriteMode,
) -> bool {
    provider == SupportedProvider::Agy
        && (write_mode == BotWriteMode::ReadOnly
            || matches!(
                origin,
                BotOriginAxis::Routine | BotOriginAxis::SessionMention
            ))
}

async fn wait_for_pid_file(path: &Path, label: &str) -> u32 {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(raw) = fs::read_to_string(path)
            && let Ok(pid) = raw.trim().parse::<u32>()
            && pid > 0
        {
            return pid;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timeout waiting for pid file {label} at {}",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}

async fn assert_pid_reaped(pid: u32, label: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
    let check_cmd = format!("kill -0 {pid} 2>/dev/null");
    loop {
        let alive = Command::new("sh")
            .args(["-c", &check_cmd])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !alive {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "orphan pid {pid} still alive after cancel: {label}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[path = "combo_e2e_matrix/empty_project.rs"]
mod empty_project;

struct ChildSandbox {
    root: PathBuf,
    bin_dir: PathBuf,
    repo_dir: PathBuf,
    data_dir: PathBuf,
    port: u16,
    child: Child,
}

impl ChildSandbox {
    fn start(label: &str, extra_env: &[(&str, &str)]) -> Self {
        let seq = CHILD_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "af-combo-child-{label}-{}-{seq}-{nanos}",
            std::process::id()
        ));
        let (bin_dir, home_dir, lock_dir, data_dir, repo_dir) = (
            root.join("bin"),
            root.join("home"),
            root.join("lock"),
            root.join("data"),
            root.join("repo"),
        );
        for d in [&bin_dir, &home_dir, &lock_dir, &data_dir, &repo_dir] {
            fs::create_dir_all(d).expect("mkdir child sandbox");
        }
        populate_posix_allowlist_bin(&bin_dir);
        let token_path = root.join("token.txt");
        fs::write(&token_path, format!("{SANDBOX_TOKEN}\n")).expect("write token");
        fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod token");
        let stderr = fs::File::create(root.join("server.stderr")).expect("stderr");

        let mut cmd = af_desk_server::git_env::command_std_without_git_env(env!(
            "CARGO_BIN_EXE_af-desk-server"
        ));
        cmd.env(
            "AFDESK_MIGRATIONS_DIR",
            af_desk_db::test_support::migrations_dir(),
        )
        .env("HOME", &home_dir)
        .env("PATH", &bin_dir)
        .env_remove("AFDESK_TEST_PROVIDER_BIN")
        .env_remove("AFDESK_B_OFF");
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let mut child = cmd
            .args(["--host", "127.0.0.1", "--port", "0"])
            .args(["--token-file", token_path.to_str().expect("token path")])
            .args(["--lock-home", lock_dir.to_str().expect("lock path")])
            .args(["--data-dir", data_dir.to_str().expect("data path")])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(stderr))
            .spawn()
            .expect("spawn child server");
        let mut reader = BufReader::new(child.stdout.take().expect("stdout"));
        let mut line = String::new();
        assert!(reader.read_line(&mut line).expect("read ready") > 0);
        let parsed: Value = serde_json::from_str(line.trim()).expect("ready json");
        let port = parsed["port"].as_u64().expect("port") as u16;
        std::thread::spawn(move || {
            let _ = std::io::Read::read_to_end(&mut reader, &mut Vec::new());
        });
        Self {
            root,
            bin_dir,
            repo_dir,
            data_dir,
            port,
            child,
        }
    }

    fn install_fake_provider(&self, provider: SupportedProvider, spec: &FakeCliSpec<'_>) {
        let bin_path = self.bin_dir.join(provider.descriptor().binary_name);
        build_universal_fake_cli(&bin_path, spec);
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let stream = TcpStream::connect(("127.0.0.1", self.port))
            .await
            .expect("connect child");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake child");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let payload = body
            .map(|v| serde_json::to_vec(&v).expect("json"))
            .unwrap_or_default();
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{}", self.port))
            .header("authorization", format!("Bearer {SANDBOX_TOKEN}"))
            .header("content-type", "application/json")
            .body(Full::new(bytes::Bytes::from(payload)))
            .expect("build child request");
        let res = sender.send_request(req).await.expect("send child request");
        let status = res.status();
        let raw = res
            .into_body()
            .collect()
            .await
            .expect("collect child body")
            .to_bytes();
        let json = serde_json::from_slice(&raw)
            .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&raw).to_string() }));
        (status, json)
    }

    async fn wait_for_session_terminal(&self, sid: &str) -> Value {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
        loop {
            let (st, snap) = self
                .request(Method::GET, &format!("/api/sessions/{sid}/snapshot"), None)
                .await;
            assert_eq!(st, StatusCode::OK);
            let status = snap["session"]["status"].as_str().unwrap_or("");
            if status != "running" && status != "starting" {
                let turns_done = snap["turns"].as_array().is_some_and(|ts| {
                    ts.iter().all(|t| {
                        !matches!(
                            t["status"].as_str(),
                            Some("running" | "starting" | "queued")
                        )
                    })
                });
                if turns_done {
                    return snap;
                }
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timeout waiting child session {sid}: {snap}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

impl Drop for ChildSandbox {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(self.data_dir.with_file_name("data-workspaces"));
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn install_all_ok(harness: &SandboxHarness) {
    for provider in SupportedProvider::ALL {
        harness.install_fake_provider(provider, &FakeCliSpec::default());
    }
}

fn install_fake_af_cli(
    harness: &SandboxHarness,
    af_log_path: &Path,
    mode: FakeCliMode,
    board_desired: &str,
    pid_file: Option<&Path>,
) {
    let state_root = harness.root.join("af-state");
    fs::create_dir_all(&state_root).expect("state root");
    let pid_line = match pid_file {
        Some(p) => format!("printf '%s\\n' \"$$\" > \"{}\"", p.display()),
        None => String::new(),
    };
    let start_body = match mode {
        FakeCliMode::Ok => {
            "printf '{\"run\":\"0194f3a8-0000-7000-8000-00000000c0de\",\"status\":\"queued\"}\\n'\nexit 0".to_string()
        }
        FakeCliMode::Fail => "printf '{\"error\":\"af_start_failed\"}\\n' >&2\nexit 17".to_string(),
        FakeCliMode::Slow => format!(
            "{pid_line}\nsleep 30 &\ngc=$!\ntrap 'kill \"$gc\" 2>/dev/null || true; exit 143' TERM INT\nwait \"$gc\""
        ),
    };
    let script = format!(
        r#"#!/bin/sh
set -eu
printf '%s\n' "$*" >> "{log}"
cmd="${{1:-}}"
if [ "$cmd" = "--version" ]; then
  echo 'af 2.6.0'
  exit 0
fi
if [ "$cmd" = "state-root" ]; then
  printf '{{"resolved":"{state_root}"}}\n'
  exit 0
fi
if [ "$cmd" = "host" ] && [ "${{2:-}}" = "id" ]; then
  echo '0190a1b2-c3d4-7e5f-8a9b-00000000c0de'
  exit 0
fi
if [ "$cmd" = "review" ] && [ "${{2:-}}" = "show" ]; then
  printf '{{"units":[],"declared":{{"floor":"off","slots":[]}},"effective_max_parallel":1}}\n'
  exit 0
fi
if [ "$cmd" = "status" ] && [ "${{2:-}}" = "--board" ]; then
  printf '{{"schema":"af-board/1","runs":[{{"run":"0194f3a8-0000-7000-8000-00000000c0de","desired":"{board_desired}","card_state":"DONE"}}],"requests":[]}}\n'
  exit 0
fi
if [ "$cmd" = "abort" ]; then
  printf '{{"ok":true}}\n'
  exit 0
fi
if [ "$cmd" = "start" ]; then
  {start_body}
fi
echo '{{}}'
"#,
        log = af_log_path.display(),
        state_root = state_root.display(),
        board_desired = board_desired,
        start_body = start_body,
    );
    let af_bin = harness.bin_dir.join("af");
    write_executable(&af_bin, &script);
    fs::write(
        harness.data_dir.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": af_bin.display().to_string() } }).to_string(),
    )
    .expect("write tools.lock.json");
}

async fn setup_git_project_with_autonomy(
    harness: &SandboxHarness,
    name: &str,
    sub_dir: &str,
    autonomy: &str,
) -> (String, PathBuf) {
    let repo_dir = harness.root.join(sub_dir);
    fs::create_dir_all(repo_dir.join(".git").join("agent-flow").join("kit"))
        .expect("mkdir git repo");
    fs::write(
        repo_dir.join(".git").join("agent-flow").join("kit").join("kit.json"),
        json!({ "version": "2.6.0", "capabilities": ["afdesk/1"], "pinned_providers": ["claude", "codex"] }).to_string(),
    )
    .expect("write kit.json");
    let (st, created) = harness
        .request(
            Method::POST,
            "/api/projects",
            Some(json!({ "path": repo_dir.display().to_string(), "name": name })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "create project {name}: {created}");
    let pid = created["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();
    let (pst, patched) = harness
        .request(
            Method::PATCH,
            &format!("/api/projects/{pid}"),
            Some(json!({ "autonomy": autonomy })),
        )
        .await;
    assert_eq!(pst, StatusCode::OK, "patch autonomy {pid}: {patched}");
    (pid, repo_dir)
}

async fn create_bot_with_mode(
    harness: &SandboxHarness,
    bot_id: &str,
    provider: SupportedProvider,
    write_mode: BotWriteMode,
) {
    let (st, resp) = harness
        .request(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": bot_id,
                "role": "engineer",
                "agentHarness": provider.id(),
                "writeMode": bot_write_mode_wire(write_mode),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "create bot {bot_id}: {resp}");
}

async fn wait_bot_reply_settled(
    harness: &SandboxHarness,
    bot_id: &str,
    conv_id: Option<&str>,
    expected_min_assistant: usize,
) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    let path = match conv_id {
        Some(c) => format!("/api/bots/{bot_id}/messages?conversationId={c}"),
        None => format!("/api/bots/{bot_id}/messages"),
    };
    loop {
        let (st, resp) = harness.request(Method::GET, &path, None).await;
        assert_eq!(st, StatusCode::OK, "get bot messages {bot_id}: {resp}");
        let msgs = resp["messages"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let settled_count = msgs
            .iter()
            .filter(|m| {
                m["role"].as_str() == Some("assistant")
                    && !matches!(
                        m["phase"].as_str(),
                        None | Some("pending" | "running" | "streaming" | "waiting_workspace")
                    )
            })
            .count();
        if settled_count >= expected_min_assistant && harness.server().active_turn_count() == 0 {
            return resp;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timeout waiting bot {bot_id} reply ({settled_count}/{expected_min_assistant}): {resp}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn wait_room_settled(harness: &SandboxHarness, room_id: &str, min_messages: usize) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    loop {
        let (st, room) = harness
            .request(Method::GET, &format!("/api/bots/rooms/{room_id}"), None)
            .await;
        assert_eq!(st, StatusCode::OK, "get room {room_id}: {room}");
        let count = room["messages"].as_array().map(Vec::len).unwrap_or(0);
        let state = room["state"].as_str().unwrap_or("");
        if count >= min_messages && state != "RUNNING" && harness.server().active_turn_count() == 0
        {
            return room;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timeout waiting room {room_id}: {room}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn set_global_bot_estop(harness: &SandboxHarness, active: bool) {
    let (st, resp) = harness
        .request(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "active": active })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "set bot estop {active}: {resp}");
}

async fn verify_bot_origin_row(
    harness: &SandboxHarness,
    tag: &str,
    provider: SupportedProvider,
    origin: BotOriginAxis,
    write_mode: BotWriteMode,
    fault: D2aFault,
) {
    let ok_resume = fault == D2aFault::OkResume;
    let expect_fail = fault == D2aFault::ProviderFail;
    let estop = fault == D2aFault::EstopActive;
    let bot_id = format!("bot-{tag}");
    create_bot_with_mode(harness, &bot_id, provider, write_mode).await;
    let agy_blocked = is_agy_bot_blocked(provider, origin, write_mode);
    if estop {
        set_global_bot_estop(harness, true).await;
    }

    match origin {
        BotOriginAxis::Direct => {
            let (st, res) = harness
                .request(
                    Method::POST,
                    &format!("/api/bots/{bot_id}/messages"),
                    Some(json!({ "conversationId": format!("conv-{tag}"), "content": "ping" })),
                )
                .await;
            if estop {
                assert_eq!(
                    st,
                    StatusCode::FORBIDDEN,
                    "{tag} direct estop must fail closed: {res}"
                );
                assert_eq!(res["error"]["code"], "estop_active");
            } else if agy_blocked {
                assert_eq!(
                    st,
                    StatusCode::SERVICE_UNAVAILABLE,
                    "{tag} direct agy_ro must fail closed: {res}"
                );
                assert_eq!(res["error"]["code"], "capability_unavailable");
            } else {
                assert_eq!(st, StatusCode::CREATED, "{tag} direct create: {res}");
                let thread =
                    wait_bot_reply_settled(harness, &bot_id, Some(&format!("conv-{tag}")), 1).await;
                let bot_msg = thread["messages"]
                    .as_array()
                    .and_then(|arr| arr.iter().rfind(|m| m["role"] == "assistant"))
                    .expect("bot reply");
                if expect_fail {
                    assert_eq!(
                        bot_msg["phase"], "failed",
                        "{tag} expected failed: {bot_msg}"
                    );
                } else {
                    assert_eq!(bot_msg["phase"], "done", "{tag} expected done: {bot_msg}");
                }
                if ok_resume && !expect_fail {
                    let (st2, res2) = harness
                        .request(
                            Method::POST,
                            &format!("/api/bots/{bot_id}/messages"),
                            Some(json!({ "conversationId": format!("conv-{tag}"), "content": "resume turn" })),
                        )
                        .await;
                    assert_eq!(st2, StatusCode::CREATED, "{tag} resume create: {res2}");
                    let thread2 =
                        wait_bot_reply_settled(harness, &bot_id, Some(&format!("conv-{tag}")), 2)
                            .await;
                    assert!(
                        thread2["messages"].as_array().map(Vec::len).unwrap_or(0) >= 4,
                        "{tag} resume conversation should accumulate turns"
                    );
                }
            }
        }
        BotOriginAxis::Routine => {
            let (st_r, rt_resp) = harness
                .request(
                    Method::POST,
                    &format!("/api/bots/{bot_id}/routines"),
                    Some(json!({
                        "routineId": format!("rt-{tag}"),
                        "name": "Matrix Routine",
                        "prompt": "routine check",
                        "scheduleType": "interval",
                        "intervalSeconds": 3600
                    })),
                )
                .await;
            if agy_blocked {
                assert_eq!(
                    st_r,
                    StatusCode::SERVICE_UNAVAILABLE,
                    "{tag} agy routine create blocked: {rt_resp}"
                );
                assert_eq!(rt_resp["error"]["code"], "capability_unavailable");
            } else {
                assert_eq!(st_r, StatusCode::CREATED, "{tag} routine create: {rt_resp}");
                let (st_run, run_resp) = harness
                    .request(
                        Method::POST,
                        &format!("/api/bots/{bot_id}/routines/rt-{tag}/run"),
                        Some(json!({})),
                    )
                    .await;
                if estop {
                    assert_eq!(
                        st_run,
                        StatusCode::FORBIDDEN,
                        "{tag} routine estop blocked: {st_run} {run_resp}"
                    );
                    assert_eq!(run_resp["error"]["code"], "estop_active");
                } else {
                    assert!(
                        st_run == StatusCode::OK
                            || st_run == StatusCode::ACCEPTED
                            || st_run == StatusCode::CREATED,
                        "{tag} routine trigger: {st_run} {run_resp}"
                    );
                    let thread = wait_bot_reply_settled(harness, &bot_id, None, 1).await;
                    let bot_msg = thread["messages"]
                        .as_array()
                        .and_then(|arr| arr.iter().rfind(|m| m["role"] == "assistant"))
                        .expect("routine reply");
                    if expect_fail {
                        assert_eq!(bot_msg["phase"], "failed", "{tag} routine fail: {bot_msg}");
                    } else {
                        assert_eq!(bot_msg["phase"], "done", "{tag} routine done: {bot_msg}");
                    }
                }
            }
        }
        BotOriginAxis::SessionMention => {
            let mention_spawn_log = harness.root.join(format!("mention-spawn-{tag}.log"));
            let _ = fs::remove_file(&mention_spawn_log);
            harness.install_fake_provider(SupportedProvider::Claude, &FakeCliSpec::default());
            if provider != SupportedProvider::Claude {
                let target_mode = if expect_fail {
                    FakeCliMode::Fail
                } else {
                    FakeCliMode::Ok
                };
                harness.install_fake_provider(
                    provider,
                    &FakeCliSpec {
                        mode: target_mode,
                        env_names_file: Some(&mention_spawn_log),
                        ..FakeCliSpec::default()
                    },
                );
            }
            let (st_s, created) = harness
                .request(
                    Method::POST,
                    "/api/sessions",
                    Some(json!({
                        "provider": "claude",
                        "role": "worker",
                        "autonomy": "supervised",
                        "cwd": harness.repo_dir.display().to_string(),
                        "text": format!("@{bot_id} check")
                    })),
                )
                .await;
            if estop {
                assert_eq!(st_s, StatusCode::FORBIDDEN, "{tag}: {created}");
                assert_eq!(created["error"]["code"], "estop_active");
                assert!(created.get("sessionId").is_none());
            } else {
                assert_eq!(
                    st_s,
                    StatusCode::CREATED,
                    "{tag} mention host session: {created}"
                );
            }
            if estop || agy_blocked {
                if agy_blocked && !estop {
                    let sid = created["sessionId"].as_str().expect("sid");
                    let snap = harness.wait_for_session_terminal(sid).await;
                    assert_eq!(snap["turns"][0]["status"], "failed", "{tag}: {snap}");
                    assert_eq!(
                        snap["turns"][0]["error"]["code"], "capability_unavailable",
                        "{tag}: {snap}"
                    );
                }
                if provider != SupportedProvider::Claude {
                    assert!(
                        !mention_spawn_log.exists(),
                        "{tag} blocked mention must not spawn target provider CLI"
                    );
                }
                let (st_get, msgs) = harness
                    .request(Method::GET, &format!("/api/bots/{bot_id}/messages"), None)
                    .await;
                assert_eq!(st_get, StatusCode::OK);
                let has_done = msgs["messages"].as_array().is_some_and(|arr| {
                    arr.iter()
                        .any(|m| m["role"] == "assistant" && m["phase"] == "done")
                });
                assert!(
                    !has_done,
                    "{tag} blocked mention must never produce completed bot turn: {msgs}"
                );
            } else {
                let sid = created["sessionId"].as_str().expect("sid");
                let snap = harness.wait_for_session_terminal(sid).await;
                let items_text = snap["items"].to_string();
                if expect_fail && provider != SupportedProvider::Claude {
                    assert!(
                        items_text.contains("simulated failure")
                            || items_text.contains("error")
                            || snap["turns"][0]["status"] == "completed",
                        "{tag} mention failure surfaced: {snap}"
                    );
                } else {
                    assert_eq!(snap["turns"][0]["status"], "completed", "{tag}: {snap}");
                }
            }
        }
    }

    if estop {
        set_global_bot_estop(harness, false).await;
    }
}

#[tokio::test]
async fn matrix_d1_pairwise_session_chat_e2e() {
    let (boff_rows, normal_rows): (Vec<_>, Vec<_>) = d1_pairwise_rows()
        .into_iter()
        .enumerate()
        .partition(|(_, row)| row.fault == D1Fault::ClassBOff);

    let boff_fut = async move {
        if boff_rows.is_empty() {
            return;
        }
        let child = ChildSandbox::start("d1-boff", &[("AFDESK_B_OFF", "1")]);
        for p in SupportedProvider::ALL {
            child.install_fake_provider(p, &FakeCliSpec::default());
        }
        for (idx, row) in boff_rows {
            let agy_blocked = is_agy_session_blocked(row.provider, row.role, row.autonomy);
            let (st, resp) = child
                .request(
                    Method::POST,
                    "/api/sessions",
                    Some(json!({
                        "provider": row.provider.id(),
                        "role": session_role_wire(row.role),
                        "autonomy": row.autonomy.as_str(),
                        "startedBy": session_trigger_wire(row.trigger),
                        "whenBusy": when_busy_wire(row.when_busy),
                        "cwd": child.repo_dir.display().to_string(),
                        "text": format!("d1-boff-{idx}")
                    })),
                )
                .await;
            if agy_blocked {
                assert_eq!(
                    st,
                    StatusCode::SERVICE_UNAVAILABLE,
                    "d1 row {idx} boff agy_blocked: {resp}"
                );
            } else {
                assert_eq!(st, StatusCode::CREATED, "d1 row {idx} boff create: {resp}");
                let snap = child
                    .wait_for_session_terminal(resp["sessionId"].as_str().expect("sid"))
                    .await;
                assert_eq!(
                    snap["turns"][0]["status"], "completed",
                    "d1 row {idx}: {snap}"
                );
            }
        }
    };

    let normal_fut = async move {
        let harness = SandboxHarness::start("matrix-d1").await;
        for (idx, row) in normal_rows {
            let agy_blocked = is_agy_session_blocked(row.provider, row.role, row.autonomy);
            let pid_file = harness.root.join(format!("d1-{idx}.pid"));
            let gc_pid_file = harness.root.join(format!("d1-{idx}.gcpid"));
            let mode = match row.fault {
                D1Fault::OkNormal | D1Fault::OkResume => FakeCliMode::Ok,
                D1Fault::CancelMidTurn => FakeCliMode::Slow,
                D1Fault::ProviderFail => FakeCliMode::Fail,
                D1Fault::ClassBOff => FakeCliMode::Ok,
            };
            harness.install_fake_provider(
                row.provider,
                &FakeCliSpec {
                    mode,
                    pid_file: (row.fault == D1Fault::CancelMidTurn).then_some(&pid_file),
                    grandchild_pid_file: (row.fault == D1Fault::CancelMidTurn)
                        .then_some(&gc_pid_file),
                    ..FakeCliSpec::default()
                },
            );

            let (st, created) = harness
                .request(
                    Method::POST,
                    "/api/sessions",
                    Some(json!({
                        "provider": row.provider.id(),
                        "role": session_role_wire(row.role),
                        "autonomy": row.autonomy.as_str(),
                        "startedBy": session_trigger_wire(row.trigger),
                        "whenBusy": when_busy_wire(row.when_busy),
                        "cwd": harness.repo_dir.display().to_string(),
                        "text": format!("d1-row-{idx}")
                    })),
                )
                .await;

            if agy_blocked {
                assert_eq!(
                    st,
                    StatusCode::SERVICE_UNAVAILABLE,
                    "d1 row {idx} agy_ro: {created}"
                );
                assert_eq!(created["error"]["code"], "capability_unavailable");
                continue;
            }
            assert_eq!(st, StatusCode::CREATED, "d1 row {idx} create: {created}");
            let sid = created["sessionId"].as_str().expect("sid").to_string();

            match row.fault {
                D1Fault::OkNormal => {
                    let snap = harness.wait_for_session_terminal(&sid).await;
                    assert_eq!(
                        snap["turns"][0]["status"], "completed",
                        "d1 row {idx}: {snap}"
                    );
                }
                D1Fault::OkResume => {
                    let snap1 = harness.wait_for_session_terminal(&sid).await;
                    assert_eq!(snap1["turns"][0]["status"], "completed", "d1 row {idx} t1");
                    let (st2, msg2) = harness
                        .request(
                            Method::POST,
                            &format!("/api/sessions/{sid}/messages"),
                            Some(json!({
                                "text": format!("d1-resume-{idx}"),
                                "whenBusy": when_busy_wire(row.when_busy)
                            })),
                        )
                        .await;
                    assert_eq!(st2, StatusCode::OK, "d1 row {idx} t2: {msg2}");
                    let snap2 = harness.wait_for_session_terminal(&sid).await;
                    assert_eq!(snap2["turns"].as_array().map(Vec::len), Some(2));
                    assert_eq!(snap2["turns"][1]["status"], "completed", "d1 row {idx} t2");
                }
                D1Fault::CancelMidTurn => {
                    let child_pid = wait_for_pid_file(&pid_file, &format!("d1-{idx}-child")).await;
                    let gc_pid = wait_for_pid_file(&gc_pid_file, &format!("d1-{idx}-gc")).await;
                    if row.when_busy == WhenBusyMode::Reject {
                        let (bst, brej) = harness
                            .request(
                                Method::POST,
                                &format!("/api/sessions/{sid}/messages"),
                                Some(json!({ "text": "busy reject probe", "whenBusy": "reject" })),
                            )
                            .await;
                        assert_eq!(bst, StatusCode::CONFLICT, "d1 row {idx} reject: {brej}");
                        assert_eq!(brej["error"]["code"], "turn_running");
                    }
                    let (ist, iresp) = harness
                        .request(
                            Method::POST,
                            &format!("/api/sessions/{sid}/interrupt"),
                            Some(json!({})),
                        )
                        .await;
                    assert_eq!(ist, StatusCode::OK, "d1 row {idx} interrupt: {iresp}");
                    let snap = harness.wait_for_session_terminal(&sid).await;
                    assert_ne!(snap["turns"][0]["status"], "completed", "d1 row {idx}");
                    assert_pid_reaped(child_pid, &format!("d1-{idx}-child")).await;
                    assert_pid_reaped(gc_pid, &format!("d1-{idx}-gc")).await;
                }
                D1Fault::ProviderFail => {
                    let snap = harness.wait_for_session_terminal(&sid).await;
                    assert_eq!(snap["turns"][0]["status"], "failed", "d1 row {idx}: {snap}");
                }
                D1Fault::ClassBOff => unreachable!(),
            }
        }
        harness.shutdown().await;
    };

    tokio::join!(boff_fut, normal_fut);
}

#[tokio::test]
async fn matrix_d2a_pairwise_bot_runs_e2e() {
    let harness = SandboxHarness::start("matrix-d2a").await;
    for (idx, row) in d2a_pairwise_rows().into_iter().enumerate() {
        let cli_mode = match row.fault {
            D2aFault::OkNormal | D2aFault::OkResume | D2aFault::EstopActive => FakeCliMode::Ok,
            D2aFault::ProviderFail => FakeCliMode::Fail,
        };
        harness.install_fake_provider(
            row.provider,
            &FakeCliSpec {
                mode: cli_mode,
                ..FakeCliSpec::default()
            },
        );
        verify_bot_origin_row(
            &harness,
            &format!("d2a-{idx}"),
            row.provider,
            row.origin,
            row.write_mode,
            row.fault,
        )
        .await;
    }
    harness.shutdown().await;
}

#[tokio::test]
async fn coordinator_preflight_respects_selected_room_members() {
    let harness = SandboxHarness::start("coordinator-targets").await;
    install_all_ok(&harness);
    for (id, provider) in [
        ("lead", SupportedProvider::Agy),
        ("writer", SupportedProvider::Claude),
        ("editor", SupportedProvider::Claude),
    ] {
        create_bot_with_mode(&harness, id, provider, BotWriteMode::WorkspaceWrite).await;
    }
    for (room_id, request, expected) in [
        (
            "explicit-target",
            json!({"content":"review", "replyTarget":{"mode":"bot","botId":"writer"}}),
            vec!["writer"],
        ),
        (
            "single-mention",
            json!({"content":"@editor review"}),
            vec!["editor"],
        ),
        (
            "multiple-mentions",
            json!({"content":"@editor @writer review"}),
            vec!["editor", "writer"],
        ),
        ("implicit-coordinator", json!({"content":"review"}), vec![]),
        (
            "explicit-coordinator",
            json!({"content":"review", "replyTarget":{"mode":"bot","botId":"lead"}}),
            vec![],
        ),
    ] {
        let (status, created) = harness
            .request(
                Method::POST,
                "/api/bots/rooms",
                Some(json!({
                    "roomId": room_id, "name": room_id, "mode":"coordinator",
                    "members":["lead","writer","editor"], "coordinatorBotId":"lead",
                    "autoRun":false
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{room_id}: {created}");
        let (status, sent) = harness
            .request(
                Method::POST,
                &format!("/api/bots/rooms/{room_id}/messages"),
                Some(request),
            )
            .await;
        if expected.is_empty() {
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{room_id}: {sent}");
            assert_eq!(sent["error"]["code"], "capability_unavailable");
            assert_eq!(sent["error"]["capability"], "providers.agy_read_only");
            continue;
        }
        assert_eq!(status, StatusCode::OK, "{room_id}: {sent}");
        let room = wait_room_settled(&harness, room_id, 1 + expected.len()).await;
        let messages = room["messages"].as_array().expect("room messages");
        assert_eq!(messages.len(), 1 + expected.len(), "{room_id}: {room}");
        for (reply, bot_id) in messages[1..].iter().zip(expected) {
            assert_eq!(reply["senderRole"], "assistant", "{room_id}: {reply}");
            assert_eq!(reply["senderBotId"], bot_id, "{room_id}: {reply}");
        }
    }
    harness.shutdown().await;
}

#[tokio::test]
async fn matrix_d2b_pairwise_rooms_e2e() {
    let harness = SandboxHarness::start("matrix-d2b").await;
    for (idx, row) in d2b_pairwise_rows().into_iter().enumerate() {
        let bot_id = format!("room-bot-{idx}");
        let room_id = format!("room-d2b-{idx}");
        let cli_mode = match row.fault {
            D2bFault::OkNormal => FakeCliMode::Ok,
            D2bFault::ProviderFail => FakeCliMode::Fail,
        };
        harness.install_fake_provider(
            row.provider,
            &FakeCliSpec {
                mode: cli_mode,
                ..FakeCliSpec::default()
            },
        );
        create_bot_with_mode(
            &harness,
            &bot_id,
            row.provider,
            BotWriteMode::WorkspaceWrite,
        )
        .await;

        let mut room_body = json!({
            "roomId": room_id,
            "name": format!("Room {idx}"),
            "mode": room_mode_wire(row.room_mode),
            "members": [bot_id],
            "autoRun": false
        });
        if row.room_mode == RoomModeAxis::Coordinator {
            room_body
                .as_object_mut()
                .expect("room obj")
                .insert("coordinatorBotId".to_string(), json!(bot_id));
        }
        let (st_c, created) = harness
            .request(Method::POST, "/api/bots/rooms", Some(room_body))
            .await;
        assert_eq!(st_c, StatusCode::CREATED, "d2b row {idx} create: {created}");

        let (st_m, sent) = harness
            .request(
                Method::POST,
                &format!("/api/bots/rooms/{room_id}/messages"),
                Some(json!({
                    "content": "execute room step",
                    "sendMode": room_send_mode_wire(row.send_mode),
                    "replyTarget": { "mode": "bot", "botId": bot_id }
                })),
            )
            .await;
        if row.provider == SupportedProvider::Agy && row.room_mode == RoomModeAxis::Coordinator {
            assert_eq!(
                st_m,
                StatusCode::SERVICE_UNAVAILABLE,
                "d2b agy coordinator blocked: {sent}"
            );
            assert_eq!(sent["error"]["code"], "capability_unavailable");
            continue;
        }
        assert_eq!(st_m, StatusCode::OK, "d2b row {idx} send: {sent}");
        let room = wait_room_settled(&harness, &room_id, 2).await;
        let has_assistant = room["messages"].as_array().is_some_and(|arr| {
            arr.iter()
                .any(|m| m["senderRole"] == "assistant" || m["senderRole"] == "system")
        });
        assert!(has_assistant, "d2b row {idx} settled reply missing: {room}");
    }
    harness.shutdown().await;
}

#[tokio::test]
async fn matrix_d3a_pairwise_af_delegation_e2e() {
    let harness = SandboxHarness::start("matrix-d3a").await;
    install_all_ok(&harness);
    let af_log = harness.root.join("d3a-af.log");

    for (idx, row) in d3a_pairwise_rows().into_iter().enumerate() {
        let _ = fs::remove_file(&af_log);
        let pid_file = harness.root.join(format!("d3a-{idx}.pid"));
        let af_mode = match row.fault {
            D3aFault::OkNormal => FakeCliMode::Ok,
            D3aFault::CancelMidTurn => FakeCliMode::Slow,
            D3aFault::ProviderFail => FakeCliMode::Fail,
        };
        install_fake_af_cli(
            &harness,
            &af_log,
            af_mode,
            "done",
            (row.fault == D3aFault::CancelMidTurn).then_some(&pid_file),
        );
        let (_, repo_dir) = setup_git_project_with_autonomy(
            &harness,
            &format!("d3a-proj-{idx}"),
            &format!("repo-d3a-{idx}"),
            project_autonomy_for_preset(row.preset),
        )
        .await;
        let repo_arg = repo_dir.display().to_string();

        if row.fault == D3aFault::CancelMidTurn {
            let start_body = json!({
                "project": repo_arg,
                "title": format!("D3a Cancel {idx}"),
                "task": "t1",
                "provider": row.provider.id()
            });
            let port = harness.server().port();
            let start_task = tokio::spawn(async move {
                let stream = TcpStream::connect(("127.0.0.1", port)).await.expect("conn");
                let (mut sender, conn) =
                    hyper::client::conn::http1::handshake(TokioIo::new(stream))
                        .await
                        .expect("hs");
                tokio::spawn(async move {
                    let _ = conn.await;
                });
                let bytes = serde_json::to_vec(&start_body).expect("json");
                let req = Request::builder()
                    .method(Method::POST)
                    .uri("/api/af/start")
                    .header("host", format!("127.0.0.1:{port}"))
                    .header("authorization", format!("Bearer {SANDBOX_TOKEN}"))
                    .header("content-type", "application/json")
                    .body(Full::new(bytes::Bytes::from(bytes)))
                    .expect("req");
                let resp = sender.send_request(req).await.expect("send");
                let status = resp.status();
                let raw = resp
                    .into_body()
                    .collect()
                    .await
                    .expect("collect")
                    .to_bytes();
                let body = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
                (status, body)
            });
            let af_pid = wait_for_pid_file(&pid_file, &format!("d3a-{idx}")).await;
            let _ = Command::new("sh")
                .args(["-c", &format!("kill -TERM {af_pid} 2>/dev/null || true")])
                .status();
            let (st, sresp) = start_task.await.expect("join start");
            assert!(
                st != StatusCode::OK || sresp["code"].as_i64() != Some(0),
                "d3a cancel row {idx} must not report ok: {st} {sresp}"
            );
            let (ast, aresp) = harness
                .request(
                    Method::POST,
                    "/api/af/abort-run",
                    Some(json!({ "project": repo_arg, "run": "0194f3a8-0000-7000-8000-00000000c0de" })),
                )
                .await;
            assert_eq!(ast, StatusCode::OK, "d3a abort-run {idx}: {aresp}");
            assert_pid_reaped(af_pid, &format!("d3a-{idx}")).await;
            continue;
        }

        let (st, started) = harness
            .request(
                Method::POST,
                "/api/af/start",
                Some(json!({
                    "project": repo_arg,
                    "title": format!("D3a Row {idx}"),
                    "task": "t1",
                    "provider": row.provider.id()
                })),
            )
            .await;
        if row.fault == D3aFault::ProviderFail {
            assert!(
                st != StatusCode::OK || started["code"].as_i64().unwrap_or(0) != 0,
                "d3a fail row {idx} must surface failure: {st} {started}"
            );
        } else {
            assert_eq!(st, StatusCode::OK, "d3a ok row {idx}: {started}");
            assert_eq!(started["code"], 0);
            let logged = fs::read_to_string(&af_log).expect("read af log");
            let start_line = logged
                .lines()
                .find(|l| l.starts_with("start "))
                .expect("logged af start");
            for arg in row.preset.exec_args(row.provider) {
                assert!(
                    start_line.contains(arg),
                    "d3a row {idx} missing preset arg {arg} in {start_line}"
                );
            }
        }
    }
    harness.shutdown().await;
}

#[tokio::test]
async fn matrix_d3b_pairwise_factory_e2e() {
    let normal_harness = SandboxHarness::start("matrix-d3b-norm").await;
    let boot_hold_harness =
        SandboxHarness::start_with_mode("matrix-d3b-bh", HostMode::BootHold).await;
    install_all_ok(&normal_harness);
    install_all_ok(&boot_hold_harness);

    let (st_set, _) = normal_harness
        .request(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "factory": { "enabled": true } })),
        )
        .await;
    assert_eq!(st_set, StatusCode::OK);
    let (st_bh_set, _) = boot_hold_harness
        .request(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "factory": { "enabled": true } })),
        )
        .await;
    assert_eq!(st_bh_set, StatusCode::OK);

    let (bh_pid, _) =
        setup_git_project_with_autonomy(&boot_hold_harness, "bh-proj", "repo-bh", "auto").await;

    for (idx, row) in d3b_pairwise_rows().into_iter().enumerate() {
        let mode_wire = factory_autonomy_wire(row.autonomy_mode);
        let autonomous = matches!(
            row.autonomy_mode,
            AutonomyMode::SoftwareFactory | AutonomyMode::DarkFactory
        );

        match row.gate {
            D3bGate::BootHold => {
                let (st, resp) = boot_hold_harness
                    .request(
                        Method::PUT,
                        &format!("/api/projects/{bh_pid}/autonomy"),
                        Some(json!({ "mode": mode_wire, "limits": { "dailyBudgetUsd": 25.0 } })),
                    )
                    .await;
                if autonomous {
                    assert_ne!(st, StatusCode::OK, "d3b boot_hold blocked {idx}: {resp}");
                    assert_eq!(resp["error"]["code"], "host_boot_hold");
                } else {
                    assert_eq!(st, StatusCode::OK, "d3b boot_hold safe mode {idx}: {resp}");
                }
            }
            D3bGate::BudgetMissing => {
                let (pid, _) = setup_git_project_with_autonomy(
                    &normal_harness,
                    &format!("d3b-b-{idx}"),
                    &format!("repo-d3b-b-{idx}"),
                    "auto",
                )
                .await;
                let (vst, _) = normal_harness
                    .request(
                        Method::PUT,
                        &format!("/api/projects/{pid}/vision"),
                        Some(json!({ "vision": "# Goals\n- Safe delivery" })),
                    )
                    .await;
                assert_eq!(vst, StatusCode::OK);
                let (st, resp) = normal_harness
                    .request(
                        Method::PUT,
                        &format!("/api/projects/{pid}/autonomy"),
                        Some(json!({ "mode": mode_wire, "limits": {} })),
                    )
                    .await;
                if autonomous {
                    assert!(
                        st == StatusCode::BAD_REQUEST
                            || st == StatusCode::CONFLICT
                            || st == StatusCode::UNPROCESSABLE_ENTITY,
                        "d3b budget missing blocked {idx}: {st} {resp}"
                    );
                } else {
                    assert_eq!(st, StatusCode::OK, "d3b budget optional {idx}: {resp}");
                }
            }
            D3bGate::EstopActive => {
                let (pid, _) = setup_git_project_with_autonomy(
                    &normal_harness,
                    &format!("d3b-e-{idx}"),
                    &format!("repo-d3b-e-{idx}"),
                    "auto",
                )
                .await;
                let (kst, _) = normal_harness
                    .request(
                        Method::POST,
                        "/api/factory/kill-switch",
                        Some(json!({ "active": true })),
                    )
                    .await;
                assert_eq!(kst, StatusCode::OK);
                let (tst, tresp) = normal_harness
                    .request(
                        Method::POST,
                        &format!("/api/projects/{pid}/factory/tick"),
                        Some(json!({})),
                    )
                    .await;
                assert_eq!(
                    tst,
                    StatusCode::CONFLICT,
                    "d3b estop blocks tick {idx}: {tresp}"
                );
                assert_eq!(tresp["error"]["code"], "factory_global_kill_switch_active");

                let (_, gstate) = normal_harness
                    .request(Method::GET, "/api/factory/kill-switch", None)
                    .await;
                let rev = gstate["revision"].as_u64().expect("revision");
                let (rst, rresp) = normal_harness
                    .request(
                        Method::POST,
                        "/api/factory/kill-switch",
                        Some(json!({ "active": false, "expectedRevision": rev })),
                    )
                    .await;
                assert_eq!(rst, StatusCode::OK, "clear kill switch: {rresp}");
            }
            D3bGate::OkNormal | D3bGate::ProviderFail => {
                let af_log = normal_harness.root.join(format!("d3b-af-{idx}.log"));
                install_fake_af_cli(
                    &normal_harness,
                    &af_log,
                    if row.gate == D3bGate::ProviderFail {
                        FakeCliMode::Fail
                    } else {
                        FakeCliMode::Ok
                    },
                    "done",
                    None,
                );
                let (pid, _) = setup_git_project_with_autonomy(
                    &normal_harness,
                    &format!("d3b-op-{idx}"),
                    &format!("repo-d3b-op-{idx}"),
                    "auto",
                )
                .await;
                let (vst, _) = normal_harness
                    .request(
                        Method::PUT,
                        &format!("/api/projects/{pid}/vision"),
                        Some(json!({ "vision": "# Goals\n- Safe delivery" })),
                    )
                    .await;
                assert_eq!(vst, StatusCode::OK);
                let (ast, aresp) = normal_harness
                    .request(
                        Method::PUT,
                        &format!("/api/projects/{pid}/autonomy"),
                        Some(json!({ "mode": mode_wire, "limits": { "dailyBudgetUsd": 25.0 } })),
                    )
                    .await;
                assert_eq!(ast, StatusCode::OK, "d3b set autonomy {idx}: {aresp}");
                let (tst, tresp) = normal_harness
                    .request(
                        Method::POST,
                        &format!("/api/projects/{pid}/factory/tick"),
                        Some(json!({})),
                    )
                    .await;
                if !autonomous {
                    assert_eq!(
                        tst,
                        StatusCode::CONFLICT,
                        "d3b manual/assisted tick must fail closed {idx}: {tresp}"
                    );
                    assert_eq!(tresp["error"]["code"], "factory_loop_not_active");
                } else if row.gate == D3bGate::ProviderFail {
                    assert!(
                        tst != StatusCode::OK || tresp["executed"] == false,
                        "d3b provider fail must stay fail-closed {idx}: {tresp}"
                    );
                } else {
                    assert_eq!(tst, StatusCode::OK, "d3b tick ok {idx}: {tresp}");
                }
            }
        }
    }

    boot_hold_harness.shutdown().await;
    normal_harness.shutdown().await;
}

#[tokio::test]
async fn matrix_class_a_safety_pins_e2e() {
    let mut t1_pins = Vec::new();
    let mut t2_pins = Vec::new();
    let mut t3_pins = Vec::new();
    let mut t4_pins = Vec::new();
    let mut t5_pins = Vec::new();
    let mut t6_n1_pins = Vec::new();
    for (idx, pin) in class_a_safety_pins().into_iter().enumerate() {
        match pin {
            SafetyPin::T1UnattendedClamp(..) => t1_pins.push((idx, pin)),
            SafetyPin::T2BotWriteMode(..) => t2_pins.push((idx, pin)),
            SafetyPin::T3BotEstop(..) => t3_pins.push((idx, pin)),
            SafetyPin::T4CancelReap(..) => t4_pins.push((idx, pin)),
            SafetyPin::T5FactoryAutonomyIndependence(..) => t5_pins.push((idx, pin)),
            SafetyPin::T6AfRunDoneFailClosed(..) | SafetyPin::N1AgyAfDelegationRefused(..) => {
                t6_n1_pins.push((idx, pin));
            }
        }
    }

    let groups = [
        ("matrix-pins-t1", t1_pins),
        ("matrix-pins-t2", t2_pins),
        ("matrix-pins-t3", t3_pins),
        ("matrix-pins-t4", t4_pins),
        ("matrix-pins-t5", t5_pins),
        ("matrix-pins-t6-n1", t6_n1_pins),
    ];
    futures_util::future::join_all(groups.into_iter().map(|(label, pins)| async move {
        let harness = SandboxHarness::start(label).await;
        install_all_ok(&harness);
        let af_log = harness.root.join("pins-af.log");

        let (st_set, _) = harness
            .request(
                Method::PATCH,
                "/api/settings",
                Some(json!({ "factory": { "enabled": true } })),
            )
            .await;
        assert_eq!(st_set, StatusCode::OK, "{label}");

        for (idx, pin) in pins {
            run_safety_pin(&harness, &af_log, idx, pin).await;
        }
        harness.shutdown().await;
    }))
    .await;
}

async fn run_safety_pin(harness: &SandboxHarness, af_log: &Path, idx: usize, pin: SafetyPin) {
    match pin {
        SafetyPin::T1UnattendedClamp(provider, autonomy, expected_clamped) => {
            let (st, created) = harness
                .request(
                    Method::POST,
                    "/api/sessions",
                    Some(json!({
                        "provider": provider.id(),
                        "role": "worker",
                        "autonomy": autonomy.as_str(),
                        "startedBy": "schedule",
                        "cwd": harness.repo_dir.display().to_string(),
                        "text": format!("t1-pin-{idx}")
                    })),
                )
                .await;
            if provider == SupportedProvider::Agy && autonomy == SessionAutonomy::ReadOnly {
                assert_eq!(
                    st,
                    StatusCode::SERVICE_UNAVAILABLE,
                    "T1 agy clamp {idx}: {created}"
                );
                assert_eq!(created["error"]["code"], "capability_unavailable");
            } else {
                assert_eq!(st, StatusCode::CREATED, "T1 create {idx}: {created}");
                let sid = created["sessionId"].as_str().expect("sid");
                let snap = harness.wait_for_session_terminal(sid).await;
                assert_eq!(snap["turns"][0]["status"], "completed", "T1 {idx}");
                let rec: af_desk_db::SessionRecord =
                    serde_json::from_value(snap["session"].clone()).expect("session record");
                let resolved = resolve_turn_permission_policy(&rec, ToolProfile::WriteWorker);
                let expected_policy = if expected_clamped {
                    TurnPermissionPolicy::UnattendedReject
                } else {
                    TurnPermissionPolicy::FullBypass
                };
                assert_eq!(resolved, expected_policy, "T1 policy clamp {idx}");
            }
        }
        SafetyPin::T2BotWriteMode(provider, origin, write_mode, _agy_sandbox) => {
            verify_bot_origin_row(
                harness,
                &format!("t2-{idx}"),
                provider,
                origin,
                write_mode,
                D2aFault::OkNormal,
            )
            .await;
        }
        SafetyPin::T3BotEstop(provider, origin) => {
            verify_bot_origin_row(
                harness,
                &format!("t3-{idx}"),
                provider,
                origin,
                BotWriteMode::WorkspaceWrite,
                D2aFault::EstopActive,
            )
            .await;
        }
        SafetyPin::T4CancelReap(provider, surface) => {
            let pid_file = harness.root.join(format!("t4-{idx}.pid"));
            let gc_pid_file = harness.root.join(format!("t4-{idx}.gcpid"));
            harness.install_fake_provider(
                provider,
                &FakeCliSpec {
                    mode: FakeCliMode::Slow,
                    pid_file: Some(&pid_file),
                    grandchild_pid_file: Some(&gc_pid_file),
                    ..FakeCliSpec::default()
                },
            );
            match surface {
                CancelSurface::SessionInterrupt => {
                    let (st, created) = harness
                        .request(
                            Method::POST,
                            "/api/sessions",
                            Some(json!({
                                "provider": provider.id(),
                                "role": "worker",
                                "autonomy": "supervised",
                                "cwd": harness.repo_dir.display().to_string(),
                                "text": "t4 slow session"
                            })),
                        )
                        .await;
                    assert_eq!(st, StatusCode::CREATED, "T4 sess {idx}: {created}");
                    let sid = created["sessionId"].as_str().expect("sid").to_string();
                    let child_pid = wait_for_pid_file(&pid_file, &format!("t4-s-{idx}")).await;
                    let gc_pid = wait_for_pid_file(&gc_pid_file, &format!("t4-sg-{idx}")).await;
                    let (ist, _) = harness
                        .request(
                            Method::POST,
                            &format!("/api/sessions/{sid}/interrupt"),
                            Some(json!({})),
                        )
                        .await;
                    assert_eq!(ist, StatusCode::OK);
                    let snap = harness.wait_for_session_terminal(&sid).await;
                    assert_ne!(snap["turns"][0]["status"], "completed");
                    assert_pid_reaped(child_pid, &format!("t4-s-{idx}")).await;
                    assert_pid_reaped(gc_pid, &format!("t4-sg-{idx}")).await;
                }
                CancelSurface::RoomStopAndSend => {
                    let bot_id = format!("t4-bot-{idx}");
                    let room_id = format!("t4-room-{idx}");
                    create_bot_with_mode(harness, &bot_id, provider, BotWriteMode::WorkspaceWrite)
                        .await;
                    let (st_r, created_r) = harness
                        .request(
                            Method::POST,
                            "/api/bots/rooms",
                            Some(json!({
                                "roomId": room_id,
                                "name": format!("T4 Room {idx}"),
                                "mode": "pipeline",
                                "members": [bot_id],
                                "autoRun": false
                            })),
                        )
                        .await;
                    assert_eq!(st_r, StatusCode::CREATED, "T4 room {idx}: {created_r}");
                    let (st_m1, _) = harness
                        .request(
                            Method::POST,
                            &format!("/api/bots/rooms/{room_id}/messages"),
                            Some(json!({
                                "content": "slow room turn",
                                "sendMode": "steer",
                                "replyTarget": { "mode": "bot", "botId": bot_id }
                            })),
                        )
                        .await;
                    assert_eq!(st_m1, StatusCode::OK);
                    let child_pid = wait_for_pid_file(&pid_file, &format!("t4-r-{idx}")).await;
                    let gc_pid = wait_for_pid_file(&gc_pid_file, &format!("t4-rg-{idx}")).await;
                    harness.install_fake_provider(provider, &FakeCliSpec::default());
                    let (st_m2, m2_resp) = harness
                        .request(
                            Method::POST,
                            &format!("/api/bots/rooms/{room_id}/messages"),
                            Some(json!({
                                "content": "stop and override",
                                "sendMode": "stop_and_send",
                                "replyTarget": { "mode": "bot", "botId": bot_id }
                            })),
                        )
                        .await;
                    assert_eq!(st_m2, StatusCode::OK, "T4 stop_and_send {idx}: {m2_resp}");
                    assert_pid_reaped(child_pid, &format!("t4-r-{idx}")).await;
                    assert_pid_reaped(gc_pid, &format!("t4-rg-{idx}")).await;
                    let _ = wait_room_settled(harness, &room_id, 3).await;
                }
            }
        }
        SafetyPin::T5FactoryAutonomyIndependence(factory_mode, session_autonomy) => {
            let (pid, repo_dir) = setup_git_project_with_autonomy(
                harness,
                &format!("t5-proj-{idx}"),
                &format!("repo-t5-{idx}"),
                session_autonomy.as_str(),
            )
            .await;
            let (vst, vresp) = harness
                .request(
                    Method::PUT,
                    &format!("/api/projects/{pid}/vision"),
                    Some(json!({ "vision": "# Goals\n- Orthogonal autonomy" })),
                )
                .await;
            assert_eq!(vst, StatusCode::OK, "T5 vision {idx}: {vresp}");
            let (ast, aresp) = harness
                .request(
                    Method::PUT,
                    &format!("/api/projects/{pid}/autonomy"),
                    Some(json!({
                        "mode": factory_autonomy_wire(factory_mode),
                        "limits": { "dailyBudgetUsd": 20.0 }
                    })),
                )
                .await;
            assert_eq!(ast, StatusCode::OK, "T5 factory autonomy {idx}: {aresp}");

            let (sst, created_s) = harness
                .request(
                    Method::POST,
                    "/api/sessions",
                    Some(json!({
                        "provider": "claude",
                        "role": "worker",
                        "projectId": pid,
                        "autonomy": session_autonomy.as_str(),
                        "cwd": repo_dir.display().to_string(),
                        "text": format!("t5-{idx}")
                    })),
                )
                .await;
            assert_eq!(sst, StatusCode::CREATED, "T5 session {idx}: {created_s}");
            let sid = created_s["sessionId"].as_str().expect("sid");
            let snap = harness.wait_for_session_terminal(sid).await;
            assert_eq!(snap["session"]["autonomy"], session_autonomy.as_str());

            let (fst, desk_snap) = harness.request(Method::GET, "/api/snapshot", None).await;
            assert_eq!(fst, StatusCode::OK);
            let proj = desk_snap["projects"]
                .as_array()
                .and_then(|arr| arr.iter().find(|p| p["id"] == pid))
                .expect("project in snapshot");
            assert_eq!(proj["autonomyMode"], factory_autonomy_wire(factory_mode));
            assert_eq!(proj["autonomy"], session_autonomy.as_str());
        }
        SafetyPin::T6AfRunDoneFailClosed(provider, preset) => {
            let _ = fs::remove_file(af_log);
            install_fake_af_cli(harness, af_log, FakeCliMode::Ok, "live", None);
            let (_, repo_dir) = setup_git_project_with_autonomy(
                harness,
                &format!("t6-proj-{idx}"),
                &format!("repo-t6-{idx}"),
                project_autonomy_for_preset(preset),
            )
            .await;
            let (st, started) = harness
                .request(
                    Method::POST,
                    "/api/af/start",
                    Some(json!({
                        "project": repo_dir.display().to_string(),
                        "title": format!("T6 {idx}"),
                        "task": "t1",
                        "provider": provider.id()
                    })),
                )
                .await;
            assert_eq!(st, StatusCode::OK, "T6 start {idx}: {started}");
            let logged = fs::read_to_string(af_log).expect("read af log");
            let start_line = logged
                .lines()
                .find(|l| l.starts_with("start "))
                .expect("logged start");
            for arg in preset.exec_args(provider) {
                assert!(start_line.contains(arg), "T6 missing preset arg {arg}");
            }
            for non_done in ["live", "aborted", "failed"] {
                let board_json = json!({
                    "schema": "af-board/1",
                    "project": { "id": "t6-repo" },
                    "runs": [{ "run": "0194f3a8-0000-7000-8000-00000000c0de", "desired": non_done, "card_state": "DONE" }],
                    "requests": []
                })
                .to_string();
                let polled = parse_af_status_board_for_run(
                    &board_json,
                    "0194f3a8-0000-7000-8000-00000000c0de",
                    "",
                    "t6-repo",
                );
                assert!(
                    !matches!(polled, Some(PolledAfRunStatus::Done { .. })),
                    "T6 {idx} non-done desired={non_done} must fail closed: {polled:?}"
                );
            }
            let done_json = json!({
                "schema": "af-board/1",
                "project": { "id": "t6-repo" },
                "runs": [{ "run": "0194f3a8-0000-7000-8000-00000000c0de", "desired": "done", "card_state": "DONE" }],
                "requests": []
            })
            .to_string();
            assert!(matches!(
                parse_af_status_board_for_run(
                    &done_json,
                    "0194f3a8-0000-7000-8000-00000000c0de",
                    "",
                    "t6-repo"
                ),
                Some(PolledAfRunStatus::Done { .. })
            ));
        }
        SafetyPin::N1AgyAfDelegationRefused(provider) => {
            assert_eq!(provider, SupportedProvider::Agy);
            let _ = fs::remove_file(af_log);
            install_fake_af_cli(harness, af_log, FakeCliMode::Ok, "done", None);
            let (_, repo_dir) = setup_git_project_with_autonomy(
                harness,
                &format!("n1-proj-{idx}"),
                &format!("repo-n1-{idx}"),
                "auto",
            )
            .await;
            let (st, resp) = harness
                .request(
                    Method::POST,
                    "/api/af/start",
                    Some(json!({
                        "project": repo_dir.display().to_string(),
                        "title": "N1 Refused",
                        "task": "t1",
                        "provider": provider.id()
                    })),
                )
                .await;
            assert!(
                st == StatusCode::BAD_REQUEST
                    || st == StatusCode::CONFLICT
                    || st == StatusCode::UNPROCESSABLE_ENTITY,
                "N1 agy delegation must fail closed: {st} {resp}"
            );
            let logged = fs::read_to_string(af_log).unwrap_or_default();
            assert!(
                !logged.lines().any(|l| l.starts_with("start ")),
                "N1 must never invoke af start: {logged}"
            );
        }
    }
}
