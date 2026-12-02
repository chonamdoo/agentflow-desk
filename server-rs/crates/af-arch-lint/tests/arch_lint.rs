#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_adr_lint::diff::DiffSource;
use af_arch_lint::adapter::{
    AdapterInvocation, GraphEdge, GraphPayload, run_check_adapter, run_graph_adapter,
};
use af_arch_lint::backtest::{
    BacktestOptions, DismissalStats, compute_recommended_mode, run_backtest,
};
use af_arch_lint::baseline::{ArchBaseline, BaselineEntry, parse_baseline_json};
use af_arch_lint::bootstrap::{build_bootstrap_plan, write_bootstrap_files};
use af_arch_lint::check::{CheckOptions, run_check};
use af_arch_lint::graph::evaluate_graph_rule;
use af_arch_lint::meta_guard::META_WEAKENED_RULE_ID;
use af_arch_lint::schema::{
    ArchRulesConfig, GraphPolicy, RULES_SCHEMA_VERSION, RepoConfig, RuleConfig, RuleFixtures,
    RuleKind, RuleMode, validate_config,
};
use af_arch_lint::toml_io::{parse_rules_toml, serialize_rules_toml};

static SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-arch-lint-{label}-{}-{n}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write_executable(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    fs::write(path, body).expect("write script");
    let mut perms = fs::metadata(path).expect("meta").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod");
}

