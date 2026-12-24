#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::num::NonZeroUsize;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use af_adr_lint::diff::{DiffSource, parse_unified_diff};
use af_arch_lint::adapter::{
    AdapterInvocation, GraphEdge, GraphPayload, run_check_adapter, run_graph_adapter,
};
use af_arch_lint::backtest::{
    BacktestOptions, DEFAULT_MAX_PER_COMMIT_DIFF_BYTES, DEFAULT_MAX_TOTAL_DIFF_BYTES,
    DismissalStats, compute_recommended_mode, run_backtest,
};
use af_arch_lint::baseline::{ArchBaseline, BaselineEntry, compute_entries_digest, parse_baseline_json};
use af_arch_lint::bootstrap::{
    build_bootstrap_plan, build_bootstrap_plan_with_fixtures_rel, write_bootstrap_files,
};
use af_arch_lint::check::{CheckOptions, collect_active_full_violations, run_check};
use af_arch_lint::fixtures::verify_all_rule_fixtures;
use af_arch_lint::graph::evaluate_graph_rule;
use af_arch_lint::meta_guard::{META_WEAKENED_RULE_ID, compare_configs_for_weakening};
use af_arch_lint::schema::{
    ArchRulesConfig, GraphPolicy, RULES_SCHEMA_VERSION, RepoConfig, RuleConfig, RuleFixtures,
    RuleKind, RuleMode, validate_config,
};
use af_arch_lint::toml_io::{parse_rules_toml, serialize_rules_toml};
use af_arch_lint::universal::{evaluate_universal_rule_on_diff, evaluate_universal_rule_on_tree};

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

    let mut bad_no_adapter =
        RuleConfig::new_base("bad-graph", RuleKind::DiffTokenRatchet, RuleMode::Blocking);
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
fn language_agnostic_graph_evaluator_handles_transitive_cycles_entries_and_deep_chains() {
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
    assert!(
        trans_hits[0]
            .related_paths
            .contains(&"shared/build.gradle.kts".to_string())
    );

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
    assert_eq!(cycle_hits[0].related_paths.len(), 3);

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

    let mut deep_edges = Vec::with_capacity(4000);
    for idx in 0..4000 {
        deep_edges.push(GraphEdge {
            from: format!("n{idx:04}"),
            to: format!("n{:04}", idx + 1),
            file: format!("m{idx}.rs"),
            line: 1,
        });
    }
    let deep_payload = GraphPayload {
        schema_version: "af-arch-graph/1".to_string(),
        nodes: Vec::new(),
        edges: deep_edges,
    };
    assert!(evaluate_graph_rule(&cycle_rule, &deep_payload).is_empty());
}

#[test]
fn adapter_security_rejects_symlinks_kills_grandchild_and_omits_mode_env() {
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
        command: &[".agent-flow/checks/linked.sh".to_string()],
        timeout_sec: 5,
    })
    .expect_err("symlink must be rejected");
    assert_eq!(sym_err.code, "symlink_rejected");

    let mode_probe = checks.join("mode-probe.sh");
    write_executable(
        &mode_probe,
        "#!/bin/sh\nif [ -n \"${AF_ARCH_MODE:-}\" ]; then\n  echo '{\"schemaVersion\":\"af-arch-check/1\",\"violations\":[{\"ruleId\":\"mode\",\"path\":\"x\",\"line\":1,\"message\":\"mode_leaked\"}]}'\nelse\n  echo '{\"schemaVersion\":\"af-arch-check/1\",\"violations\":[]}'\nfi\n",
    );
    let mode_payload = run_check_adapter(&AdapterInvocation {
        repo_root: &dir,
        target_dir: &dir,
        rule_id: "mode",
        command: &[".agent-flow/checks/mode-probe.sh".to_string()],
        timeout_sec: 5,
    })
    .expect("mode probe runs");
    assert!(
        mode_payload.violations.is_empty(),
        "AF_ARCH_MODE must never be injected"
    );

    let gc_pid_file = dir.join("grandchild.pid");
    let grandchild = checks.join("grandchild.sh");
    write_executable(
        &grandchild,
        &format!(
            "#!/bin/sh\nsleep 30 &\necho $! > \"{}\"\necho '{{\"schemaVersion\":\"af-arch-graph/1\",\"nodes\":[],\"edges\":[]}}'\nexit 0\n",
            gc_pid_file.display()
        ),
    );
    let start = Instant::now();
    let gc_err = run_graph_adapter(&AdapterInvocation {
        repo_root: &dir,
        target_dir: &dir,
        rule_id: "gc",
        command: &[".agent-flow/checks/grandchild.sh".to_string()],
        timeout_sec: 1,
    })
    .expect_err("orphan grandchild holding stdout open must time out and be killed");
    assert_eq!(gc_err.code, "adapter_timeout");
    assert!(
        start.elapsed() < Duration::from_secs(6),
        "must not block for 30s grandchild sleep"
    );
    let gc_pid = fs::read_to_string(&gc_pid_file)
        .expect("grandchild pid recorded")
        .trim()
        .to_string();
    assert!(!gc_pid.is_empty());
    let mut alive = true;
    for _ in 0..20 {
        let probe = Command::new("/bin/kill")
            .args(["-0", &gc_pid])
            .status()
            .expect("kill -0 probe");
        if !probe.success() {
            alive = false;
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        !alive,
        "grandchild process {gc_pid} must be terminated after process-group kill"
    );

    let bad_proto = checks.join("bad-proto.sh");
    write_executable(
        &bad_proto,
        "#!/bin/sh\necho '{\"schemaVersion\":\"wrong/99\",\"nodes\":[],\"edges\":[]}'\n",
    );
    let proto_err = run_graph_adapter(&AdapterInvocation {
        repo_root: &dir,
        target_dir: &dir,
        rule_id: "bad-proto",
        command: &[".agent-flow/checks/bad-proto.sh".to_string()],
        timeout_sec: 5,
    })
    .expect_err("wrong schemaVersion must fail closed");
    assert_eq!(proto_err.code, "invalid_adapter_protocol");

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&outside);
}

