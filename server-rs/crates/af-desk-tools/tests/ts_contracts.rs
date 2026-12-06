#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_tools::ts_contracts::{
    ContractRegistry, DriftEntry, DriftKind, check_contracts, render_default_contracts, run_cli,
    write_contracts,
};
use af_protocol::capabilities::CapabilityId;
use af_protocol::host_mode::HostMode;
use serde::Serialize;

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "af-ts-contracts-{label}-{}-{seq}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn git_ok(dir: &Path, args: &[&str]) -> bool {
    Command::new("git")
        .args(args)
        .current_dir(dir)
        .status()
        .expect("run git")
        .success()
}

#[derive(Serialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
struct CrossModuleProbe {
    mode: HostMode,
    count: u32,
}

#[test]
fn render_is_deterministic_comment_free_and_matches_pilot_contracts() {
    let files = render_default_contracts();
    assert_eq!(files, render_default_contracts());
    let keys: Vec<&str> = files.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "capabilities.ts",
            "constants.ts",
            "host-mode.ts",
            "index.ts",
            "settings.ts"
        ]
    );

    for (name, body) in &files {
        assert!(!body.contains("//") && !body.contains("/*"), "{name}");
        for bad in [
            "@ts-ignore",
            "@ts-expect-error",
            "eslint-disable",
            "biome-ignore",
        ] {
            assert!(!body.contains(bad), "{name}: {bad}");
        }
    }

    let hm = &files["host-mode.ts"];
    let hm_union =
        "export type HostMode = \"normal\" | \"boot-hold\" | \"quarantine\" | \"adopting\";";
    assert!(hm.contains(hm_union) && hm.contains("headlessHost: boolean"));
    assert!(hm.contains("canResume: boolean") && hm.contains("reason?: string"));

    let caps = &files["capabilities.ts"];
    for cap in CapabilityId::ALL {
        assert!(caps.contains(&format!("\"{}\"", cap.id())), "{}", cap.id());
    }
    assert!(caps.contains("{ \"state\": \"available\" }"));
    assert!(caps.contains("{ \"state\": \"unavailable\", reason: CapabilityUnavailableReason, }"));
    assert!(caps.contains("code: \"capability_unavailable\""));

    let settings = &files["settings.ts"];
    assert!(!settings.contains("bigint") && settings.contains("fastExitThresholdMs: number"));
    assert!(settings.contains("export type UiLanguage = \"en\" | \"ko\";"));

    let constants = &files["constants.ts"];
    for needle in [
        "CAPABILITIES_SCHEMA = 1 as const;",
        "CAPABILITY_UNAVAILABLE_CODE = \"capability_unavailable\" as const;",
        "MAX_REVIEW_ROUNDS = 3 as const;",
        "RESPONSE_STYLE_MAX_CUSTOM_CHARS = 4000 as const;",
        "RESPONSE_STYLE_PRESETS = [\"default\", \"concise\", \"friendly\", \"custom\", \"none\"] as const;",
    ] {
        assert!(constants.contains(needle), "{needle}");
    }

    let idx = &files["index.ts"];
    for sub in [
        "export type { ",
        "./host-mode",
        "./capabilities",
        "./settings",
        "./constants",
    ] {
        assert!(idx.contains(sub), "{sub}");
    }
}

#[test]
fn cross_module_dependencies_emit_sorted_type_imports() {
    let mut registry = ContractRegistry::new();
    registry.register_type::<HostMode>("host-mode.ts");
    registry.register_type::<CrossModuleProbe>("probe.ts");
    let probe = &registry.render_files()["probe.ts"];
    let head = "import type { HostMode } from \"./host-mode\";\n\nexport type CrossModuleProbe";
    assert!(probe.starts_with(head), "{probe}");
}

#[test]
fn write_check_stale_cleanup_and_git_diff_drift_detection() {
    let dir = TempDir::new("drift-git");
    let files = render_default_contracts();
    let out_dir = dir.path().join("generated/contracts");
    assert_eq!(
        write_contracts(&out_dir, &files).expect("write"),
        files.len()
    );
    assert!(check_contracts(&out_dir, &files).expect("check").is_empty());

    fs::write(out_dir.join("stale.ts"), "export type Stale = string;\n").expect("stale");
    assert_eq!(
        check_contracts(&out_dir, &files).expect("stale"),
        vec![DriftEntry {
            file: "stale.ts".to_string(),
            kind: DriftKind::Unexpected
        }]
    );
    write_contracts(&out_dir, &files).expect("clean");
    assert!(!out_dir.join("stale.ts").exists());

    for args in [
        &["init", "-q"][..],
        &["config", "user.email", "test@example.com"],
        &["config", "user.name", "Test"],
        &["add", "."],
        &["commit", "-q", "-m", "initial"],
    ] {
        assert!(git_ok(dir.path(), args));
    }

    let hm_path = out_dir.join("host-mode.ts");
    let orig = fs::read_to_string(&hm_path).expect("read");
    fs::write(
        &hm_path,
        orig.replace("headlessHost", "driftedHeadlessHost"),
    )
    .expect("mutate");

    let (mut out, mut err) = (Vec::new(), Vec::new());
    let out_str = out_dir.display().to_string();
    assert_eq!(
        run_cli(
            &["--out".into(), out_str.clone(), "--check".into()],
            &mut out,
            &mut err
        ),
        1
    );
    assert!(String::from_utf8_lossy(&err).contains("host-mode.ts"));
    assert!(!git_ok(
        dir.path(),
        &["diff", "--exit-code", "--", "generated/contracts"]
    ));

    out.clear();
    err.clear();
    assert_eq!(run_cli(&["--out".into(), out_str], &mut out, &mut err), 0);
    assert!(git_ok(
        dir.path(),
        &["diff", "--exit-code", "--", "generated/contracts"]
    ));

    fs::remove_file(out_dir.join("capabilities.ts")).expect("rm");
    assert_eq!(
        check_contracts(&out_dir, &files).expect("missing"),
        vec![DriftEntry {
            file: "capabilities.ts".to_string(),
            kind: DriftKind::Missing
        }]
    );
}

#[test]
fn cli_and_binary_validation_and_repo_sync() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(run_cli(&[], &mut out, &mut err), 2);
    assert_eq!(run_cli(&["--bogus".into()], &mut out, &mut err), 2);
    assert_eq!(run_cli(&["--help".into()], &mut out, &mut err), 0);

    let dir = TempDir::new("bin-cli");
    let bin = env!("CARGO_BIN_EXE_af-desk-tools");
    let p = dir.path();
    assert!(
        Command::new(bin)
            .args(["gen-ts-contracts", "--out"])
            .arg(p)
            .status()
            .expect("g")
            .success()
    );
    assert!(
        Command::new(bin)
            .args(["gen-ts-contracts", "--out"])
            .arg(p)
            .arg("--check")
            .status()
            .expect("c")
            .success()
    );
    assert_eq!(
        Command::new(bin)
            .arg("no-such-subcommand")
            .output()
            .expect("u")
            .status
            .code(),
        Some(2)
    );

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf();
    let drift = check_contracts(
        &root.join("app/apps/web/src/generated/contracts"),
        &render_default_contracts(),
    )
    .expect("repo check");
    assert!(drift.is_empty(), "{drift:?}");
}