fn run_git(repo: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

fn init_git_repo(repo: &Path) {
    run_git(repo, &["init", "-b", "main"]);
    run_git(repo, &["config", "user.name", "Test User"]);
    run_git(repo, &["config", "user.email", "test@example.com"]);
}

#[test]
fn toml_roundtrip_is_deterministic_and_rejects_invalid_graph_rules() {
    let mut r1 = RuleConfig::new_base(
        "domain-no-adapters",
        RuleKind::GraphAdapter,
        RuleMode::Blocking,
    );
    r1.command = vec![".agent-flow/checks/graph.sh".to_string()];
    r1.graph_policy = Some(GraphPolicy::LayerDeny);
    r1.from_modules = vec![":domain".to_string()];
    r1.deny_targets = vec![":adapters".to_string(), ":api".to_string()];
    r1.transitive = true;
    r1.fixtures = RuleFixtures {
        positive: ".agent-flow/fixtures/g/pos".to_string(),
        negative: ".agent-flow/fixtures/g/neg".to_string(),
    };

    let cfg = ArchRulesConfig {
        schema_version: RULES_SCHEMA_VERSION.to_string(),
        repo: RepoConfig {
            default_branch: "main".to_string(),
            baseline_file: ".agent-flow/arch-baseline.json".to_string(),
            exclude_globs: vec!["**/target/**".to_string(), "**/build/**".to_string()],
        },
        rules: vec![r1],
    };

    validate_config(&cfg).expect("valid config");
    let toml1 = serialize_rules_toml(&cfg);
    let parsed = parse_rules_toml(&toml1).expect("parse toml");
    let toml2 = serialize_rules_toml(&parsed);
    assert_eq!(toml1, toml2);

    let mut bad_no_adapter = RuleConfig::new_base(
        "bad-graph",
        RuleKind::DiffTokenRatchet,
        RuleMode::Blocking,
    );
    bad_no_adapter.tokens = vec!["foo".to_string()];
    bad_no_adapter.graph_policy = Some(GraphPolicy::LayerDeny);
    let bad_cfg = ArchRulesConfig {
        schema_version: RULES_SCHEMA_VERSION.to_string(),
        repo: RepoConfig::default(),
        rules: vec![bad_no_adapter],
    };
    let err = validate_config(&bad_cfg).expect_err("must reject graph fields without graph_adapter");
    assert_eq!(err.code, "unsupported_without_graph_adapter");

    let mut bad_escape = RuleConfig::new_base("escape", RuleKind::CheckAdapter, RuleMode::Blocking);
    bad_escape.command = vec!["../outside.sh".to_string()];
    bad_escape.fixtures = RuleFixtures {
        positive: "a".to_string(),
        negative: "b".to_string(),
    };
    let bad_escape_cfg = ArchRulesConfig {
        schema_version: RULES_SCHEMA_VERSION.to_string(),
        repo: RepoConfig::default(),
        rules: vec![bad_escape],
    };
    let err2 = validate_config(&bad_escape_cfg).expect_err("must reject path traversal");
    assert_eq!(err2.code, "adapter_path_not_contained");
}

#[test]
fn language_agnostic_graph_evaluator_handles_transitive_cycles_and_entries() {
    let payload = GraphPayload {
        schema_version: "af-arch-graph/1".to_string(),
        nodes: vec![
            ":domain".to_string(),
            ":shared".to_string(),
            ":adapters".to_string(),
            "features/auth/internal/secret".to_string(),
            "features/auth/index".to_string(),
            "pages/home".to_string(),
        ],
        edges: vec![
            GraphEdge {
                from: ":domain".to_string(),
                to: ":shared".to_string(),
                file: "domain/build.gradle.kts".to_string(),
                line: 10,
            },
            GraphEdge {
                from: ":shared".to_string(),
                to: ":adapters".to_string(),
                file: "shared/build.gradle.kts".to_string(),
                line: 12,
            },
            GraphEdge {
                from: ":adapters".to_string(),
                to: ":domain".to_string(),
                file: "adapters/build.gradle.kts".to_string(),
                line: 8,
            },
            GraphEdge {
                from: "pages/home".to_string(),
                to: "features/auth/internal/secret".to_string(),
                file: "web/src/pages/home.ts".to_string(),
                line: 3,
            },
            GraphEdge {
                from: "pages/home".to_string(),
                to: "features/auth/index".to_string(),
                file: "web/src/pages/home.ts".to_string(),
                line: 4,
            },
        ],
    };

    let mut layer_rule =
        RuleConfig::new_base("layer-check", RuleKind::GraphAdapter, RuleMode::Blocking);
    layer_rule.graph_policy = Some(GraphPolicy::LayerDeny);
    layer_rule.from_modules = vec![":domain".to_string()];
    layer_rule.deny_targets = vec![":adapters".to_string()];
    layer_rule.transitive = true;

    let trans_hits = evaluate_graph_rule(&layer_rule, &payload);
    assert_eq!(trans_hits.len(), 1);
    assert_eq!(trans_hits[0].fingerprint, "layer_deny::domain->:adapters");
    assert!(trans_hits[0].message.contains(":domain -> :shared -> :adapters"));

    layer_rule.transitive = false;
    assert!(evaluate_graph_rule(&layer_rule, &payload).is_empty());

    let mut cycle_rule =
        RuleConfig::new_base("no-cycles", RuleKind::GraphAdapter, RuleMode::Blocking);
    cycle_rule.graph_policy = Some(GraphPolicy::NoCycles);
    let cycle_hits = evaluate_graph_rule(&cycle_rule, &payload);
    assert_eq!(cycle_hits.len(), 1);
    assert_eq!(
        cycle_hits[0].fingerprint,
        "cycle::adapters->:domain->:shared->:adapters"
    );

    let mut entry_rule =
        RuleConfig::new_base("barrel-only", RuleKind::GraphAdapter, RuleMode::Blocking);
    entry_rule.graph_policy = Some(GraphPolicy::AllowedEntries);
    entry_rule.deny_targets = vec!["features/*/**".to_string()];
    entry_rule.allowed_entries = vec!["features/*/index".to_string()];
    let entry_hits = evaluate_graph_rule(&entry_rule, &payload);
    assert_eq!(entry_hits.len(), 1);
    assert_eq!(
        entry_hits[0].fingerprint,
        "allowed_entries:pages/home->features/auth/internal/secret"
    );
}

#[test]
fn adapter_security_rejects_symlinks_scrubs_secrets_and_enforces_timeout() {
    let dir = temp_dir("adapter-sec");
    let checks = dir.join(".agent-flow/checks");
    fs::create_dir_all(&checks).expect("checks dir");

    let outside = temp_dir("outside-script");
    let outside_sh = outside.join("evil.sh");
    write_executable(
        &outside_sh,
        "#!/bin/sh\necho '{\"schemaVersion\":\"af-arch-check/1\",\"violations\":[]}'\n",
    );
    let sym = checks.join("linked.sh");
    symlink(&outside_sh, &sym).expect("symlink");

    let sym_err = run_check_adapter(&AdapterInvocation {
        repo_root: &dir,
        target_dir: &dir,
        rule_id: "sym",
        run_mode: "check",
        command: &[".agent-flow/checks/linked.sh".to_string()],
        timeout_sec: 5,
    })
    .expect_err("symlink must be rejected");
    assert_eq!(sym_err.code, "symlink_rejected");

    let env_probe = checks.join("env-probe.sh");
    write_executable(
        &env_probe,
        "#!/bin/sh\nif [ -n \"${AWS_SECRET_ACCESS_KEY:-}\" ] || [ -n \"${OPENAI_API_KEY:-}\" ]; then\n  echo '{\"schemaVersion\":\"af-arch-check/1\",\"violations\":[{\"ruleId\":\"env\",\"path\":\"x\",\"line\":1,\"message\":\"leaked\"}]}'\nelse\n  echo '{\"schemaVersion\":\"af-arch-check/1\",\"violations\":[]}'\nfi\n",
    );
    let env_payload = run_check_adapter(&AdapterInvocation {
        repo_root: &dir,
        target_dir: &dir,
        rule_id: "env",
        run_mode: "check",
        command: &[".agent-flow/checks/env-probe.sh".to_string()],
        timeout_sec: 5,
    })
    .expect("env probe runs");
    assert!(env_payload.violations.is_empty());

    let slow = checks.join("slow.sh");
    write_executable(&slow, "#!/bin/sh\nsleep 3\n");
    let timeout_err = run_graph_adapter(&AdapterInvocation {
        repo_root: &dir,
        target_dir: &dir,
        rule_id: "slow",
        run_mode: "check",
        command: &[".agent-flow/checks/slow.sh".to_string()],
        timeout_sec: 1,
    })
    .expect_err("slow adapter must time out");
    assert_eq!(timeout_err.code, "adapter_timeout");

    let bad_proto = checks.join("bad-proto.sh");
    write_executable(
        &bad_proto,
        "#!/bin/sh\necho '{\"schemaVersion\":\"wrong/99\",\"nodes\":[],\"edges\":[]}'\n",
    );
    let proto_err = run_graph_adapter(&AdapterInvocation {
        repo_root: &dir,
        target_dir: &dir,
        rule_id: "bad-proto",
        run_mode: "check",
        command: &[".agent-flow/checks/bad-proto.sh".to_string()],
        timeout_sec: 5,
    })
    .expect_err("wrong schemaVersion must fail closed");
    assert_eq!(proto_err.code, "invalid_adapter_protocol");

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&outside);
}

