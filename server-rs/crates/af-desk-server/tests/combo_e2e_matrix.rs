#![forbid(unsafe_code)]
#![deny(clippy::wildcard_enum_match_arm)]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use af_desk_server::providers::{BotWriteMode, SupportedProvider};
use af_desk_server::session_runner::ToolProfile;
use http::{Method, StatusCode};
use serde_json::{Value, json};

mod common;

use common::fake_provider::{FakeCliMode, FakeCliSpec, build_universal_fake_cli};
use common::matrix::{
    CancelSurface, D1_SIZES, D2A_SIZES, D2B_SIZES, D3B_SIZES, D3aFault, D3aRow, HarnessClass,
    SafetyPin, SessionAutonomy, SessionRoleAxis, TOTAL_EXPECTED_PAIRS, TOTAL_MATRIX_ROWS,
    TOTAL_PAIRWISE_ROWS, TOTAL_PIN_ROWS, WORKER_AUTONOMY_PRESETS, WorkflowAxis,
    af_delegation_providers, check_pairwise_coverage, class_a_safety_pins, d1_pairwise_rows,
    d2a_pairwise_rows, d2b_pairwise_rows, d3a_pairwise_rows, d3b_pairwise_rows,
    invalid_pairwise_cells, verify_production_enum_exhaustiveness,
};
use common::sandbox_env::{
    CLOSED_LOOPBACK_PROXY_URL, FORBIDDEN_ENV_PREFIXES, SandboxError, SandboxHarness,
    has_forbidden_env_prefix, is_allowed_child_env_key, validate_loopback_url,
};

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
