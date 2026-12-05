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

#[test]
fn duplicate_skill_id_fails() {
    let skills = vec![
        sample_skill(
            "qa-summary",
            "1.0.0",
            "qa-summary",
            "Summarize QA request status across Android and iOS platforms.",
            "Body alpha instructions for QA summaries.",
        ),
        sample_skill(
            "qa-summary",
            "1.0.0",
            "qa-summary",
            "Inspect database migrations and verify schema rollback paths.",
            "Body beta instructions for database migrations.",
        ),
    ];
    let report = check_overlap(&skills, &[], &OverlapConfig::default()).expect("check overlap");
    assert!(!report.passed);
    assert!(
        report
            .violations
            .iter()
            .any(|v| v.kind == OverlapKind::DuplicateSkillId),
        "Expected DuplicateSkillId violation, got {:?}",
        report.violations
    );
}

#[test]
fn normalized_skill_name_collision_fails() {
    let tmp = TempDirGuard::new("norm-id");
    write_skill(
        tmp.path(),
        "qa-summary",
        "1.0.0",
        "qa-summary",
        "Summarize QA request status across platforms.",
        "# QA Summary\nReport Android and iOS status cleanly.",
    );
    write_skill(
        tmp.path(),
        "qa_summary",
        "1.0.0",
        "billing-audit",
        "Inspect billing invoices and cost anomalies across cloud accounts.",
        "# Billing Audit\nInspect monthly cloud cost deltas.",
    );

    let disk_skills = load_skills_from_dir(tmp.path()).expect("load temp skills");
    let disk_report =
        check_overlap(&disk_skills, &[], &OverlapConfig::default()).expect("check disk overlap");
    assert!(!disk_report.passed);
    assert!(
        disk_report
            .violations
            .iter()
            .any(|v| v.kind == OverlapKind::NormalizedNameCollision),
        "Expected NormalizedNameCollision for qa-summary vs qa_summary, got {:?}",
        disk_report.violations
    );

    let mem_skills = vec![
        sample_skill(
            "alpha",
            "1.0.0",
            "qa-summary",
            "Summarize QA status for Android.",
            "# Alpha\nSummarize Android QA.",
        ),
        sample_skill(
            "beta",
            "1.0.0",
            "QA_Summary",
            "Inspect cloud IAM policies.",
            "# Beta\nInspect IAM permissions.",
        ),
    ];
    let mem_report =
        check_overlap(&mem_skills, &[], &OverlapConfig::default()).expect("check mem overlap");
    assert!(!mem_report.passed);
    assert!(
        mem_report
            .violations
            .iter()
            .any(|v| v.kind == OverlapKind::NormalizedNameCollision),
        "Expected NormalizedNameCollision for qa-summary vs QA_Summary, got {:?}",
        mem_report.violations
    );
}

#[test]
fn duplicate_frontmatter_name_across_distinct_ids_fails() {
    let tmp = TempDirGuard::new("dup-name");
    write_skill(
        tmp.path(),
        "alpha-skill",
        "1.0.0",
        "shared-name",
        "Audit Kubernetes pod security policies.",
        "# Alpha\nAudit pod security contexts.",
    );
    write_skill(
        tmp.path(),
        "beta-skill",
        "1.0.0",
        "shared-name",
        "Format SQL query execution plans for Postgres.",
        "# Beta\nInspect Postgres EXPLAIN output.",
    );

    let skills = load_skills_from_dir(tmp.path()).expect("load temp skills");
    let report = check_overlap(&skills, &[], &OverlapConfig::default()).expect("check overlap");
    assert!(!report.passed);
    assert!(
        report
            .violations
            .iter()
            .any(|v| v.kind == OverlapKind::DuplicateSkillName),
        "Expected DuplicateSkillName violation, got {:?}",
        report.violations
    );
}