#[test]
fn paired_fixtures_fail_closed_on_vacuous_adapter_and_pass_on_real_adapter() {
    let dir = temp_dir("fixtures-proof");
    let checks = dir.join(".agent-flow/checks");
    let pos = dir.join(".agent-flow/fixtures/layer/pos");
    let neg = dir.join(".agent-flow/fixtures/layer/neg");
    fs::create_dir_all(&checks).expect("checks");
    fs::create_dir_all(&pos).expect("pos");
    fs::create_dir_all(&neg).expect("neg");
    fs::write(pos.join("graph.json"), r#"{"schemaVersion":"af-arch-graph/1","nodes":["domain","infra"],"edges":[{"from":"infra","to":"domain","file":"infra/a.rs","line":1}]}"#).expect("write pos");
    fs::write(neg.join("graph.json"), r#"{"schemaVersion":"af-arch-graph/1","nodes":["domain","infra"],"edges":[{"from":"domain","to":"infra","file":"domain/b.rs","line":7}]}"#).expect("write neg");
    fs::write(dir.join("graph.json"), r#"{"schemaVersion":"af-arch-graph/1","nodes":["domain","infra"],"edges":[{"from":"infra","to":"domain","file":"infra/a.rs","line":1}]}"#).expect("write root");

    let vacuous = checks.join("vacuous.sh");
    write_executable(
        &vacuous,
        "#!/bin/sh\necho '{\"schemaVersion\":\"af-arch-graph/1\",\"nodes\":[],\"edges\":[]}'\n",
    );
    let real_adapter = checks.join("read-graph.sh");
    write_executable(&real_adapter, "#!/bin/sh\ncat \"$1/graph.json\"\n");

    let mut rule = RuleConfig::new_base(
        "domain-no-infra",
        RuleKind::GraphAdapter,
        RuleMode::Blocking,
    );
    rule.command = vec![".agent-flow/checks/vacuous.sh".to_string()];
    rule.graph_policy = Some(GraphPolicy::LayerDeny);
    rule.from_modules = vec!["domain".to_string()];
    rule.deny_targets = vec!["infra".to_string()];
    rule.fixtures = RuleFixtures {
        positive: ".agent-flow/fixtures/layer/pos".to_string(),
        negative: ".agent-flow/fixtures/layer/neg".to_string(),
    };

    let cfg_path = dir.join(".agent-flow/arch-rules.toml");
    let cfg = ArchRulesConfig {
        schema_version: RULES_SCHEMA_VERSION.to_string(),
        repo: RepoConfig::default(),
        rules: vec![rule.clone()],
    };
    fs::write(&cfg_path, serialize_rules_toml(&cfg)).expect("write cfg");

    let err = run_check(&CheckOptions {
        repo_root: dir.clone(),
        config_path: cfg_path.clone(),
        diff_source: None,
    })
    .expect_err("vacuous adapter must fail closed with invalid_rule_fixture");
    assert_eq!(err.code, "invalid_rule_fixture");

    let mut fixed_cfg = cfg;
    fixed_cfg.rules[0].command = vec![".agent-flow/checks/read-graph.sh".to_string()];
    fs::write(&cfg_path, serialize_rules_toml(&fixed_cfg)).expect("write fixed cfg");

    let report = run_check(&CheckOptions {
        repo_root: dir.clone(),
        config_path: cfg_path.clone(),
        diff_source: None,
    })
    .expect("real adapter passes fixtures and clean repo");
    assert_eq!(report.exit_code, 0);
    assert_eq!(report.fixture_verification.verified_rules, 1);
    assert_eq!(report.blocking_count, 0);

    fs::write(dir.join("graph.json"), r#"{"schemaVersion":"af-arch-graph/1","nodes":["domain","infra"],"edges":[{"from":"domain","to":"infra","file":"domain/bad.rs","line":42}]}"#).expect("inject violation");
    let failed = run_check(&CheckOptions {
        repo_root: dir.clone(),
        config_path: cfg_path,
        diff_source: None,
    })
    .expect("check runs and reports blocking violation");
    assert_eq!(failed.exit_code, 1);
    assert_eq!(failed.blocking_count, 1);
    assert_eq!(failed.violations[0].fingerprint, "layer_deny:domain->infra");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn meta_policy_weakening_guard_and_monotonic_baseline_ratchet() {
    let dir = temp_dir("meta-guard");
    init_git_repo(&dir);

    let plan = build_bootstrap_plan(&dir).expect("bootstrap");
    let cfg_path = dir.join(".agent-flow/arch-rules.toml");
    let bl_path = dir.join(".agent-flow/arch-baseline.json");
    let fix_dir = dir.join(".agent-flow/fixtures");
    write_bootstrap_files(&dir, &plan, &cfg_path, &bl_path, &fix_dir).expect("write bootstrap");
    run_git(&dir, &["add", "."]);
    run_git(&dir, &["commit", "-m", "chore: bootstrap arch lint"]);

    let clean = run_check(&CheckOptions {
        repo_root: dir.clone(),
        config_path: cfg_path.clone(),
        diff_source: Some(DiffSource::Base("main".to_string())),
    })
    .expect("clean check");
    assert_eq!(clean.exit_code, 0);

    let mut weakened = plan.config.clone();
    weakened.rules[0].mode = RuleMode::Shadow;
    fs::write(&cfg_path, serialize_rules_toml(&weakened)).expect("weaken mode");

    let expanded = ArchBaseline::from_entries(vec![BaselineEntry {
        rule_id: "universal-secret-file-hygiene".to_string(),
        path: "sneaky.pem".to_string(),
        fingerprint: "secret_file:sneaky.pem".to_string(),
    }]);
    fs::write(&bl_path, expanded.to_pretty_json().expect("json")).expect("expand baseline");

    let report = run_check(&CheckOptions {
        repo_root: dir.clone(),
        config_path: cfg_path.clone(),
        diff_source: Some(DiffSource::Base("main".to_string())),
    })
    .expect("meta check runs");
    assert_eq!(report.exit_code, 1);
    assert!(
        report
            .violations
            .iter()
            .any(|v| v.rule_id == META_WEAKENED_RULE_ID && v.fingerprint.contains("mode_downgraded"))
    );
    assert!(
        report
            .violations
            .iter()
            .any(|v| v.rule_id == META_WEAKENED_RULE_ID && v.fingerprint.contains("baseline_expanded"))
    );

    let tampered = expanded
        .to_pretty_json()
        .expect("json")
        .replace(&expanded.sha256, "0000000000000000");
    assert!(parse_baseline_json(&tampered).is_err());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn backtest_is_deterministic_zero_llm_and_respects_fp_and_subtraction_gates() {
    let dir = temp_dir("backtest");
    init_git_repo(&dir);

    fs::write(dir.join("app.ts"), "export const ok = 1;\n").expect("write");
    run_git(&dir, &["add", "."]);
    run_git(&dir, &["commit", "-m", "feat: initial"]);

    fs::write(dir.join("app.ts"), "export const bad = FORBIDDEN_TOKEN;\n").expect("write");
    run_git(&dir, &["add", "."]);
    run_git(&dir, &["commit", "-m", "feat: introduce bad token"]);

    fs::write(dir.join("app.ts"), "export const ok = 2;\n").expect("write");
    run_git(&dir, &["add", "."]);
    run_git(&dir, &["commit", "-m", "fix: remove bad token"]);

    let mut shadow_rule = RuleConfig::new_base(
        "no-forbidden-token",
        RuleKind::DiffTokenRatchet,
        RuleMode::Shadow,
    );
    shadow_rule.tokens = vec!["FORBIDDEN_TOKEN".to_string()];

    let mut noisy_rule = RuleConfig::new_base(
        "noisy-rule",
        RuleKind::DiffTokenRatchet,
        RuleMode::RatchetDiff,
    );
    noisy_rule.tokens = vec!["NEVER_HIT".to_string()];
    noisy_rule.max_dismissal_rate = 0.25;
    noisy_rule.min_eval_samples = 10;

    let cfg = ArchRulesConfig {
        schema_version: RULES_SCHEMA_VERSION.to_string(),
        repo: RepoConfig::default(),
        rules: vec![shadow_rule, noisy_rule],
    };

    let mut dismissals = BTreeMap::new();
    dismissals.insert(
        "noisy-rule".to_string(),
        DismissalStats {
            dismissed: 4,
            total_samples: 10,
        },
    );

    let opts = BacktestOptions {
        branch: Some("main".to_string()),
        max_commits: 50,
        time_budget_sec: 10,
        provenance: "git_history",
        dismissal_counts: dismissals,
    };

    let r1 = run_backtest(&dir, &cfg, &opts).expect("backtest 1");
    let r2 = run_backtest(&dir, &cfg, &opts).expect("backtest 2");
    assert_eq!(
        serde_json::to_string(&r1).expect("s1"),
        serde_json::to_string(&r2).expect("s2")
    );
    assert_eq!(r1.llm_calls_used, 0);
    assert_eq!(r1.max_allowed_stage, "proposed");
    assert!(r1.g7_promotion_blocked);

    let add_prop = r1
        .proposals
        .iter()
        .find(|p| p.kind == "arch_rule_proposal" && p.rule_id == "no-forbidden-token")
        .expect("arch_rule_proposal");
    assert_eq!(add_prop.device_class, "J");
    assert!(!add_prop.apply_candidate);
    assert_eq!(add_prop.recommended_mode, RuleMode::RatchetDiff);
    assert_eq!(add_prop.fp_ratio, 0.0);

    let sub_prop = r1
        .proposals
        .iter()
        .find(|p| p.kind == "subtract_arch_rule" && p.rule_id == "noisy-rule")
        .expect("subtract_arch_rule");
    assert_eq!(sub_prop.device_class, "J");
    assert!(!sub_prop.apply_candidate);

    assert_eq!(
        compute_recommended_mode(RuleMode::Shadow, 10, 0.06),
        RuleMode::Shadow
    );
    assert_eq!(
        compute_recommended_mode(RuleMode::Shadow, 10, 0.05),
        RuleMode::RatchetDiff
    );

    let _ = fs::remove_dir_all(&dir);
}
