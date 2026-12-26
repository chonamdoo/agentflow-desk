#![forbid(unsafe_code)]

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use af_desk_tools::release_audit_gate::{check_repo, run_cli};

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

const RECORD_RUN: &str = r#"std::io::Write::write_all(&mut std::fs::OpenOptions::new().create(true).append(true).open(concat!(env!("CARGO_MANIFEST_DIR"), "/runs.txt")).expect("open runs"), b"run\n").expect("record run");"#;

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .expect("repo root")
        .to_path_buf()
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("{prefix}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_file(root: &Path, rel: &str, body: &str) {
    let full = root.join(rel);
    if let Some(p) = full.parent() {
        fs::create_dir_all(p).expect("mkdir parent");
    }
    fs::write(full, body).expect("write fixture file");
}

fn git(root: &Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .status()
        .expect("run git");
    assert!(status.success(), "git {args:?} failed");
}

fn setup_minimal_audit_repo(root: &Path, test_attr: &str, assert_body: &str, include_cap: bool) {
    let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let pkg_name = format!("af-journey-fixture-{pid}-{seq}");
    let target_name = format!("journey_{pid}_{seq}");
    let ws = workspace_root();
    let generated = "app/apps/web/src/generated/contracts";
    for entry in fs::read_dir(ws.join(generated)).expect("read generated contracts") {
        let name = entry.expect("generated contract entry").file_name();
        let rel = format!("{generated}/{}", name.to_string_lossy());
        let body = fs::read_to_string(ws.join(&rel)).expect("read g2 fixture");
        write_file(root, &rel, &body);
    }
    for rel in [
        "app/packages/contracts/src/checks.ts",
        "app/packages/contracts/src/feature-discovery.ts",
        "app/packages/contracts/src/input.ts",
        "app/packages/contracts/src/settings.ts",
    ] {
        let body = fs::read_to_string(ws.join(rel)).expect("read g2 fixture");
        write_file(root, rel, &body);
    }
    let cap_ts = fs::read_to_string(ws.join("app/packages/contracts/src/capabilities.ts"))
        .expect("read capabilities.ts")
        .replace(
            "  \"af.gc_run\",\n]);",
            "  \"af.gc_run\",\n  \"providers.agy_read_only\",\n]);",
        );
    write_file(root, "app/packages/contracts/src/capabilities.ts", &cap_ts);
    let host_ts = fs::read_to_string(ws.join("app/packages/contracts/src/host-mode.ts"))
        .expect("read host-mode.ts")
        .replace(
            "  canResume: z.boolean(),\n  instanceId: z.string().min(1),\n});",
            "  canResume: z.boolean(),\n  instanceId: z.string().min(1),\n  reason: z.string().optional(),\n});",
        );
    write_file(root, "app/packages/contracts/src/host-mode.ts", &host_ts);
    write_file(root, "tools/g2-contract-pending.txt", "");
    write_file(
        root,
        "server-rs/crates/af-desk-db-base/src/settings.rs",
        "pub fn default_settings_json() -> serde_json::Value { serde_json::json!({ \"ok\": true }) }\n",
    );
    write_file(
        root,
        "tools/g3-settings-registry.json",
        &format!(
            r#"{{
  "schemaSource": "server-rs/crates/af-desk-db-base/src/settings.rs",
  "schemaFunction": "default_settings_json",
  "entries": [
    {{
      "key": "ok",
      "status": "verified",
      "consumerPath": "server-rs/crates/af-desk-server/src/server.rs",
      "consumerSymbol": "handle",
      "behaviorRunner": "cargo",
      "behaviorPackage": "{pkg_name}",
      "behaviorTargetKind": "test",
      "behaviorTargetName": "{target_name}",
      "behaviorTestPath": "server-rs/crates/af-journey-runner/tests/{target_name}.rs",
      "behaviorTestId": "smoke_journey"
    }}
  ]
}}"#
        ),
    );
    write_file(root, "tools/g3-settings-pending.txt", "");
    write_file(
        root,
        "server-rs/Cargo.toml",
        "[workspace]\nmembers = [\"crates/af-journey-runner\"]\nresolver = \"2\"\n",
    );
    write_file(
        root,
        "server-rs/Cargo.lock",
        &format!("version = 4\n\n[[package]]\nname = \"{pkg_name}\"\nversion = \"0.1.0\"\n"),
    );
    write_file(
        root,
        "server-rs/crates/af-journey-runner/Cargo.toml",
        &format!("[package]\nname = \"{pkg_name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
    );
    write_file(root, "server-rs/crates/af-journey-runner/src/lib.rs", "");
    write_file(
        root,
        &format!("server-rs/crates/af-journey-runner/tests/{target_name}.rs"),
        &format!("{test_attr}\n#[test]\nfn smoke_journey() {{ {assert_body} }}\n"),
    );
    write_file(
        root,
        "server-rs/crates/af-desk-server/src/server.rs",
        "pub fn handle() { let _ = capability::gate(); }\n",
    );
    write_file(
        root,
        "server-rs/crates/af-desk-server/src/capability/mod.rs",
        "mod sessions;\n",
    );
    let cap_body = if include_cap {
        "pub const CAP: Capability = Capability::SessionsSideChat;\n"
    } else {
        "pub const CAP: () = ();\n"
    };
    write_file(
        root,
        "server-rs/crates/af-desk-server/src/capability/sessions.rs",
        cap_body,
    );
    write_file(
        root,
        "tools/g5-release-audit.json",
        &format!(
            r#"{{
  "schemaVersion": 1,
  "g1PendingPath": "tools/g1-wiring-pending.txt",
  "journeyTests": [
    {{
      "package": "{pkg_name}",
      "targetName": "{target_name}",
      "testPath": "server-rs/crates/af-journey-runner/tests/{target_name}.rs",
      "testId": "smoke_journey"
    }}
  ],
  "nonWorksItems": [
    {{
      "gId": "G5-001",
      "featureKey": "sessions.side_chat",
      "status": "capability_gated",
      "capabilityId": "sessions.side_chat",
      "capabilityGateSource": "server-rs/crates/af-desk-server/src/capability/sessions.rs",
      "reason": "ADR-0027 gate"
    }}
  ]
}}"#
        ),
    );
    write_file(root, "tools/g5-release-pending.txt", "");
}

