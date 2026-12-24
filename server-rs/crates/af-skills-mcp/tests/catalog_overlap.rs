#![forbid(unsafe_code)]

use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

use af_skill_bundle::tree::compute_desk_body_v1;
use af_skills_mcp::overlap::{
    ALLOWLIST_SCHEMA_VERSION, AllowlistEntry, DEFAULT_OVERLAP_THRESHOLD, McpToolRecord,
    OverlapAllowlist, OverlapConfig, OverlapKind, OverlapReport, SkillRecord, check_overlap,
    compare_semver, desk_skills_mcp_tools, load_skills_from_dir, parse_allowlist_str,
    parse_mcp_catalog_str,
};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, AtomicOrdering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "af-skills-overlap-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp test dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_skill(root: &Path, id: &str, version: &str, name: &str, desc: &str, body: &str) {
    let dir = root.join(id).join(version);
    fs::create_dir_all(&dir).expect("create skill dir");
    let content = format!(
        "---\nname: {name}\ndescription: {desc}\nlicense: MIT\nmetadata:\n  version: \"{version}\"\n---\n\n{body}\n"
    );
    fs::write(dir.join("SKILL.md"), content).expect("write SKILL.md");
}

fn sample_skill(id: &str, version: &str, name: &str, desc: &str, body: &str) -> SkillRecord {
    let (body_sha256, _) = compute_desk_body_v1(body.trim());
    SkillRecord {
        id: id.to_string(),
        version: version.to_string(),
        name: name.to_string(),
        description: desc.to_string(),
        body_sha256,
        source_path: format!("{id}/{version}/SKILL.md"),
    }
}

fn repo_skills_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../skills/desk")
}

#[test]
fn current_repo_catalog_passes() {
    let skills = load_skills_from_dir(&repo_skills_root()).expect("load repo skills/desk");
    assert!(
        !skills.is_empty(),
        "skills/desk must contain at least one skill"
    );
    let mcp_tools = desk_skills_mcp_tools().expect("load built-in desk-skills MCP tools");
    let report =
        check_overlap(&skills, &mcp_tools, &OverlapConfig::default()).expect("run overlap check");
    assert!(
        report.passed,
        "Current repo catalog should pass overlap check, got violations: {:?}",
        report.violations
    );
    assert!(report.violations.is_empty());
}

#[test]
fn compare_semver_precedence_rules() {
    assert_eq!(compare_semver("1.10.0", "1.9.0"), Ordering::Greater);
    assert_eq!(compare_semver("1.0.0", "1.0.0-rc.1"), Ordering::Greater);
    assert_eq!(
        compare_semver("1.0.0-alpha.10", "1.0.0-alpha.2"),
        Ordering::Greater
    );
    assert_eq!(compare_semver("2.0.0", "1.99.99"), Ordering::Greater);
}

#[cfg(unix)]
#[test]
fn symlink_inside_skills_root_is_rejected() {
    let tmp = TempDirGuard::new("symlink-reject");
    let outside = TempDirGuard::new("symlink-target");
    write_skill(
        outside.path(),
        "external-skill",
        "1.0.0",
        "external-skill",
        "External skill outside skills root.",
        "# External\nMust not be followed.",
    );
    std::os::unix::fs::symlink(
        outside.path().join("external-skill"),
        tmp.path().join("linked-skill"),
    )
    .expect("create symlink");

    let err = load_skills_from_dir(tmp.path()).expect_err("symlink must be rejected");
    assert!(
        err.contains("Symlink is not allowed"),
        "Expected symlink rejection error, got: {err}"
    );
}

#[test]
fn cli_help_exits_zero_usage_exits_two_and_runtime_error_exits_one() {
    let bin = env!("CARGO_BIN_EXE_desk-skills");

    let help_out = Command::new(bin)
        .args(["check-overlap", "--help"])
        .output()
        .expect("run --help");
    assert_eq!(help_out.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&help_out.stdout).contains("desk-skills check-overlap"),
        "Help text must be written to stdout"
    );

    let usage_out = Command::new(bin)
        .args(["check-overlap", "--threshold", "2.5"])
        .output()
        .expect("run bad threshold");
    assert_eq!(usage_out.status.code(), Some(2));

    let tmp = TempDirGuard::new("cli-runtime-err");
    write_skill(
        tmp.path(),
        "clean-skill",
        "1.0.0",
        "clean-skill",
        "Validate database connection pools before deploy.",
        "# Pool Check\nVerify idle timeout settings.",
    );
    let bad_allowlist = tmp.path().join("bad-allowlist.json");
    fs::write(&bad_allowlist, "{ invalid json").expect("write malformed allowlist");

    let err_out = Command::new(bin)
        .args([
            "check-overlap",
            "--skills-root",
            tmp.path().to_str().expect("utf8 path"),
            "--allowlist",
            bad_allowlist.to_str().expect("utf8 path"),
        ])
        .output()
        .expect("run bad allowlist");
    assert_eq!(err_out.status.code(), Some(1));
}
