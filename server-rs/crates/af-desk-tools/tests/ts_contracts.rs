#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_tools::ts_contracts::{
    ContractRegistry, DriftEntry, DriftKind, check_contracts, render_default_contracts, run_cli,
    validate_generated_filename, write_contracts,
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
            "bots.ts",
            "capabilities.ts",
            "constants.ts",
            "feature-discovery.ts",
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
    assert!(hm.contains(
        "export type HostResumeResponse = { ok: true, mode: \"normal\", restarting: true, };"
    ));

    let bots = &files["bots.ts"];
    assert!(bots.contains(
        "export type BotDirectWriteScope = { \"mode\": \"read_only\", reason: BotWriteScopeReason, } | { \"mode\": \"workspace_write\" } | { \"mode\": \"unavailable\", reason: BotWriteScopeReason, blockedBy: string, };"
    ));
    assert!(
        bots.contains("export type BotEffectiveWriteScope = { direct: BotDirectWriteScope, };")
    );
    assert!(bots.contains(
        "export type BotWriteScopeReason = \"as_configured\" | \"repo_tree\" | \"workspace_unverified\";"
    ));

    let caps = &files["capabilities.ts"];
    for cap in CapabilityId::ALL {
        assert!(caps.contains(&format!("\"{}\"", cap.id())), "{}", cap.id());
    }
    assert!(caps.contains("{ \"state\": \"available\" }"));
    assert!(caps.contains("{ \"state\": \"unavailable\", reason: CapabilityUnavailableReason, }"));
    assert!(caps.contains("code: \"capability_unavailable\""));

    let fd = &files["feature-discovery.ts"];
    for needle in [
        "export type DeviceDiscoveryRequest = { deviceId: string, botId: string, conversationId: string, };",
        "export type DeviceDiscoveryResponse = { schema: number, deviceId: string, online: boolean, supportedKinds: Array<DeviceQueryKind>, allowedKinds: Array<DeviceQueryKind>, availableKinds: Array<DeviceQueryKind>, presenceExpiresInMs: number, };",
        "export type DeviceQueryKind = \"calendar_busy\" | \"contact_selected\";",
        "export type FeatureSettingReason = \"disabled\" | \"class_b_off\" | \"lsp_off\" | \"missing_runtime\" | \"unsupported_platform\" | \"release_prerequisite_unmet\";",
        "export type FeatureSettingSource = \"default\" | \"settings\" | \"environment\";",
        "export type FeatureSettingStatus = { requested: boolean, effective: boolean, source: FeatureSettingSource, reason: FeatureSettingReason | null, };",
        "export type FeatureStatusResponse = { schema: number, lspDirectDownload: FeatureSettingStatus, claudeForceLivePreflight: FeatureSettingStatus, claudeSubscriptionVerificationRequired: boolean, };",
        "export type LspInstallMode = \"direct\" | \"manual\" | \"unsupported\" | \"disabled\";",
        "export type LspServerAvailability = { platformSupported: boolean, queryAvailable: boolean, directDownloadEnabled: boolean, installMode: LspInstallMode, unavailableCode: LspUnavailableCode | null, };",
        "export type LspUnavailableCode = \"unsupported_platform\" | \"disabled\" | \"class_b_off\" | \"lsp_off\" | \"missing_runtime\" | \"not_installed\" | \"incompatible\" | \"network_download_not_configured\";",
    ] {
        assert!(fd.contains(needle), "{needle}\n{fd}");
    }

    let settings = &files["settings.ts"];
    assert!(!settings.contains("bigint") && settings.contains("fastExitThresholdMs: number"));
    assert!(settings.contains("export type UiLanguage = \"en\" | \"ko\";"));

    let constants = &files["constants.ts"];
    for needle in [
        "CAPABILITIES_SCHEMA = 1 as const;",
        "CAPABILITY_UNAVAILABLE_CODE = \"capability_unavailable\" as const;",
        "DEVICE_DISCOVERY_SCHEMA = 1 as const;",
        "FEATURE_STATUS_SCHEMA = 1 as const;",
        "MAX_REVIEW_ROUNDS = 3 as const;",
        "RESPONSE_STYLE_MAX_CUSTOM_CHARS = 4000 as const;",
        "RESPONSE_STYLE_PRESETS = [\"default\", \"concise\", \"friendly\", \"custom\", \"none\"] as const;",
    ] {
        assert!(constants.contains(needle), "{needle}");
    }

    let idx = &files["index.ts"];
    for sub in [
        "export type { ",
        "./bots",
        "./capabilities",
        "./feature-discovery",
        "./host-mode",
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

    fs::write(out_dir.join("legacy.ts"), "export type Legacy = string;\n").expect("legacy");
    fs::write(out_dir.join("foreign.ts"), "export const keep = 1;\n").expect("foreign");
    let mut owned_idx = files["index.ts"].clone();
    owned_idx.push_str("export type { Legacy } from \"./legacy\";\n");
    fs::write(out_dir.join("index.ts"), &owned_idx).expect("owned idx");
    assert_eq!(
        check_contracts(&out_dir, &files).expect("unexpected"),
        vec![
            DriftEntry {
                file: "foreign.ts".to_string(),
                kind: DriftKind::Unexpected,
            },
            DriftEntry {
                file: "index.ts".to_string(),
                kind: DriftKind::Modified,
            },
            DriftEntry {
                file: "legacy.ts".to_string(),
                kind: DriftKind::Unexpected,
            },
        ]
    );
    write_contracts(&out_dir, &files).expect("clean owned stale");
    assert!(!out_dir.join("legacy.ts").exists());
    assert_eq!(
        fs::read_to_string(out_dir.join("foreign.ts")).expect("foreign kept"),
        "export const keep = 1;\n"
    );
    fs::remove_file(out_dir.join("foreign.ts")).expect("rm foreign");
    assert!(check_contracts(&out_dir, &files).expect("clean").is_empty());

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

#[test]
fn invalid_filenames_rejected_before_touching_disk() {
    for bad in [
        "",
        ".ts",
        ".hidden.ts",
        "..ts",
        "a..b.ts",
        "C:foo.ts",
        "a/b.ts",
        "a\\b.ts",
        "x\0.ts",
        "bad\"name.ts",
        "plain.js",
    ] {
        assert!(validate_generated_filename(bad).is_err(), "{bad}");
    }
    let dir = TempDir::new("bad-name");
    let target = dir.path().join("never-created");
    let mut map = BTreeMap::new();
    map.insert(
        "a/b.ts".to_string(),
        "export type X = string;\n".to_string(),
    );
    assert!(write_contracts(&target, &map).is_err());
    assert!(!target.exists());
    assert!(check_contracts(&target, &map).is_err());
}

#[test]
#[should_panic(expected = "reserved generated filename")]
fn register_type_rejects_reserved_index_ts() {
    let mut r = ContractRegistry::new();
    r.register_type::<HostMode>("index.ts");
}

#[test]
#[should_panic(expected = "reserved generated filename")]
fn register_type_rejects_reserved_constants_ts() {
    let mut r = ContractRegistry::new();
    r.register_type::<HostMode>("constants.ts");
}

#[test]
fn write_contracts_refuses_unowned_directories_and_non_regular_targets() {
    let files = render_default_contracts();

    let no_index = TempDir::new("unowned-no-idx");
    fs::write(no_index.path().join("hand.ts"), "export const a = 1;\n").expect("hand");
    assert!(write_contracts(no_index.path(), &files).is_err());
    assert_eq!(
        fs::read_to_string(no_index.path().join("hand.ts")).expect("kept"),
        "export const a = 1;\n"
    );

    let custom_barrel = TempDir::new("unowned-barrel");
    fs::write(
        custom_barrel.path().join("index.ts"),
        "export { helper } from \"./helper\";\n",
    )
    .expect("barrel");
    fs::write(
        custom_barrel.path().join("helper.ts"),
        "export const helper = 1;\n",
    )
    .expect("helper");
    assert!(write_contracts(custom_barrel.path(), &files).is_err());
    assert!(custom_barrel.path().join("helper.ts").exists());

    let dir_target = TempDir::new("dir-target");
    write_contracts(dir_target.path(), &files).expect("seed");
    let idx_before = fs::read_to_string(dir_target.path().join("index.ts")).expect("idx");
    fs::remove_file(dir_target.path().join("settings.ts")).expect("rm settings");
    fs::create_dir(dir_target.path().join("settings.ts")).expect("dir settings");
    assert!(write_contracts(dir_target.path(), &files).is_err());
    assert_eq!(
        fs::read_to_string(dir_target.path().join("index.ts")).expect("idx unchanged"),
        idx_before
    );
}

#[test]
fn check_contracts_fails_closed_on_subdir_non_ts_and_invalid_utf8() {
    let dir = TempDir::new("strict-check");
    let files = render_default_contracts();
    write_contracts(dir.path(), &files).expect("seed");

    fs::create_dir(dir.path().join("extra_dir")).expect("subdir");
    fs::write(dir.path().join("notes.txt"), "hi").expect("txt");
    assert_eq!(
        check_contracts(dir.path(), &files).expect("unexpected entries"),
        vec![
            DriftEntry {
                file: "extra_dir".to_string(),
                kind: DriftKind::Unexpected,
            },
            DriftEntry {
                file: "notes.txt".to_string(),
                kind: DriftKind::Unexpected,
            },
        ]
    );
    fs::remove_dir(dir.path().join("extra_dir")).expect("rm subdir");
    fs::remove_file(dir.path().join("notes.txt")).expect("rm txt");

    fs::write(dir.path().join("host-mode.ts"), [0xff, 0xfe]).expect("bad utf8");
    let err = check_contracts(dir.path(), &files).expect_err("invalid utf8 must fail closed");
    assert!(err.contains("UTF-8"), "{err}");
}

#[cfg(unix)]
#[test]
fn symlinks_and_broken_symlinks_are_rejected_fail_closed() {
    use std::os::unix::fs::symlink;

    let dir = TempDir::new("symlinks");
    let files = render_default_contracts();

    let real_out = dir.path().join("real");
    fs::create_dir(&real_out).expect("real");
    let link_out = dir.path().join("link-out");
    symlink(&real_out, &link_out).expect("symlink out");
    let link_out_slash = PathBuf::from(format!("{}/", link_out.display()));
    assert!(write_contracts(&link_out, &files).is_err());
    assert!(write_contracts(&link_out_slash, &files).is_err());
    assert!(check_contracts(&link_out, &files).is_err());
    assert!(check_contracts(&link_out_slash, &files).is_err());

    let broken_out = dir.path().join("broken-out");
    symlink(dir.path().join("missing-target"), &broken_out).expect("broken out");
    assert!(write_contracts(&broken_out, &files).is_err());
    assert!(check_contracts(&broken_out, &files).is_err());

    let seeded = dir.path().join("seeded");
    write_contracts(&seeded, &files).expect("seed");
    let outside = dir.path().join("outside.ts");
    fs::write(&outside, "secret").expect("outside");
    fs::remove_file(seeded.join("host-mode.ts")).expect("rm hm");
    symlink(&outside, seeded.join("host-mode.ts")).expect("symlink target");
    assert!(write_contracts(&seeded, &files).is_err());
    assert!(check_contracts(&seeded, &files).is_err());
    assert_eq!(fs::read_to_string(&outside).expect("untouched"), "secret");

    fs::remove_file(seeded.join("host-mode.ts")).expect("rm hm link");
    symlink(dir.path().join("no-such-file"), seeded.join("dangling.ts")).expect("broken entry");
    assert!(write_contracts(&seeded, &files).is_err());
    assert!(check_contracts(&seeded, &files).is_err());
}

#[test]
fn delegation_request_id_namespace_matches_the_contracts_package() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf();
    let schemas = fs::read_to_string(root.join("app/packages/contracts/src/bots/schemas.ts"))
        .expect("read contracts schemas");
    let declared = schemas
        .lines()
        .find_map(|line| {
            line.strip_prefix("export const AF_DELEGATION_REQUEST_ID_NAMESPACE = \"")
                .and_then(|rest| rest.split('"').next())
        })
        .expect("namespace declared in contracts package");
    assert_eq!(declared, af_protocol::AF_DELEGATION_REQUEST_ID_NAMESPACE);
}