#[test]
fn duplicate_body_hash_fails() {
    let shared_body =
        "# Shared Workflow\n1. Inspect diff.\n2. Run unit tests.\n3. Report findings.";
    let skills = vec![
        sample_skill(
            "review-alpha",
            "1.0.0",
            "review-alpha",
            "Audit frontend React components for hydration issues.",
            shared_body,
        ),
        sample_skill(
            "review-beta",
            "1.0.0",
            "review-beta",
            "Inspect Rust workspace Cargo lockfiles for supply chain risks.",
            shared_body,
        ),
    ];

    let report = check_overlap(&skills, &[], &OverlapConfig::default()).expect("check overlap");
    assert!(!report.passed);
    assert!(
        report
            .violations
            .iter()
            .any(|v| v.kind == OverlapKind::DuplicateBodyHash),
        "Expected DuplicateBodyHash violation, got {:?}",
        report.violations
    );
}

#[test]
fn high_description_overlap_fails_with_score_and_shared_triggers() {
    let skills = vec![
        sample_skill(
            "pr-security-review",
            "1.0.0",
            "pr-security-review",
            "Review pull requests for security vulnerabilities, coding standards, and regression risks.",
            "# Security Review\nCheck auth, secrets, and input validation.",
        ),
        sample_skill(
            "code-security-audit",
            "1.0.0",
            "code-security-audit",
            "Review pull requests for security vulnerabilities, coding standards, and architectural regressions.",
            "# Code Audit\nRun static analysis and verify privilege boundaries.",
        ),
    ];

    let report = check_overlap(&skills, &[], &OverlapConfig::default()).expect("check overlap");
    assert!(!report.passed);
    let finding = report
        .violations
        .iter()
        .find(|v| v.kind == OverlapKind::HighDescriptionOverlap)
        .expect("expected HighDescriptionOverlap finding");
    assert_eq!(finding.left, "code-security-audit@1.0.0");
    assert_eq!(finding.right, "pr-security-review@1.0.0");
    assert!(
        finding.score.expect("score") >= DEFAULT_OVERLAP_THRESHOLD,
        "Expected score >= {DEFAULT_OVERLAP_THRESHOLD}, got {:?}",
        finding.score
    );
    assert!(
        finding.shared_triggers.contains(&"security".to_string())
            && finding.shared_triggers.contains(&"pull".to_string()),
        "Expected shared trigger tokens, got {:?}",
        finding.shared_triggers
    );
}

#[test]
fn korean_description_overlap_fails_with_shared_triggers() {
    let skills = vec![
        sample_skill(
            "qa-summary",
            "1.0.0",
            "qa-summary",
            "QA 요청 결과를 읽기 전용으로 조회해 플랫폼별 상태와 전체 판정을 요약합니다.",
            "# QA 요약\n플랫폼별 최신 시도 판정을 분리 보고합니다.",
        ),
        sample_skill(
            "qa-report-viewer",
            "1.0.0",
            "qa-report-viewer",
            "QA 요청 결과를 읽기 전용으로 조회해 플랫폼별 상태와 전체 판정 리포트를 요약합니다.",
            "# QA 리포트 조회\n안드로이드와 iOS 리포트를 정리합니다.",
        ),
    ];

    let report = check_overlap(&skills, &[], &OverlapConfig::default()).expect("check overlap");
    assert!(!report.passed);
    let finding = report
        .violations
        .iter()
        .find(|v| v.kind == OverlapKind::HighDescriptionOverlap)
        .expect("expected Korean HighDescriptionOverlap finding");
    assert!(finding.score.expect("score") >= DEFAULT_OVERLAP_THRESHOLD);
    assert!(
        finding.shared_triggers.contains(&"플랫폼별".to_string())
            && finding.shared_triggers.contains(&"결과를".to_string()),
        "Expected Korean shared triggers, got {:?}",
        finding.shared_triggers
    );
}

