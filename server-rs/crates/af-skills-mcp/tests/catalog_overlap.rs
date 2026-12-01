#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use af_skill_bundle::tree::compute_desk_body_v1;
use af_skills_mcp::overlap::{
    ALLOWLIST_SCHEMA_VERSION, AllowlistEntry, DEFAULT_OVERLAP_THRESHOLD, McpToolRecord,
    OverlapAllowlist, OverlapConfig, OverlapKind, OverlapReport, SkillRecord, check_overlap,
    desk_skills_mcp_tools, load_skills_from_dir, parse_allowlist_str, parse_mcp_catalog_str,
};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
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
    let tmp = TempDirGuard::new("norm-name");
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
        "QA_Summary",
        "Inspect billing invoices and cost anomalies across cloud accounts.",
        "# Billing Audit\nInspect monthly cloud cost deltas.",
    );

    let skills = load_skills_from_dir(tmp.path()).expect("load temp skills");
    let report = check_overlap(&skills, &[], &OverlapConfig::default()).expect("check overlap");
    assert!(!report.passed);
    assert!(
        report
            .violations
            .iter()
            .any(|v| v.kind == OverlapKind::NormalizedNameCollision),
        "Expected NormalizedNameCollision violation, got {:?}",
        report.violations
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
    };

    let report = check_overlap(&skills, &[], &config).expect("check overlap");
    assert!(!report.passed, "Unlisted Postgres overlap must still fail");
    assert_eq!(report.allowlisted.len(), 1);
    assert_eq!(
        report.allowlisted[0].finding.kind,
        OverlapKind::HighDescriptionOverlap
    );
    assert_eq!(report.violations.len(), 1);
    assert_eq!(report.violations[0].left, "sql-query-tune");
    assert_eq!(report.violations[0].right, "postgres-plan-tune");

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
fn multiple_versions_of_same_skill_do_not_self_collide() {
    let tmp = TempDirGuard::new("multi-ver");
    let body = "# QA Summary\nReport Android and iOS status cleanly.";
    write_skill(
        tmp.path(),
        "qa-summary",
        "1.0.0",
        "qa-summary",
        "Summarize QA request verdicts for Android and iOS.",
        body,
    );
    write_skill(
        tmp.path(),
        "qa-summary",
        "1.1.0",
        "qa-summary",
        "Summarize QA request verdicts for Android and iOS.",
        body,
    );

    let skills = load_skills_from_dir(tmp.path()).expect("load multi-version skills");
    let report = check_overlap(&skills, &[], &OverlapConfig::default()).expect("check overlap");
    assert!(
        report.passed,
        "Multiple immutable versions of one skill must not self-collide: {:?}",
        report.violations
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
    assert!(
        !fail_out.status.success(),
        "Expected non-zero exit code on overlapping catalog"
    );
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