fn count_pending_entries(root: &Path, rel: &str) -> usize {
    fs::read_to_string(root.join(rel))
        .expect("read pending file")
        .lines()
        .filter(|line| {
            let trimmed = line.trim();
            !trimmed.is_empty() && !trimmed.starts_with('#')
        })
        .count()
}

fn listed_test_binaries() -> Option<af_desk_tools::test_binaries::TestBinaries> {
    std::env::var_os("AFDESK_TEST_BINARIES").map(|files| {
        af_desk_tools::test_binaries::TestBinaries::load(
            &files,
            std::env::var_os("AFDESK_TEST_BINARIES_TREE").as_deref(),
            &workspace_root(),
        )
        .expect("AFDESK_TEST_BINARIES")
    })
}

#[test]
fn live_workspace_release_audit_passes_pre_and_release_with_zero_pending() {
    let ws = workspace_root();
    let expected_g1 = count_pending_entries(&ws, "tools/g1-wiring-pending.txt");
    let expected_g3 = count_pending_entries(&ws, "tools/g3-settings-pending.txt");
    assert_eq!(
        expected_g1 + expected_g3,
        0,
        "expected g1 and g3 pending items to be resolved"
    );

    let pre = af_desk_tools::release_audit_gate::check_repo_with_test_binaries(
        &ws,
        &af_desk_tools::release_audit_gate::AuditOptions {
            base_ref: Some("HEAD".to_string()),
            ..Default::default()
        },
        listed_test_binaries().as_ref(),
    );
    assert!(pre.ok, "expected pre-release pass, got {:?}", pre.errors);
    assert!(pre.g2_ok);
    assert!(pre.g3_ok);
    assert!(pre.g4_ok);
    assert_eq!(pre.executed_journey_tests, 2);
    assert_eq!(pre.capability_gated_count, 0);
    assert_eq!(pre.g1_pending_count, Some(0));
    assert_eq!(pre.g2_pending_count, 0);
    assert_eq!(pre.g3_pending_count, 0);
    assert_eq!(pre.g5_pending_count, 0);
    assert_eq!(pre.total_ungated_non_works, 0);

    let rel = pre.release_verdict();
    assert!(rel.release_mode);
    assert!(
        rel.ok,
        "release mode must pass with 0 pending, got {:?}",
        rel.errors
    );
    assert_eq!(rel.total_ungated_non_works, 0);
    assert!(rel.errors.is_empty(), "errors={:?}", rel.errors);
}

#[test]
fn one_behavior_run_yields_the_same_verdicts_as_separate_pre_and_release_runs() {
    let dir = TempDir::new("g5-one-run");
    setup_minimal_audit_repo(&dir.path, "", RECORD_RUN, true);
    write_file(
        &dir.path,
        "tools/g1-wiring-pending.txt",
        "G1-001\tunwired\n",
    );
    let runs = dir.path.join("server-rs/crates/af-journey-runner/runs.txt");

    let pre = check_repo(&dir.path, None, false);
    let release = pre.release_verdict();
    let recorded = fs::read_to_string(&runs).expect("read runs");
    assert_eq!(
        recorded.lines().count(),
        2,
        "one G3 run and one journey run"
    );
    assert!(pre.ok, "errors={:?}", pre.errors);
    assert!(!release.ok);
    assert_eq!(release, check_repo(&dir.path, None, true));
}