#[test]
fn overlapping_mcp_tool_name_and_description_fail() {
    let mut tools = desk_skills_mcp_tools().expect("built-in tools");
    let candidate_json = r#"{
        "servers": [
            {
                "server": "candidate-mcp",
                "tools": [
                    {
                        "name": "skills-list",
                        "description": "Display workspace telemetry charts."
                    },
                    {
                        "name": "fetch_skill_document",
                        "description": "Fetch verified immutable SKILL.md content by exact URI or skill identifier."
                    }
                ]
            }
        ]
    }"#;
    let mut candidate_tools =
        parse_mcp_catalog_str(candidate_json, "candidate").expect("parse candidate catalog");
    tools.append(&mut candidate_tools);

    let report = check_overlap(&[], &tools, &OverlapConfig::default()).expect("check overlap");
    assert!(!report.passed);
    assert!(
        report
            .violations
            .iter()
            .any(|v| v.kind == OverlapKind::NormalizedMcpToolNameCollision),
        "Expected NormalizedMcpToolNameCollision, got {:?}",
        report.violations
    );
    assert!(
        report
            .violations
            .iter()
            .any(|v| v.kind == OverlapKind::HighMcpToolDescriptionOverlap),
        "Expected HighMcpToolDescriptionOverlap, got {:?}",
        report.violations
    );
}

#[test]
fn mcp_skill_name_collision_fails() {
    let skills = vec![sample_skill(
        "skills-list",
        "1.0.0",
        "skills-list",
        "Generate weekly engineering standup notes from commit history.",
        "# Standup Notes\nCollect merged PR titles.",
    )];
    let tools = desk_skills_mcp_tools().expect("built-in tools");

    let report = check_overlap(&skills, &tools, &OverlapConfig::default()).expect("check overlap");
    assert!(!report.passed);
    let finding = report
        .violations
        .iter()
        .find(|v| v.kind == OverlapKind::McpSkillNameCollision)
        .expect("expected McpSkillNameCollision");
    assert_eq!(finding.right, "skills-list@1.0.0");
}

#[test]
fn overlapping_mcp_tool_against_existing_skill_fails() {
    let skills = vec![sample_skill(
        "qa-summary",
        "1.0.0",
        "qa-summary",
        "Query QA request status read-only and summarize Android and iOS verdicts.",
        "# QA Summary\nSummarize read-only QA verdicts.",
    )];
    let tools = vec![McpToolRecord {
        server: "qa-mcp".to_string(),
        name: "qa_summary_fetch".to_string(),
        description:
            "Query QA request status read-only and summarize Android and iOS verdict reports."
                .to_string(),
    }];

    let report = check_overlap(&skills, &tools, &OverlapConfig::default()).expect("check overlap");
    assert!(!report.passed);
    assert!(
        report
            .violations
            .iter()
            .any(|v| v.kind == OverlapKind::McpSkillDescriptionOverlap),
        "Expected McpSkillDescriptionOverlap, got {:?}",
        report.violations
    );
}

#[test]
fn revoked_latest_release_is_skipped_for_overlap_pairs_but_kept_in_all_releases() {
    let tmp = TempDirGuard::new("revoked-select");
    write_skill(
        tmp.path(),
        "release-helper",
        "1.9.0",
        "release-helper",
        "Prepare changelogs and release tags for mobile builds.",
        "# Release Helper 1.9.0\nTag releases cleanly.",
    );
    write_skill(
        tmp.path(),
        "release-helper",
        "1.10.0",
        "release-helper",
        "List verified immutable desk skills and their metadata entries.",
        "# Release Helper 1.10.0\nInspect verified immutable desk skills.",
    );

    let skills = load_skills_from_dir(tmp.path()).expect("load skills");
    let tools = desk_skills_mcp_tools().expect("built-in tools");
    let config = OverlapConfig {
        revoked: [("release-helper".to_string(), "1.10.0".to_string())].into(),
        ..OverlapConfig::default()
    };
    let report = check_overlap(&skills, &tools, &config).expect("check overlap");
    assert!(report.passed, "{:?}", report.violations);
    let latest: Vec<&str> = report
        .latest_releases
        .iter()
        .map(|r| r.version.as_str())
        .collect();
    assert_eq!(latest, vec!["1.9.0"]);
    assert_eq!(report.all_releases.len(), 2);
}