#[test]
fn real_binary_scrubs_secret_env_before_invoking_adapter() {
    let dir = temp_dir("env-scrub-bin");
    let checks = dir.join(".agent-flow/checks");
    let pos = dir.join(".agent-flow/fixtures/env/pos");
    let neg = dir.join(".agent-flow/fixtures/env/neg");
    fs::create_dir_all(&checks).expect("checks");
    fs::create_dir_all(&pos).expect("pos");
    fs::create_dir_all(&neg).expect("neg");
    fs::write(neg.join("trigger.txt"), "bad\n").expect("write neg");

    let script = checks.join("check-env.sh");
    write_executable(
        &script,
        "#!/bin/sh\nif [ \"${AWS_SECRET_ACCESS_KEY:-}\" = \"super-secret-sentinel\" ]; then\n  echo '{\"schemaVersion\":\"af-arch-check/1\",\"violations\":[{\"ruleId\":\"env-scrub\",\"path\":\"leaked\",\"line\":1,\"message\":\"secret_leaked\"}]}'\n  exit 0\nfi\nif [ -f \"$1/trigger.txt\" ]; then\n  echo '{\"schemaVersion\":\"af-arch-check/1\",\"violations\":[{\"ruleId\":\"env-scrub\",\"path\":\"trigger.txt\",\"line\":1,\"message\":\"fixture_hit\"}]}'\nelse\n  echo '{\"schemaVersion\":\"af-arch-check/1\",\"violations\":[]}'\nfi\n",
    );

    let mut rule = RuleConfig::new_base("env-scrub", RuleKind::CheckAdapter, RuleMode::Blocking);
    rule.command = vec![".agent-flow/checks/check-env.sh".to_string()];
    rule.fixtures = RuleFixtures {
        positive: ".agent-flow/fixtures/env/pos".to_string(),
        negative: ".agent-flow/fixtures/env/neg".to_string(),
    };
    let cfg_path = dir.join(".agent-flow/arch-rules.toml");
    let cfg = ArchRulesConfig {
        schema_version: RULES_SCHEMA_VERSION.to_string(),
        repo: RepoConfig::default(),
        rules: vec![rule],
    };
    fs::write(&cfg_path, serialize_rules_toml(&cfg)).expect("write cfg");

    let bin = env!("CARGO_BIN_EXE_af-arch-lint");
    let out = Command::new(bin)
        .args([
            "check",
            "--repo-root",
            &dir.display().to_string(),
            "--config",
            &cfg_path.display().to_string(),
        ])
        .env("AWS_SECRET_ACCESS_KEY", "super-secret-sentinel")
        .output()
        .expect("run af-arch-lint");
    assert!(
        out.status.success(),
        "adapter must not observe AWS_SECRET_ACCESS_KEY; stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn paired_fixtures_fail_closed_on_vacuous_adapter_and_support_frozen_path() {
    let dir = temp_dir("fixtures-proof");
    let checks = dir.join(".agent-flow/checks");
    let pos = dir.join(".agent-flow/fixtures/layer/pos");
    let neg = dir.join(".agent-flow/fixtures/layer/neg");
    let fp_pos = dir.join(".agent-flow/fixtures/frozen/pos/active");
    let fp_neg = dir.join(".agent-flow/fixtures/frozen/neg/legacy");
    fs::create_dir_all(&checks).expect("checks");
    fs::create_dir_all(&pos).expect("pos");
    fs::create_dir_all(&neg).expect("neg");
    fs::create_dir_all(&fp_pos).expect("fp_pos");
    fs::create_dir_all(&fp_neg).expect("fp_neg");
    fs::write(fp_pos.join("ok.ts"), "export const ok = 1;\n").expect("write fp_pos");
    fs::write(fp_neg.join("old.ts"), "export const old = 1;\n").expect("write fp_neg");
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

    let mut rule =
        RuleConfig::new_base("domain-no-infra", RuleKind::GraphAdapter, RuleMode::Blocking);
    rule.command = vec![".agent-flow/checks/vacuous.sh".to_string()];
    rule.graph_policy = Some(GraphPolicy::LayerDeny);
    rule.from_modules = vec!["domain".to_string()];
    rule.deny_targets = vec!["infra".to_string()];
    rule.fixtures = RuleFixtures {
        positive: ".agent-flow/fixtures/layer/pos".to_string(),
        negative: ".agent-flow/fixtures/layer/neg".to_string(),
    };

    let mut frozen_rule =
        RuleConfig::new_base("freeze-legacy", RuleKind::FrozenPath, RuleMode::Blocking);
    frozen_rule.scope_globs = vec!["legacy/**".to_string()];
    frozen_rule.fixtures = RuleFixtures {
        positive: ".agent-flow/fixtures/frozen/pos".to_string(),
        negative: ".agent-flow/fixtures/frozen/neg".to_string(),
    };

    let cfg_path = dir.join(".agent-flow/arch-rules.toml");
    let cfg = ArchRulesConfig {
        schema_version: RULES_SCHEMA_VERSION.to_string(),
        repo: RepoConfig {
            exclude_globs: vec![".agent-flow/fixtures/**".to_string()],
            ..RepoConfig::default()
        },
        rules: vec![rule, frozen_rule],
    };
    fs::write(&cfg_path, serialize_rules_toml(&cfg)).expect("write cfg");

    let err = run_check(&CheckOptions {
        repo_root: dir.clone(),
        config_path: cfg_path.clone(),
        diff_source: None,
        allow_policy_update: false,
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
        allow_policy_update: false,
    })
    .expect("real adapter and frozen_path pass fixtures");
    assert_eq!(report.exit_code, 0);
    assert_eq!(report.fixture_verification.verified_rules, 2);

    fs::write(
        dir.join("graph.json"),
        r#"{"schemaVersion":"af-arch-graph/1","nodes":["domain","infra"],"edges":[{"from":"domain","to":"infra","file":"domain/bad.rs","line":42}]}"#,
    )
    .expect("inject graph violation");
    let failed = run_check(&CheckOptions {
        repo_root: dir.clone(),
        config_path: cfg_path,
        diff_source: None,
        allow_policy_update: false,
    })
    .expect("full-mode check reports blocking graph violation");
    assert_eq!(failed.exit_code, 1);
    assert_eq!(failed.blocking_count, 1);
    assert_eq!(failed.violations[0].fingerprint, "layer_deny:domain->infra");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn b1_b2_m2_meta_guard_blocks_baseline_swap_adapter_edit_and_fails_closed_on_unresolved_base() {
    let dir = temp_dir("meta-hardening");
    init_git_repo(&dir);

    let plan = build_bootstrap_plan(&dir).expect("bootstrap");
    let cfg_path = dir.join(".agent-flow/arch-rules.toml");
    let bl_path = dir.join(".agent-flow/arch-baseline.json");
    let fix_dir = dir.join(".agent-flow/fixtures");
    write_bootstrap_files(&dir, &plan, &cfg_path, &bl_path, &fix_dir).expect("write bootstrap");
    write_executable(
        &dir.join(".agent-flow/checks/custom.sh"),
        "#!/bin/sh\necho '{\"schemaVersion\":\"af-arch-check/1\",\"violations\":[]}'\n",
    );
    run_git(&dir, &["add", "."]);
    run_git(&dir, &["commit", "-m", "chore: bootstrap arch lint"]);

    let mut swapped_cfg = plan.config.clone();
    swapped_cfg.repo.baseline_file = ".agent-flow/alt-baseline.json".to_string();
    fs::write(&cfg_path, serialize_rules_toml(&swapped_cfg)).expect("swap baseline_file");
    let alt_bl = ArchBaseline::from_entries(vec![BaselineEntry {
        rule_id: "universal-secret-file-hygiene".to_string(),
        path: "sneaky.pem".to_string(),
        fingerprint: "secret_file:sneaky.pem".to_string(),
    }]);
    fs::write(
        dir.join(".agent-flow/alt-baseline.json"),
        alt_bl.to_pretty_json().expect("json"),
    )
    .expect("write alt baseline");

    let swapped_report = run_check(&CheckOptions {
        repo_root: dir.clone(),
        config_path: cfg_path.clone(),
        diff_source: Some(DiffSource::Base("main".to_string())),
        allow_policy_update: false,
    })
    .expect("check runs");
    assert_eq!(swapped_report.exit_code, 1);
    assert!(
        swapped_report
            .violations
            .iter()
            .any(|v| v.rule_id == META_WEAKENED_RULE_ID
                && v.fingerprint.contains("baseline_file_changed"))
    );
    assert!(
        swapped_report
            .violations
            .iter()
            .any(|v| v.rule_id == META_WEAKENED_RULE_ID
                && v.fingerprint.contains("baseline_expanded"))
    );

    fs::write(&cfg_path, serialize_rules_toml(&plan.config)).expect("restore cfg");
    let _ = fs::remove_file(dir.join(".agent-flow/alt-baseline.json"));

    write_executable(
        &dir.join(".agent-flow/checks/custom.sh"),
        "#!/bin/sh\necho '{\"schemaVersion\":\"af-arch-check/1\",\"violations\":[]}'\n# edited\n",
    );
    fs::write(
        dir.join(".agent-flow/fixtures/universal-secret-file-hygiene/positive/config.env.example"),
        "APP_ENV=edited\n",
    )
    .expect("edit fixture");

    let tamper_report = run_check(&CheckOptions {
        repo_root: dir.clone(),
        config_path: cfg_path.clone(),
        diff_source: Some(DiffSource::Base("main".to_string())),
        allow_policy_update: false,
    })
    .expect("tamper check runs");
    assert_eq!(tamper_report.exit_code, 1);
    assert!(
        tamper_report
            .violations
            .iter()
            .any(|v| v.fingerprint.contains("adapter_modified"))
    );
    assert!(
        tamper_report
            .violations
            .iter()
            .any(|v| v.fingerprint.contains("fixture_modified"))
    );

    let approved_report = run_check(&CheckOptions {
        repo_root: dir.clone(),
        config_path: cfg_path.clone(),
        diff_source: Some(DiffSource::Base("main".to_string())),
        allow_policy_update: true,
    })
    .expect("explicit allow_policy_update allows adapter/fixture updates");
    assert_eq!(approved_report.exit_code, 0);
    assert!(approved_report.policy_update_allowed);

    for (downgraded_mode, expected_fp) in [
        (RuleMode::Shadow, "mode_downgraded:universal-secret-file-hygiene:blocking->shadow"),
        (
            RuleMode::RatchetDiff,
            "mode_downgraded:universal-secret-file-hygiene:blocking->ratchet_diff",
        ),
    ] {
        let mut weakened_cfg = plan.config.clone();
        weakened_cfg.rules[0].mode = downgraded_mode;
        fs::write(&cfg_path, serialize_rules_toml(&weakened_cfg)).expect("downgrade mode");
        let mode_report = run_check(&CheckOptions {
            repo_root: dir.clone(),
            config_path: cfg_path.clone(),
            diff_source: Some(DiffSource::Base("main".to_string())),
            allow_policy_update: true,
        })
        .expect("mode downgrade must remain blocked even with allow_policy_update");
        assert_eq!(mode_report.exit_code, 1);
        assert!(mode_report.policy_update_allowed);
        assert!(
            mode_report
                .violations
                .iter()
                .any(|v| v.rule_id == META_WEAKENED_RULE_ID && v.fingerprint.contains(expected_fp)),
            "expected {expected_fp} in {:?}",
            mode_report.violations
        );
    }
    fs::write(&cfg_path, serialize_rules_toml(&plan.config)).expect("restore cfg");

    fs::write(&bl_path, alt_bl.to_pretty_json().expect("json")).expect("expand baseline");
    let bl_still_blocked = run_check(&CheckOptions {
        repo_root: dir.clone(),
        config_path: cfg_path.clone(),
        diff_source: Some(DiffSource::Base("main".to_string())),
        allow_policy_update: true,
    })
    .expect("baseline expansion must remain blocked even with allow_policy_update");
    assert_eq!(bl_still_blocked.exit_code, 1);
    assert!(
        bl_still_blocked
            .violations
            .iter()
            .any(|v| v.rule_id == META_WEAKENED_RULE_ID
                && v.fingerprint.contains("baseline_expanded"))
    );
    fs::write(&bl_path, plan.baseline_json.as_str()).expect("restore baseline");

    let tampered_bl = alt_bl
        .to_pretty_json()
        .expect("json")
        .replace(&alt_bl.sha256, "0000000000000000");
    assert!(
        parse_baseline_json(&tampered_bl).is_err(),
        "corrupted baseline sha256 must be rejected"
    );

    let outside_dir = temp_dir("outside-cfg");
    let outside_cfg = outside_dir.join("arch-rules.toml");
    fs::write(&outside_cfg, serialize_rules_toml(&plan.config)).expect("write outside cfg");
    let outside_err = run_check(&CheckOptions {
        repo_root: dir.clone(),
        config_path: outside_cfg,
        diff_source: None,
        allow_policy_update: false,
    })
    .expect_err("config outside repo must fail closed");
    assert_eq!(outside_err.code, "config_outside_repo");

    let bad_range_err = run_check(&CheckOptions {
        repo_root: dir.clone(),
        config_path: cfg_path.clone(),
        diff_source: Some(DiffSource::Range("HEAD".to_string())),
        allow_policy_update: false,
    })
    .expect_err("single ref --diff without .. must fail closed");
    assert_eq!(bad_range_err.code, "meta_base_unresolved");

    let diff_file = dir.join("tmp.patch");
    fs::write(&diff_file, "").expect("write empty patch");
    let diff_file_err = run_check(&CheckOptions {
        repo_root: dir.clone(),
        config_path: cfg_path,
        diff_source: Some(DiffSource::DiffFile(diff_file)),
        allow_policy_update: false,
    })
    .expect_err("--diff-file must fail closed for meta guard");
    assert_eq!(diff_file_err.code, "meta_base_unresolved");

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&outside_dir);
}

#[test]
fn b1_non_empty_baseline_introduced_when_base_had_none_is_blocked() {
    let dir = temp_dir("no-base-bl");
    init_git_repo(&dir);

    let plan = build_bootstrap_plan(&dir).expect("bootstrap");
    let cfg_path = dir.join(".agent-flow/arch-rules.toml");
    let bl_path = dir.join(".agent-flow/arch-baseline.json");
    let fix_dir = dir.join(".agent-flow/fixtures");
    write_bootstrap_files(&dir, &plan, &cfg_path, &bl_path, &fix_dir).expect("write");
    fs::remove_file(&bl_path).expect("remove initial baseline before commit");
    run_git(&dir, &["add", "."]);
    run_git(&dir, &["commit", "-m", "chore: commit config without baseline"]);

    let introduced = ArchBaseline::from_entries(vec![BaselineEntry {
        rule_id: "universal-secret-file-hygiene".to_string(),
        path: "leaked.pem".to_string(),
        fingerprint: "secret_file:leaked.pem".to_string(),
    }]);
    fs::write(&bl_path, introduced.to_pretty_json().expect("json")).expect("introduce baseline");

    let report = run_check(&CheckOptions {
        repo_root: dir.clone(),
        config_path: cfg_path,
        diff_source: Some(DiffSource::Base("main".to_string())),
        allow_policy_update: false,
    })
    .expect("check runs");
    assert_eq!(report.exit_code, 1);
    assert!(
        report
            .violations
            .iter()
            .any(|v| v.rule_id == META_WEAKENED_RULE_ID
                && v.fingerprint.contains("baseline_expanded"))
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn b1_m2_corrupt_base_baseline_or_config_fails_closed_with_meta_base_unresolved() {
    let dir = temp_dir("corrupt-base");
    init_git_repo(&dir);

    let plan = build_bootstrap_plan(&dir).expect("bootstrap");
    let cfg_path = dir.join(".agent-flow/arch-rules.toml");
    let bl_path = dir.join(".agent-flow/arch-baseline.json");
    let fix_dir = dir.join(".agent-flow/fixtures");
    write_bootstrap_files(&dir, &plan, &cfg_path, &bl_path, &fix_dir).expect("write");
    fs::write(&bl_path, "{corrupt json").expect("write corrupt base baseline");
    run_git(&dir, &["add", "."]);
    run_git(&dir, &["commit", "-m", "chore: corrupt baseline in base"]);

    fs::write(&bl_path, plan.baseline_json.as_str()).expect("fix current baseline");
    let err = run_check(&CheckOptions {
        repo_root: dir.clone(),
        config_path: cfg_path,
        diff_source: Some(DiffSource::Base("main".to_string())),
        allow_policy_update: false,
    })
    .expect_err("corrupt base baseline must fail closed");
    assert_eq!(err.code, "meta_base_unresolved");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn m1_complete_policy_weakening_matrix_catches_every_field() {
    let mut graph_rule =
        RuleConfig::new_base("g1", RuleKind::GraphAdapter, RuleMode::Blocking);
    graph_rule.command = vec![".agent-flow/checks/g.sh".to_string()];
    graph_rule.graph_policy = Some(GraphPolicy::LayerDeny);
    graph_rule.from_modules = vec![":domain".to_string(), ":core".to_string()];
    graph_rule.deny_targets = vec![":adapters".to_string(), ":api".to_string()];
    graph_rule.allowed_entries = vec!["features/*/index".to_string()];
    graph_rule.transitive = true;
    graph_rule.fixtures = RuleFixtures {
        positive: ".agent-flow/fixtures/g/pos".to_string(),
        negative: ".agent-flow/fixtures/g/neg".to_string(),
    };

    let mut token_rule =
        RuleConfig::new_base("t1", RuleKind::DiffTokenRatchet, RuleMode::Blocking);
    token_rule.scope_globs = vec!["src/**".to_string(), "lib/**".to_string()];
    token_rule.tokens = vec!["BAD_A".to_string(), "BAD_B".to_string()];
    token_rule.net_delta = false;

    let mut secret_rule =
        RuleConfig::new_base("s1", RuleKind::SecretFileHygiene, RuleMode::Blocking);
    secret_rule.scope_globs = Vec::new();

    let base_cfg = ArchRulesConfig {
        schema_version: RULES_SCHEMA_VERSION.to_string(),
        repo: RepoConfig::default(),
        rules: vec![graph_rule, token_rule, secret_rule],
    };

    let mut weakened = base_cfg.clone();
    weakened.rules[0].command = vec![".agent-flow/checks/noop.sh".to_string()];
    weakened.rules[0].graph_policy = Some(GraphPolicy::NoCycles);
    weakened.rules[0].from_modules = vec![":domain".to_string()];
    weakened.rules[0].deny_targets = vec![":adapters".to_string()];
    weakened.rules[0].allowed_entries.push("features/*/**".to_string());
    weakened.rules[0].transitive = false;
    weakened.rules[0].fixtures.negative = ".agent-flow/fixtures/g/fake".to_string();

    weakened.rules[1].kind = RuleKind::FrozenPath;
    weakened.rules[1].scope_globs = vec!["src/**".to_string()];
    weakened.rules[1].tokens = vec!["BAD_A".to_string()];
    weakened.rules[1].net_delta = true;

    weakened.rules[2].scope_globs = vec!["only-subdir/**".to_string()];

    let mut violations = Vec::new();
    compare_configs_for_weakening(".agent-flow/arch-rules.toml", &base_cfg, &weakened, &mut violations);

    let fps: Vec<&str> = violations.iter().map(|v| v.fingerprint.as_str()).collect();
    for expected in [
        "adapter_command_changed:g1",
        "graph_policy_changed:g1",
        "from_modules_narrowed:g1::core",
        "deny_targets_narrowed:g1::api",
        "allowed_entries_widened:g1:features/*/**",
        "transitive_disabled:g1",
        "rule_fixtures_changed:g1",
        "kind_changed:t1",
        "scope_globs_narrowed:t1:lib/**",
        "tokens_removed:t1:BAD_B",
        "net_delta_weakened:t1",
        "scope_globs_narrowed:s1",
    ] {
        assert!(
            fps.iter().any(|fp| fp.contains(expected)),
            "missing weakening detection '{expected}' in {fps:?}"
        );
    }
}

#[test]
fn m4_ratchet_diff_attributes_transitive_violation_to_intermediate_edge_file() {
    let dir = temp_dir("m4-ratchet");
    init_git_repo(&dir);

    let checks = dir.join(".agent-flow/checks");
    let pos = dir.join(".agent-flow/fixtures/g/pos");
    let neg = dir.join(".agent-flow/fixtures/g/neg");
    fs::create_dir_all(&checks).expect("checks");
    fs::create_dir_all(&pos).expect("pos");
    fs::create_dir_all(&neg).expect("neg");
    fs::create_dir_all(dir.join("domain")).expect("domain");
    fs::create_dir_all(dir.join("application")).expect("application");
    fs::create_dir_all(dir.join("adapters")).expect("adapters");
    fs::create_dir_all(pos.join("domain")).expect("pos/domain");
    fs::create_dir_all(neg.join("domain")).expect("neg/domain");

    fs::write(pos.join("domain/deps.txt"), "").expect("write pos");
    fs::write(neg.join("domain/deps.txt"), "adapters\n").expect("write neg");

    let adapter = checks.join("deps-graph.sh");
    write_executable(
        &adapter,
        r#"#!/bin/sh
set -eu
ROOT="$1"
echo '{"schemaVersion":"af-arch-graph/1","nodes":["domain","application","adapters"],"edges":['
SEP=""
for mod in domain application adapters; do
  if [ -f "$ROOT/$mod/deps.txt" ]; then
    while IFS= read -r dep; do
      [ -z "$dep" ] && continue
      printf '%s{"from":"%s","to":"%s","file":"%s/deps.txt","line":1}' "$SEP" "$mod" "$dep" "$mod"
      SEP=","
    done < "$ROOT/$mod/deps.txt"
  fi
done
echo ']}'
"#,
    );

    let mut rule =
        RuleConfig::new_base("domain-no-adapters", RuleKind::GraphAdapter, RuleMode::RatchetDiff);
    rule.command = vec![".agent-flow/checks/deps-graph.sh".to_string()];
    rule.graph_policy = Some(GraphPolicy::LayerDeny);
    rule.from_modules = vec!["domain".to_string()];
    rule.deny_targets = vec!["adapters".to_string()];
    rule.transitive = true;
    rule.fixtures = RuleFixtures {
        positive: ".agent-flow/fixtures/g/pos".to_string(),
        negative: ".agent-flow/fixtures/g/neg".to_string(),
    };
    let cfg_path = dir.join(".agent-flow/arch-rules.toml");
    let cfg = ArchRulesConfig {
        schema_version: RULES_SCHEMA_VERSION.to_string(),
        repo: RepoConfig::default(),
        rules: vec![rule],
    };
    fs::write(&cfg_path, serialize_rules_toml(&cfg)).expect("write cfg");
    fs::write(dir.join("domain/deps.txt"), "application\n").expect("existing edge");
    fs::write(dir.join("application/deps.txt"), "").expect("clean app");
    run_git(&dir, &["add", "."]);
    run_git(&dir, &["commit", "-m", "feat: baseline domain->application"]);

    fs::write(dir.join("application/deps.txt"), "adapters\n").expect("pr adds second hop");

    let report = run_check(&CheckOptions {
        repo_root: dir.clone(),
        config_path: cfg_path,
        diff_source: Some(DiffSource::Base("main".to_string())),
        allow_policy_update: false,
    })
    .expect("ratchet_diff check runs");
    assert_eq!(
        report.exit_code, 1,
        "PR touching application/deps.txt must catch transitive domain->application->adapters in ratchet_diff"
    );
    assert_eq!(report.blocking_count, 1);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn minors_unsorted_baseline_symmetric_net_delta_gitleaks_scoping_and_write_containment() {
    let entries = vec![
        BaselineEntry {
            rule_id: "r2".to_string(),
            path: "./b.rs".to_string(),
            fingerprint: "fp2".to_string(),
        },
        BaselineEntry {
            rule_id: "r1".to_string(),
            path: "a.rs".to_string(),
            fingerprint: "fp1".to_string(),
        },
    ];
    let digest = compute_entries_digest(&entries);
    let unsorted_json = serde_json::json!({
        "schemaVersion": "af-arch-baseline/1",
        "entries": entries,
        "sha256": digest,
    })
    .to_string();
    let parsed = parse_baseline_json(&unsorted_json).expect("unsorted baseline parses and sorts");
    assert_eq!(parsed.entries[0].rule_id, "r1");
    assert_eq!(parsed.entries[1].path, "b.rs");

    let diff_text = concat!(
        "diff --git a/src/app.rs b/src/app.rs\n",
        "--- a/src/app.rs\n",
        "+++ b/src/app.rs\n",
        "@@ -1,2 +1,2 @@\n",
        "-// removed comment mentioning FORBIDDEN_CALL\n",
        "+let x = FORBIDDEN_CALL();\n",
    );
    let file_diffs = parse_unified_diff(diff_text);
    let mut net_rule =
        RuleConfig::new_base("net-token", RuleKind::DiffTokenRatchet, RuleMode::Blocking);
    net_rule.tokens = vec!["FORBIDDEN_CALL".to_string()];
    net_rule.net_delta = true;
    let hits = evaluate_universal_rule_on_diff(&net_rule, &[], &file_diffs, &|fd| {
        Some(fd.synthesize_content())
    });
    assert_eq!(
        hits.len(),
        1,
        "removing a comment must not cancel out adding a real code occurrence"
    );

    let dir = temp_dir("bootstrap-minors");
    fs::write(
        dir.join(".gitleaksignore"),
        "abc123:tests/fixtures/fake.json:generic-api-key:1\n",
    )
    .expect("write gitleaksignore");
    let plan = build_bootstrap_plan_with_fixtures_rel(&dir, "custom/fixtures").expect("plan");
    assert!(
        !plan
            .config
            .repo
            .exclude_globs
            .contains(&"tests/fixtures/fake.json".to_string()),
        ".gitleaksignore must not pollute repo-wide exclude_globs"
    );
    assert!(
        plan.config.rules[0]
            .exclude_globs
            .contains(&"tests/fixtures/fake.json".to_string()),
        ".gitleaksignore must be scoped to secret_file_hygiene rule"
    );
    assert!(
        plan.config.rules[0]
            .fixtures
            .positive
            .starts_with("custom/fixtures/")
    );

    let outside = temp_dir("escape-write");
    let escape_err = write_bootstrap_files(
        &dir,
        &plan,
        &outside.join("evil.toml"),
        &dir.join(".agent-flow/arch-baseline.json"),
        &dir.join("custom/fixtures"),
    )
    .expect_err("writing outside repo root must be rejected");
    assert!(escape_err.contains("path_not_contained"));

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&outside);
}

#[test]
fn backtest_is_deterministic_rejects_git_option_injection_and_marks_skipped_adapters() {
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
        "no-\"quoted\"-token",
        RuleKind::DiffTokenRatchet,
        RuleMode::Shadow,
    );
    shadow_rule.tokens = vec!["FORBIDDEN_TOKEN".to_string()];

    let mut noisy_rule =
        RuleConfig::new_base("noisy-rule", RuleKind::DiffTokenRatchet, RuleMode::RatchetDiff);
    noisy_rule.tokens = vec!["NEVER_HIT".to_string()];
    noisy_rule.max_dismissal_rate = 0.25;
    noisy_rule.min_eval_samples = 10;

    let mut adapter_rule =
        RuleConfig::new_base("graph-rule", RuleKind::GraphAdapter, RuleMode::Blocking);
    adapter_rule.command = vec![".agent-flow/checks/g.sh".to_string()];
    adapter_rule.graph_policy = Some(GraphPolicy::NoCycles);
    adapter_rule.fixtures = RuleFixtures {
        positive: ".agent-flow/fixtures/g/pos".to_string(),
        negative: ".agent-flow/fixtures/g/neg".to_string(),
    };

    let cfg = ArchRulesConfig {
        schema_version: RULES_SCHEMA_VERSION.to_string(),
        repo: RepoConfig::default(),
        rules: vec![shadow_rule, noisy_rule, adapter_rule],
    };

    let mut dismissals = BTreeMap::new();
    dismissals.insert(
        "noisy-rule".to_string(),
        DismissalStats {
            dismissed: 4,
            total_samples: 10,
        },
    );

    let probe_file = dir.join("must-not-be-created");
    let inject_opts = BacktestOptions {
        branch: Some(format!("--output={}", probe_file.display())),
        max_commits: 10,
        max_total_diff_bytes: DEFAULT_MAX_TOTAL_DIFF_BYTES,
        max_per_commit_diff_bytes: DEFAULT_MAX_PER_COMMIT_DIFF_BYTES,
        provenance: "git_history",
        dismissal_counts: BTreeMap::new(),
    };
    assert!(run_backtest(&dir, &cfg, &inject_opts).is_err());
    assert!(!probe_file.exists());

    let opts = BacktestOptions {
        branch: Some("main".to_string()),
        max_commits: 50,
        max_total_diff_bytes: DEFAULT_MAX_TOTAL_DIFF_BYTES,
        max_per_commit_diff_bytes: DEFAULT_MAX_PER_COMMIT_DIFF_BYTES,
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

    let skipped = r1
        .rules
        .iter()
        .find(|r| r.rule_id == "graph-rule")
        .expect("adapter summary");
    assert_eq!(
        skipped.skipped_reason.as_deref(),
        Some("adapter_rule_not_replayed")
    );

    let add_prop = r1
        .proposals
        .iter()
        .find(|p| p.kind == "arch_rule_proposal")
        .expect("arch_rule_proposal");
    assert_eq!(add_prop.device_class, "J");
    assert!(!add_prop.apply_candidate);
    assert_eq!(add_prop.recommended_mode, RuleMode::RatchetDiff);
    assert_eq!(add_prop.fp_ratio, 0.0);
    assert!(
        add_prop
            .proposed_toml_patch
            .contains("id = \"no-\\\"quoted\\\"-token\""),
        "rule id must be safely TOML-quoted"
    );

    let sub_prop = r1
        .proposals
        .iter()
        .find(|p| p.kind == "subtract_arch_rule" && p.rule_id == "noisy-rule")
        .expect("subtract_arch_rule");
    assert_eq!(sub_prop.device_class, "J");
    assert!(!sub_prop.apply_candidate);
    assert_eq!(sub_prop.recommended_mode, RuleMode::Shadow);

    let tiny_opts = BacktestOptions {
        branch: Some("main".to_string()),
        max_commits: 50,
        max_total_diff_bytes: 32,
        max_per_commit_diff_bytes: 32,
        provenance: "git_history",
        dismissal_counts: BTreeMap::new(),
    };
    let r_trunc = run_backtest(&dir, &cfg, &tiny_opts).expect("truncated backtest");
    assert!(r_trunc.truncated);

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

#[test]
fn cli_handles_relative_repo_root_for_bootstrap_and_check() {
    let parent = temp_dir("rel-root-parent");
    let repo = parent.join("myrepo");
    fs::create_dir_all(&repo).expect("create myrepo");
    init_git_repo(&repo);
    fs::write(repo.join("README.md"), "# Demo\n").expect("write readme");
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-m", "feat: init"]);

    let bin = env!("CARGO_BIN_EXE_af-arch-lint");

    let boot = Command::new(bin)
        .current_dir(&parent)
        .args(["bootstrap", "--repo-root", "myrepo"])
        .output()
        .expect("run bootstrap with relative repo-root");
    assert!(
        boot.status.success(),
        "bootstrap failed: {}",
        String::from_utf8_lossy(&boot.stderr)
    );
    assert!(repo.join(".agent-flow/arch-rules.toml").is_file());
    assert!(!repo.join("myrepo").exists());

    let check_default = Command::new(bin)
        .current_dir(&parent)
        .args(["check", "--repo-root", "myrepo"])
        .output()
        .expect("run check with relative repo-root and default config");
    assert!(
        check_default.status.success(),
        "check (default config) failed: {}",
        String::from_utf8_lossy(&check_default.stderr)
    );

    let check_explicit = Command::new(bin)
        .current_dir(&parent)
        .args([
            "check",
            "--repo-root",
            "myrepo",
            "--config",
            "myrepo/.agent-flow/arch-rules.toml",
        ])
        .output()
        .expect("run check with relative repo-root and prefixed config");
    assert!(
        check_explicit.status.success(),
        "check (prefixed config) failed: {}",
        String::from_utf8_lossy(&check_explicit.stderr)
    );

    let _ = fs::remove_dir_all(&parent);
}

#[test]
fn token_rules_sharing_files_report_the_same_hits_as_separate_scans() {
    let dir = temp_dir("shared-token-scan");
    fs::write(
        dir.join("shared.rs"),
        "const TEXT: &str = \"FORBIDDEN_CALL\";\nfn run() { FORBIDDEN_CALL(); }\n",
    )
    .expect("write rust source");
    fs::write(dir.join("notes.txt"), "FORBIDDEN_CALL\n").expect("write plain text");

    let rules = ["first-token", "second-token"].map(|id| {
        let mut rule = RuleConfig::new_base(id, RuleKind::DiffTokenRatchet, RuleMode::Blocking);
        rule.tokens = vec!["FORBIDDEN_CALL".to_string()];
        rule
    });
    let config = ArchRulesConfig {
        schema_version: RULES_SCHEMA_VERSION.to_string(),
        repo: RepoConfig::default(),
        rules: rules.to_vec(),
    };

    let shared = collect_active_full_violations(&dir, &config).expect("full scan");
    let separate: Vec<_> = rules
        .iter()
        .flat_map(|rule| evaluate_universal_rule_on_tree(rule, &[], &dir))
        .collect();
    assert_eq!(shared, separate);
    let hits: Vec<_> = shared
        .iter()
        .map(|v| (v.rule_id.as_str(), v.path.as_str(), v.line))
        .collect();
    assert_eq!(
        hits,
        vec![
            ("first-token", "notes.txt", 1),
            ("first-token", "shared.rs", 2),
            ("second-token", "notes.txt", 1),
            ("second-token", "shared.rs", 2),
        ]
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn token_rules_read_same_named_files_in_different_folders_separately() {
    let dir = temp_dir("same-name-token-scan");
    fs::create_dir_all(dir.join("one")).expect("first folder");
    fs::create_dir_all(dir.join("two")).expect("second folder");
    fs::write(dir.join("one/mod.rs"), "fn run() { FIRST_CALL(); }\n").expect("write first");
    fs::write(
        dir.join("two/mod.rs"),
        "fn idle() {}\nfn run() { SECOND_CALL(); }\n",
    )
    .expect("write second");

    let rules =
        [("first-call", "FIRST_CALL"), ("second-call", "SECOND_CALL")].map(|(id, token)| {
            let mut rule = RuleConfig::new_base(id, RuleKind::DiffTokenRatchet, RuleMode::Blocking);
            rule.tokens = vec![token.to_string()];
            rule
        });
    let config = ArchRulesConfig {
        schema_version: RULES_SCHEMA_VERSION.to_string(),
        repo: RepoConfig::default(),
        rules: rules.to_vec(),
    };

    let found = collect_active_full_violations(&dir, &config).expect("full scan");
    let hits: Vec<_> = found
        .iter()
        .map(|v| (v.rule_id.as_str(), v.path.as_str(), v.line))
        .collect();
    assert_eq!(
        hits,
        vec![
            ("first-call", "one/mod.rs", 1),
            ("second-call", "two/mod.rs", 2),
        ]
    );
    let _ = fs::remove_dir_all(&dir);
}

fn adapter_config(dir: &Path, kind: RuleKind, rules: &[(&str, &str)]) -> ArchRulesConfig {
    let rules = rules
        .iter()
        .map(|(id, script)| {
            let command = format!(".agent-flow/checks/{script}.sh");
            let mut rule = RuleConfig::new_base(*id, kind, RuleMode::Blocking);
            rule.command = vec![command];
            rule.graph_policy = (kind == RuleKind::GraphAdapter).then_some(GraphPolicy::NoCycles);
            rule.timeout_sec = 60;
            rule.fixtures = RuleFixtures {
                positive: "fixtures/clean".to_string(),
                negative: "fixtures/dirty".to_string(),
            };
            rule
        })
        .collect();
    fs::create_dir_all(dir.join("fixtures/clean")).expect("positive fixture");
    fs::create_dir_all(dir.join("fixtures/dirty")).expect("negative fixture");
    ArchRulesConfig {
        schema_version: RULES_SCHEMA_VERSION.to_string(),
        repo: RepoConfig::default(),
        rules,
    }
}

fn write_adapter(dir: &Path, script: &str, body: &str) {
    write_executable(
        &dir.join(format!(".agent-flow/checks/{script}.sh")),
        &format!("#!/bin/sh\n{body}"),
    );
}

fn print_violation(rule_id: &str) -> String {
    format!(
        "printf '%s' '{{\"schemaVersion\":\"af-arch-check/1\",\"violations\":[{{\"ruleId\":\"{rule_id}\",\"path\":\"a.rs\",\"message\":\"hit\"}}]}}'\n"
    )
}

const WAIT_FOR_LATER_RULE: &str =
    "while [ ! -e \"$AF_ARCH_REPO_ROOT/later-done\" ]; do sleep 0.01; done\nsleep 0.2\n";
const MARK_LATER_RULE: &str = "touch \"$AF_ARCH_REPO_ROOT/later-done\"\n";

#[test]
fn concurrent_adapters_report_in_config_order_when_the_earlier_rule_finishes_last() {
    let dir = temp_dir("adapter-order");
    write_adapter(
        &dir,
        "z-slow",
        &format!("{WAIT_FOR_LATER_RULE}{}", print_violation("z-slow")),
    );
    write_adapter(
        &dir,
        "a-fast",
        &format!("{}{MARK_LATER_RULE}", print_violation("a-fast")),
    );
    let config = adapter_config(
        &dir,
        RuleKind::CheckAdapter,
        &[("z-slow", "z-slow"), ("a-fast", "a-fast")],
    );

    let violations = collect_active_full_violations(&dir, &config).expect("both adapters run");
    let order: Vec<_> = violations.iter().map(|v| v.rule_id.as_str()).collect();
    assert_eq!(order, ["z-slow", "a-fast"]);

    fs::remove_file(dir.join("later-done")).expect("reset marker");
    let report = verify_all_rule_fixtures(&dir, &config);
    let failures: Vec<_> = report.failures.iter().map(|f| f.message.as_str()).collect();
    assert_eq!(
        failures,
        [
            "positive fixture 'fixtures/clean' must produce 0 violations for 'z-slow' (got 1)",
            "positive fixture 'fixtures/clean' must produce 0 violations for 'a-fast' (got 1)",
        ]
    );
    assert_eq!(report.verified_rules, 0);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn concurrent_adapters_return_the_error_of_the_earliest_rule_in_config_order() {
    let dir = temp_dir("adapter-error-order");
    write_adapter(
        &dir,
        "z-first",
        &format!("{WAIT_FOR_LATER_RULE}echo 'first broke' >&2\nexit 3\n"),
    );
    write_adapter(
        &dir,
        "a-second",
        &format!("{MARK_LATER_RULE}echo 'second broke' >&2\nexit 4\n"),
    );
    let config = adapter_config(
        &dir,
        RuleKind::CheckAdapter,
        &[("z-first", "z-first"), ("a-second", "a-second")],
    );

    let err = collect_active_full_violations(&dir, &config).expect_err("both adapters fail");
    assert_eq!(err.code, "adapter_exit_nonzero");
    assert_eq!(
        err.message,
        "adapter '.agent-flow/checks/z-first.sh' exited with Some(3): first broke"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn concurrent_adapters_never_exceed_the_limit() {
    let dir = temp_dir("adapter-limit");
    fs::create_dir_all(dir.join("running")).expect("running dir");
    write_adapter(
        &dir,
        "count",
        concat!(
            "set -e\n",
            "mkdir \"$AF_ARCH_REPO_ROOT/running/$AF_ARCH_RULE_ID\"\n",
            "ls \"$AF_ARCH_REPO_ROOT/running\" | wc -l >> \"$AF_ARCH_REPO_ROOT/seen\"\n",
            "sleep 0.2\n",
            "rmdir \"$AF_ARCH_REPO_ROOT/running/$AF_ARCH_RULE_ID\"\n",
            "printf '%s' '{\"schemaVersion\":\"af-arch-check/1\",\"violations\":[]}'\n",
        ),
    );
    let ids: Vec<String> = (0..12).map(|n| format!("count-{n}")).collect();
    let rules: Vec<_> = ids.iter().map(|id| (id.as_str(), "count")).collect();
    let config = adapter_config(&dir, RuleKind::CheckAdapter, &rules);

    collect_active_full_violations(&dir, &config).expect("all adapters run");
    let limit = thread::available_parallelism()
        .map_or(1, NonZeroUsize::get)
        .min(4);
    let seen: Vec<usize> = fs::read_to_string(dir.join("seen"))
        .expect("read counts")
        .lines()
        .map(|line| line.trim().parse().expect("count"))
        .collect();
    assert_eq!(seen.len(), ids.len());
    assert!(
        seen.iter().all(|&running| running <= limit),
        "limit {limit}, saw {seen:?}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn graph_rules_sharing_a_command_start_the_adapter_once() {
    let dir = temp_dir("graph-shared-command");
    write_adapter(
        &dir,
        "graph",
        concat!(
            "echo run >> \"$AF_ARCH_REPO_ROOT/runs\"\n",
            "printf '%s' '{\"schemaVersion\":\"af-arch-graph/1\",\"nodes\":[],\"edges\":[]}'\n",
        ),
    );
    let config = adapter_config(
        &dir,
        RuleKind::GraphAdapter,
        &[("first-graph", "graph"), ("second-graph", "graph")],
    );

    collect_active_full_violations(&dir, &config).expect("shared graph adapter runs");
    let runs = fs::read_to_string(dir.join("runs")).expect("read runs");
    assert_eq!(runs, "run\n");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn graph_rules_sharing_a_command_each_report_their_own_violation() {
    let dir = temp_dir("graph-shared-command-hits");
    write_adapter(
        &dir,
        "graph",
        concat!(
            "printf '%s' '{\"schemaVersion\":\"af-arch-graph/1\",\"nodes\":[\"a\",\"b\"],\"edges\":[",
            "{\"from\":\"a\",\"to\":\"b\",\"file\":\"a.rs\",\"line\":1},",
            "{\"from\":\"b\",\"to\":\"a\",\"file\":\"b.rs\",\"line\":1}]}'\n",
        ),
    );
    let config = adapter_config(
        &dir,
        RuleKind::GraphAdapter,
        &[("first-graph", "graph"), ("second-graph", "graph")],
    );

    let found = collect_active_full_violations(&dir, &config).expect("shared graph adapter runs");
    let mut ids: Vec<&str> = found.iter().map(|v| v.rule_id.as_str()).collect();
    ids.dedup();
    assert_eq!(ids, ["first-graph", "second-graph"]);
    let _ = fs::remove_dir_all(&dir);
}