#[test]
fn disable_to_fail_removed_capability_gate_and_ungated_g1_fail_audit() {
    let dir = TempDir::new("g5-cap-gate");
    setup_minimal_audit_repo(&dir.path, "", "assert_eq!(1, 1);", true);
    let ok = check_repo(&dir.path, None, true);
    assert!(
        ok.ok,
        "clean 0-pending repo must pass release: {:?}",
        ok.errors
    );
    assert_eq!(ok.total_ungated_non_works, 0);

    write_file(
        &dir.path,
        "server-rs/crates/af-desk-server/src/capability/sessions.rs",
        "pub const DISABLED_NO_GATE: &str = \"Capability::SessionsSideChat\";\n",
    );
    let broken_cap = check_repo(&dir.path, None, true);
    assert!(!broken_cap.ok);
    assert!(
        broken_cap
            .errors
            .iter()
            .any(|e| e.contains("Capability::SessionsSideChat")),
        "errors={:?}",
        broken_cap.errors
    );

    setup_minimal_audit_repo(&dir.path, "", "assert_eq!(1, 1);", true);
    write_file(
        &dir.path,
        "tools/g1-wiring-pending.txt",
        "G1-001\tunwired\n",
    );
    let g1_pre = check_repo(&dir.path, None, false);
    assert!(g1_pre.ok);
    assert_eq!(g1_pre.g1_pending_count, Some(1));
    assert_eq!(g1_pre.total_ungated_non_works, 1);
    let g1_rel = check_repo(&dir.path, None, true);
    assert!(!g1_rel.ok);
    assert!(
        g1_rel
            .errors
            .iter()
            .any(|e| e.contains("release blocked: 1"))
    );
}

#[test]
fn disable_to_fail_journey_ignored_cfg_any_failing_and_mismatch_rejected() {
    let dir = TempDir::new("g5-journey-proof");

    setup_minimal_audit_repo(&dir.path, "#[cfg(any())]", "assert_eq!(1, 1);", true);
    let cfg_off = check_repo(&dir.path, None, false);
    assert!(!cfg_off.ok);
    assert!(!cfg_off.g4_ok);

    setup_minimal_audit_repo(&dir.path, "#[ignore]", "assert_eq!(1, 1);", true);
    let ignored = check_repo(&dir.path, None, false);
    assert!(!ignored.ok);
    assert!(!ignored.g4_ok);

    setup_minimal_audit_repo(&dir.path, "", "panic!(\"broken\");", true);
    let failed = check_repo(&dir.path, None, false);
    assert!(!failed.ok);
    assert!(!failed.g4_ok);

    setup_minimal_audit_repo(&dir.path, "", "assert_eq!(1, 1);", true);
    write_file(
        &dir.path,
        "tools/g5-release-audit.json",
        &fs::read_to_string(dir.path.join("tools/g5-release-audit.json"))
            .expect("read audit json")
            .replace(
                "\"testId\": \"smoke_journey\"",
                "\"testId\": \"nonexistent_test\"",
            ),
    );
    let mismatch = check_repo(&dir.path, None, false);
    assert!(!mismatch.ok);
    assert!(!mismatch.g4_ok);
}

#[test]
fn disable_to_fail_journey_entries_that_cannot_run_stay_errors() {
    let dir = TempDir::new("g5-journey-entry");
    for (from, to, expected) in [
        (
            "\"testId\": \"smoke_journey\"",
            "\"testId\": \"--list\"",
            "invalid journey test coordinates",
        ),
        (
            "\"testPath\": \"server-rs/crates/af-journey-runner/tests/",
            "\"testPath\": \"server-rs/crates/af-journey-runner/absent/",
            "journey testPath:",
        ),
        (
            "\"targetName\": \"journey_",
            "\"targetName\": \"other_",
            "does not match target",
        ),
    ] {
        setup_minimal_audit_repo(&dir.path, "", "assert_eq!(1, 1);", true);
        let manifest = fs::read_to_string(dir.path.join("tools/g5-release-audit.json"))
            .expect("read audit json");
        let broken = manifest.replace(from, to);
        assert_ne!(broken, manifest, "{expected}");
        write_file(&dir.path, "tools/g5-release-audit.json", &broken);

        let report = check_repo(&dir.path, None, false);
        assert!(!report.ok, "{expected}");
        assert!(!report.g4_ok, "{expected}");
        assert_eq!(report.executed_journey_tests, 0, "{expected}");
        assert!(
            report.errors.iter().any(|e| e.contains(expected)),
            "{expected}: {:?}",
            report.errors
        );
    }
}