#[test]
fn semver_multi_version_selects_highest_version_over_lexicographic() {
    let tmp = TempDirGuard::new("semver-select");
    write_skill(
        tmp.path(),
        "release-helper",
        "1.9.0",
        "release-helper",
        "Prepare changelogs and release tags for mobile builds.",
        "# Release Helper 1.9.0\nTag releases cleanly.",
    );
    write_skill(
        tmp.path(),
        "release-helper",
        "1.10.0",
        "release-helper",
        "List verified immutable desk skills and their metadata entries.",
        "# Release Helper 1.10.0\nInspect verified immutable desk skills.",
    );

    let skills = load_skills_from_dir(tmp.path()).expect("load semver skills");
    let tools = desk_skills_mcp_tools().expect("built-in tools");
    let report = check_overlap(&skills, &tools, &OverlapConfig::default()).expect("check overlap");
    assert!(!report.passed, "1.10.0 must be selected over 1.9.0");
    assert_eq!(report.skills_checked, 1);
    let all_versions: Vec<&str> = report
        .all_releases
        .iter()
        .map(|r| r.version.as_str())
        .collect();
    assert_eq!(all_versions, vec!["1.9.0", "1.10.0"]);
    let latest_versions: Vec<&str> = report
        .latest_releases
        .iter()
        .map(|r| r.version.as_str())
        .collect();
    assert_eq!(latest_versions, vec!["1.10.0"]);
    let finding = report
        .violations
        .iter()
        .find(|v| v.kind == OverlapKind::McpSkillDescriptionOverlap)
        .expect("expected McpSkillDescriptionOverlap on 1.10.0");
    assert_eq!(finding.right, "release-helper@1.10.0");
}

#[test]
fn same_skill_id_with_changed_name_across_versions_does_not_self_collide() {
    let tmp = TempDirGuard::new("lineage-rename");
    write_skill(
        tmp.path(),
        "qa-summary",
        "1.0.0",
        "qa-summary",
        "Summarize QA request verdicts for Android and iOS.",
        "# QA Summary\nReport Android and iOS status cleanly.",
    );
    write_skill(
        tmp.path(),
        "qa-summary",
        "2.0.0",
        "qa-verdict-summary",
        "Summarize QA request verdicts for Android and iOS.",
        "# QA Summary\nReport Android and iOS status cleanly.",
    );

    let skills = load_skills_from_dir(tmp.path()).expect("load lineage skills");
    let report = check_overlap(&skills, &[], &OverlapConfig::default()).expect("check overlap");
    assert!(
        report.passed,
        "Versions of the same skill ID lineage must not self-collide even after a name change: {:?}",
        report.violations
    );
    assert_eq!(report.skills_checked, 1);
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
fn allowlist_permits_sibling_pair_while_catching_unlisted_overlap() {
    let skills = vec![
        sample_skill(
            "react-web-audit",
            "1.0.0",
            "react-web-audit",
            "Audit React rendering performance, hydration boundaries, and hook dependencies.",
            "# React Web Audit\nCheck Next.js server/client boundaries.",
        ),
        sample_skill(
            "react-native-audit",
            "1.0.0",
            "react-native-audit",
            "Audit React rendering performance, hydration boundaries, and hook dependencies on mobile.",
            "# React Native Audit\nCheck Hermes JS thread and Fabric frames.",
        ),
        sample_skill(
            "sql-query-tune",
            "1.0.0",
            "sql-query-tune",
            "Analyze PostgreSQL slow queries, index plans, and table lock contention.",
            "# SQL Query Tune\nInspect EXPLAIN ANALYZE.",
        ),
        sample_skill(
            "postgres-plan-tune",
            "1.0.0",
            "postgres-plan-tune",
            "Analyze PostgreSQL slow queries, index plans, and table lock contention bottlenecks.",
            "# Postgres Plan Tune\nInspect sequential scans.",
        ),
    ];

    let allowlist = OverlapAllowlist {
        schema: ALLOWLIST_SCHEMA_VERSION,
        entries: vec![AllowlistEntry {
            kind: OverlapKind::HighDescriptionOverlap,
            left: "react-native-audit".to_string(),
            right: "react-web-audit".to_string(),
            rationale: "Intentional platform-specific sibling skills (web vs React Native)."
                .to_string(),
        }],
    };
    let config = OverlapConfig {
        threshold: DEFAULT_OVERLAP_THRESHOLD,
        allowlist: Some(allowlist),
        ..OverlapConfig::default()
    };

    let report = check_overlap(&skills, &[], &config).expect("check overlap");
    assert!(!report.passed, "Unlisted Postgres overlap must still fail");
    assert_eq!(report.allowlisted.len(), 1);
    assert_eq!(
        report.allowlisted[0].finding.kind,
        OverlapKind::HighDescriptionOverlap
    );
    assert_eq!(report.violations.len(), 1);
    assert_eq!(report.violations[0].left, "postgres-plan-tune@1.0.0");
    assert_eq!(report.violations[0].right, "sql-query-tune@1.0.0");

    let clean_pair_only =
        check_overlap(&skills[..2], &[], &config).expect("check allowlisted pair");
    assert!(
        clean_pair_only.passed,
        "Documented sibling pair alone should pass"
    );
    assert_eq!(clean_pair_only.allowlisted.len(), 1);
}

#[test]
fn allowlist_schema_rejects_empty_rationale_and_hard_collisions() {
    let empty_rationale = r#"{
        "schema": 1,
        "entries": [
            {
                "kind": "high_description_overlap",
                "left": "a",
                "right": "b",
                "rationale": "   "
            }
        ]
    }"#;
    assert!(
        parse_allowlist_str(empty_rationale).is_err(),
        "Empty rationale must be rejected"
    );

    let hard_collision = r#"{
        "schema": 1,
        "entries": [
            {
                "kind": "duplicate_mcp_tool_name",
                "left": "a:foo",
                "right": "b:foo",
                "rationale": "Trying to waive a hard duplicate tool name."
            }
        ]
    }"#;
    assert!(
        parse_allowlist_str(hard_collision).is_err(),
        "Hard duplicate_mcp_tool_name cannot be allowlisted"
    );
}

#[test]
fn cli_check_overlap_exits_zero_on_clean_and_nonzero_on_collision() {
    let bin = env!("CARGO_BIN_EXE_desk-skills");
    let tmp = TempDirGuard::new("cli-e2e");

    write_skill(
        tmp.path(),
        "deploy-guard",
        "1.0.0",
        "deploy-guard",
        "Validate Kubernetes deployment manifests before cluster rollout.",
        "# Deploy Guard\nCheck replica counts and readiness probes.",
    );
    write_skill(
        tmp.path(),
        "sql-linter",
        "1.0.0",
        "sql-linter",
        "Check SQL migration files for locking ALTER TABLE statements.",
        "# SQL Linter\nReject unindexed foreign keys and table rewrites.",
    );

    let ok_out = Command::new(bin)
        .args([
            "check-overlap",
            "--skills-root",
            tmp.path().to_str().expect("utf8 path"),
            "--format",
            "json",
        ])
        .output()
        .expect("run desk-skills check-overlap");
    assert!(
        ok_out.status.success(),
        "Expected exit 0 on clean catalog, stderr: {}",
        String::from_utf8_lossy(&ok_out.stderr)
    );
    let ok_report: OverlapReport =
        serde_json::from_slice(&ok_out.stdout).expect("parse JSON report");
    assert!(ok_report.passed);
    assert_eq!(ok_report.skills_checked, 2);

    write_skill(
        tmp.path(),
        "deploy-validator",
        "1.0.0",
        "deploy-validator",
        "Validate Kubernetes deployment manifests before cluster rollout execution.",
        "# Deploy Guard\nCheck replica counts and readiness probes.",
    );

    let fail_out = Command::new(bin)
        .args([
            "check-overlap",
            "--skills-root",
            tmp.path().to_str().expect("utf8 path"),
            "--format",
            "json",
        ])
        .output()
        .expect("run desk-skills check-overlap negative");
    assert_eq!(fail_out.status.code(), Some(1));
    let fail_report: OverlapReport =
        serde_json::from_slice(&fail_out.stdout).expect("parse failing JSON report");
    assert!(!fail_report.passed);
    assert!(
        fail_report
            .violations
            .iter()
            .any(|v| v.kind == OverlapKind::DuplicateBodyHash)
    );
    assert!(
        fail_report
            .violations
            .iter()
            .any(|v| v.kind == OverlapKind::HighDescriptionOverlap)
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