#[test]
fn disable_to_fail_shrink_only_numeric_collision_and_symlink_rejected() {
    let dir = TempDir::new("g5-shrink-symlink");
    setup_minimal_audit_repo(&dir.path, "", "assert_eq!(1, 1);", true);
    git(&dir.path, &["init"]);
    git(&dir.path, &["config", "user.name", "p14"]);
    git(&dir.path, &["config", "user.email", "p14@example.com"]);
    git(&dir.path, &["add", "."]);
    git(&dir.path, &["commit", "-m", "base"]);

    write_file(
        &dir.path,
        "tools/g5-release-audit.json",
        r#"{
  "schemaVersion": 1,
  "g1PendingPath": null,
  "journeyTests": [
    {
      "package": "af-journey-runner",
      "targetName": "journey_l1_core",
      "testPath": "server-rs/crates/af-journey-runner/tests/journey_l1_core.rs",
      "testId": "smoke_journey"
    }
  ],
  "nonWorksItems": [
    {
      "gId": "G5-001",
      "featureKey": "feat.a",
      "status": "pending",
      "reason": "unwired"
    },
    {
      "gId": "G5-0001",
      "featureKey": "feat.b",
      "status": "pending",
      "reason": "dup num"
    }
  ]
}"#,
    );
    write_file(
        &dir.path,
        "tools/g5-release-pending.txt",
        "G5-001\tfeat.a\tunwired\nG5-0001\tfeat.b\tdup num\n",
    );
    let shrink_dup = check_repo(&dir.path, Some("HEAD"), false);
    assert!(!shrink_dup.ok);
    assert!(
        shrink_dup
            .errors
            .iter()
            .any(|e| e.contains("duplicate numeric"))
    );
    assert!(
        shrink_dup
            .errors
            .iter()
            .any(|e| e.contains("shrink-only violation"))
    );

    #[cfg(unix)]
    {
        let outside = TempDir::new("g5-outside");
        write_file(
            &outside.path,
            "evil.rs",
            "pub const CAP: Capability = Capability::SessionsSideChat;\n",
        );
        let target = dir
            .path
            .join("server-rs/crates/af-desk-server/src/capability/sym.rs");
        symlink(outside.path.join("evil.rs"), &target).expect("symlink");
        write_file(
            &dir.path,
            "tools/g5-release-audit.json",
            r#"{
  "schemaVersion": 1,
  "g1PendingPath": null,
  "journeyTests": [
    {
      "package": "af-journey-runner",
      "targetName": "journey_l1_core",
      "testPath": "server-rs/crates/af-journey-runner/tests/journey_l1_core.rs",
      "testId": "smoke_journey"
    }
  ],
  "nonWorksItems": [
    {
      "gId": "G5-001",
      "featureKey": "sessions.side_chat",
      "status": "capability_gated",
      "capabilityId": "sessions.side_chat",
      "capabilityGateSource": "server-rs/crates/af-desk-server/src/capability/sym.rs"
    }
  ]
}"#,
        );
        write_file(&dir.path, "tools/g5-release-pending.txt", "");
        let sym_res = check_repo(&dir.path, None, false);
        assert!(!sym_res.ok);
        assert!(sym_res.errors.iter().any(|e| e.contains("symlink path")));
    }
}

#[test]
fn cli_json_and_bad_flags_handled() {
    let dir = TempDir::new("g5-cli");
    setup_minimal_audit_repo(&dir.path, "", "assert_eq!(1, 1);", true);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let help = run_cli(&["--help".into()], &mut out, &mut err);
    assert_eq!(help, 0);
    assert!(String::from_utf8_lossy(&out).contains("release-audit-gate"));

    out.clear();
    err.clear();
    let bad = run_cli(&["--bogus".into()], &mut out, &mut err);
    assert_eq!(bad, 2);

    out.clear();
    err.clear();
    let code = run_cli(
        &[
            "--repo-root".into(),
            dir.path.display().to_string(),
            "--release".into(),
            "--json".into(),
        ],
        &mut out,
        &mut err,
    );
    assert_eq!(code, 0, "stderr={}", String::from_utf8_lossy(&err));
    let text = String::from_utf8(out).expect("utf8");
    assert!(text.contains("\"ok\": true"));
    assert!(text.contains("\"releaseMode\": true"));
}
