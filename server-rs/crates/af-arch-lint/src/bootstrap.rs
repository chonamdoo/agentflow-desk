use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::adapter::resolve_contained_write_path;
use crate::baseline::ArchBaseline;
use crate::glob::normalize_posix_path;
use crate::schema::{
    ArchRulesConfig, CHECK_PROTOCOL_VERSION, DEFAULT_BASELINE_FILE, DISCOVERY_SCHEMA_VERSION,
    GRAPH_PROTOCOL_VERSION, RULES_SCHEMA_VERSION, RepoConfig, RuleConfig, RuleFixtures, RuleKind,
    RuleMode,
};
use crate::toml_io::serialize_rules_toml;
use crate::universal::evaluate_universal_rule_on_tree;

const SKIP_SCAN_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "build",
    "dist",
    ".venv",
    "venv",
    ".gradle",
    ".idea",
    "__pycache__",
    ".next",
    ".dart_tool",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedEcosystem {
    pub ecosystem: String,
    pub manifests: Vec<String>,
    pub suggested_adapter_kind: String,
    pub suggested_protocol: String,
    pub suggested_slot: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoDiscoveryManifest {
    pub schema_version: String,
    pub default_branch: String,
    pub ecosystems: Vec<DetectedEcosystem>,
    pub existing_security_or_lint_configs: Vec<String>,
    pub adapter_protocols: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct BootstrapOutput {
    pub config: ArchRulesConfig,
    pub config_toml: String,
    pub baseline: ArchBaseline,
    pub baseline_json: String,
    pub discovery: RepoDiscoveryManifest,
    pub ci_workflow_yaml: String,
    pub fixture_files: Vec<(String, String)>,
}

pub fn build_bootstrap_plan(repo_root: &Path) -> Result<BootstrapOutput, String> {
    build_bootstrap_plan_with_fixtures_rel(repo_root, ".agent-flow/fixtures")
}

pub fn build_bootstrap_plan_with_fixtures_rel(
    repo_root: &Path,
    raw_fixtures_rel: &str,
) -> Result<BootstrapOutput, String> {
    let fixtures_rel = normalize_posix_path(raw_fixtures_rel);
    if fixtures_rel.is_empty() || fixtures_rel.starts_with('/') || fixtures_rel.contains("..") {
        return Err(format!(
            "fixtures dir '{raw_fixtures_rel}' must be a repo-relative path without '..'"
        ));
    }

    let default_branch = detect_default_branch(repo_root);
    let discovery = discover_repository(repo_root, &default_branch);
    let mut exclude_globs = vec![
        "**/.git/**".to_string(),
        "**/node_modules/**".to_string(),
        "**/target/**".to_string(),
        "**/build/**".to_string(),
        "**/dist/**".to_string(),
        "**/.venv/**".to_string(),
        format!("{fixtures_rel}/**"),
    ];
    exclude_globs.sort();
    exclude_globs.dedup();

    let mut secret_rule = RuleConfig::new_base(
        "universal-secret-file-hygiene",
        RuleKind::SecretFileHygiene,
        RuleMode::Blocking,
    );
    secret_rule.description =
        "Forbid committing private keys, certificates, signing keystores, or raw secret files"
            .to_string();
    secret_rule.exclude_globs = read_gitleaks_ignore_paths(repo_root);
    secret_rule.origin = "bootstrap".to_string();
    secret_rule.remove_when =
        "Never remove unless replaced by an equivalent pre-receive secret scanner".to_string();
    secret_rule.fixtures = RuleFixtures {
        positive: format!("{fixtures_rel}/universal-secret-file-hygiene/positive"),
        negative: format!("{fixtures_rel}/universal-secret-file-hygiene/negative"),
    };

    let config = ArchRulesConfig {
        schema_version: RULES_SCHEMA_VERSION.to_string(),
        repo: RepoConfig {
            default_branch: default_branch.clone(),
            baseline_file: DEFAULT_BASELINE_FILE.to_string(),
            exclude_globs: exclude_globs.clone(),
        },
        rules: vec![secret_rule],
    };

    let mut existing_violations = Vec::new();
    for rule in &config.rules {
        existing_violations.extend(evaluate_universal_rule_on_tree(
            rule,
            &config.repo.exclude_globs,
            repo_root,
        ));
    }
    let baseline = ArchBaseline::from_violations(&existing_violations);
    let baseline_json = baseline.to_pretty_json()?;
    let config_toml = serialize_rules_toml(&config);
    let ci_workflow_yaml = render_ci_workflow(&default_branch);

    let fixture_files = vec![
        (
            "universal-secret-file-hygiene/positive/config.env.example".to_string(),
            "APP_ENV=example\n".to_string(),
        ),
        (
            "universal-secret-file-hygiene/negative/leaked.pem".to_string(),
            "FIXTURE_SECRET_FILENAME_ONLY\n".to_string(),
        ),
    ];

    Ok(BootstrapOutput {
        config,
        config_toml,
        baseline,
        baseline_json,
        discovery,
        ci_workflow_yaml,
        fixture_files,
    })
}

pub fn write_bootstrap_files(
    repo_root: &Path,
    plan: &BootstrapOutput,
    config_out: &Path,
    baseline_out: &Path,
    fixtures_root: &Path,
) -> Result<(), String> {
    let safe_config =
        resolve_contained_write_path(repo_root, config_out).map_err(|e| e.to_string())?;
    let safe_baseline =
        resolve_contained_write_path(repo_root, baseline_out).map_err(|e| e.to_string())?;
    let safe_fixtures =
        resolve_contained_write_path(repo_root, fixtures_root).map_err(|e| e.to_string())?;
    let safe_checks = resolve_contained_write_path(repo_root, Path::new(".agent-flow/checks"))
        .map_err(|e| e.to_string())?;

    if let Some(parent) = safe_config.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    }
    fs::write(&safe_config, &plan.config_toml)
        .map_err(|e| format!("failed to write {}: {e}", safe_config.display()))?;

    if let Some(parent) = safe_baseline.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    }
    fs::write(&safe_baseline, &plan.baseline_json)
        .map_err(|e| format!("failed to write {}: {e}", safe_baseline.display()))?;

    for (rel_subpath, content) in &plan.fixture_files {
        let target = safe_fixtures.join(rel_subpath);
        let safe_target =
            resolve_contained_write_path(repo_root, &target).map_err(|e| e.to_string())?;
        if let Some(parent) = safe_target.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
        }
        fs::write(&safe_target, content)
            .map_err(|e| format!("failed to write {}: {e}", safe_target.display()))?;
    }

    fs::create_dir_all(&safe_checks)
        .map_err(|e| format!("failed to create {}: {e}", safe_checks.display()))?;

    Ok(())
}

pub fn discover_repository(repo_root: &Path, default_branch: &str) -> RepoDiscoveryManifest {
    let mut rust_manifests = BTreeSet::new();
    let mut gradle_manifests = BTreeSet::new();
    let mut ts_manifests = BTreeSet::new();
    let mut python_manifests = BTreeSet::new();
    let mut swift_manifests = BTreeSet::new();
    let mut go_manifests = BTreeSet::new();
    let mut dart_manifests = BTreeSet::new();
    let mut dotnet_manifests = BTreeSet::new();
    let mut maven_manifests = BTreeSet::new();
    let mut existing_configs = BTreeSet::new();

    scan_manifests(repo_root, repo_root, 0, 4, &mut |rel_path, file_name| {
        match file_name {
            "Cargo.toml" => {
                rust_manifests.insert(rel_path.to_string());
            }
            "settings.gradle.kts" | "settings.gradle" => {
                gradle_manifests.insert(rel_path.to_string());
            }
            "tsconfig.json" | "package.json" => {
                ts_manifests.insert(rel_path.to_string());
            }
            "pyproject.toml" => {
                python_manifests.insert(rel_path.to_string());
            }
            "Package.swift" => {
                swift_manifests.insert(rel_path.to_string());
            }
            "go.mod" => {
                go_manifests.insert(rel_path.to_string());
            }
            "pubspec.yaml" => {
                dart_manifests.insert(rel_path.to_string());
            }
            "pom.xml" => {
                maven_manifests.insert(rel_path.to_string());
            }
            ".gitleaks.toml"
            | ".gitleaksignore"
            | "biome.json"
            | "detekt.yml"
            | "ruff.toml"
            | ".swiftlint.yml"
            | ".golangci.yml" => {
                existing_configs.insert(rel_path.to_string());
            }
            _ => {
                if file_name.ends_with(".csproj") || file_name.ends_with(".sln") {
                    dotnet_manifests.insert(rel_path.to_string());
                } else if file_name.starts_with(".eslintrc")
                    || file_name.starts_with("eslint.config.")
                {
                    existing_configs.insert(rel_path.to_string());
                }
            }
        }
    });

    let mut ecosystems = Vec::new();
    push_ecosystem(
        &mut ecosystems,
        "rust",
        rust_manifests,
        "graph_adapter",
        GRAPH_PROTOCOL_VERSION,
        ".agent-flow/checks/rust-module-graph.sh",
    );
    push_ecosystem(
        &mut ecosystems,
        "gradle",
        gradle_manifests,
        "graph_adapter",
        GRAPH_PROTOCOL_VERSION,
        ".agent-flow/checks/gradle-module-graph.sh",
    );
    push_ecosystem(
        &mut ecosystems,
        "typescript_javascript",
        ts_manifests,
        "graph_adapter",
        GRAPH_PROTOCOL_VERSION,
        ".agent-flow/checks/ts-module-graph.sh",
    );
    push_ecosystem(
        &mut ecosystems,
        "python",
        python_manifests,
        "graph_adapter",
        GRAPH_PROTOCOL_VERSION,
        ".agent-flow/checks/python-module-graph.sh",
    );
    push_ecosystem(
        &mut ecosystems,
        "swift_spm",
        swift_manifests,
        "graph_adapter",
        GRAPH_PROTOCOL_VERSION,
        ".agent-flow/checks/swift-package-graph.sh",
    );
    push_ecosystem(
        &mut ecosystems,
        "go",
        go_manifests,
        "graph_adapter",
        GRAPH_PROTOCOL_VERSION,
        ".agent-flow/checks/go-package-graph.sh",
    );
    push_ecosystem(
        &mut ecosystems,
        "dart_flutter",
        dart_manifests,
        "graph_adapter",
        GRAPH_PROTOCOL_VERSION,
        ".agent-flow/checks/dart-import-graph.sh",
    );
    push_ecosystem(
        &mut ecosystems,
        "dotnet",
        dotnet_manifests,
        "graph_adapter",
        GRAPH_PROTOCOL_VERSION,
        ".agent-flow/checks/dotnet-project-graph.sh",
    );
    push_ecosystem(
        &mut ecosystems,
        "maven",
        maven_manifests,
        "graph_adapter",
        GRAPH_PROTOCOL_VERSION,
        ".agent-flow/checks/maven-module-graph.sh",
    );

    RepoDiscoveryManifest {
        schema_version: DISCOVERY_SCHEMA_VERSION.to_string(),
        default_branch: default_branch.to_string(),
        ecosystems,
        existing_security_or_lint_configs: existing_configs.into_iter().collect(),
        adapter_protocols: vec![
            GRAPH_PROTOCOL_VERSION.to_string(),
            CHECK_PROTOCOL_VERSION.to_string(),
        ],
    }
}

fn push_ecosystem(
    out: &mut Vec<DetectedEcosystem>,
    name: &str,
    manifests: BTreeSet<String>,
    adapter_kind: &str,
    protocol: &str,
    slot: &str,
) {
    if manifests.is_empty() {
        return;
    }
    out.push(DetectedEcosystem {
        ecosystem: name.to_string(),
        manifests: manifests.into_iter().collect(),
        suggested_adapter_kind: adapter_kind.to_string(),
        suggested_protocol: protocol.to_string(),
        suggested_slot: slot.to_string(),
    });
}

fn scan_manifests(
    root: &Path,
    dir: &Path,
    depth: usize,
    max_depth: usize,
    visitor: &mut impl FnMut(&str, &str),
) {
    if depth > max_depth {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();

    for path in paths {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if meta.is_dir() {
            if SKIP_SCAN_DIRS.contains(&name) {
                continue;
            }
            scan_manifests(root, &path, depth + 1, max_depth, visitor);
        } else if meta.is_file()
            && let Ok(rel) = path.strip_prefix(root)
        {
            let rel_str = normalize_posix_path(&rel.to_string_lossy());
            visitor(&rel_str, name);
        }
    }
}

pub fn detect_default_branch(repo_root: &Path) -> String {
    if let Some(sym) = run_git_trim(repo_root, &["symbolic-ref", "refs/remotes/origin/HEAD"])
        && let Some(branch) = sym.strip_prefix("refs/remotes/origin/")
        && !branch.is_empty()
    {
        return branch.to_string();
    }
    if let Some(cur) = run_git_trim(repo_root, &["rev-parse", "--abbrev-ref", "HEAD"])
        && !cur.is_empty()
        && cur != "HEAD"
    {
        return cur;
    }
    "main".to_string()
}

fn read_gitleaks_ignore_paths(repo_root: &Path) -> Vec<String> {
    let ignore_path = repo_root.join(".gitleaksignore");
    let Ok(raw) = fs::read_to_string(ignore_path) else {
        return Vec::new();
    };
    let mut paths = BTreeSet::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = trimmed.split(':').collect();
        if parts.len() >= 3 {
            let candidate = normalize_posix_path(parts[1]);
            if !candidate.is_empty() && candidate.contains('/') {
                paths.insert(candidate);
            }
        }
    }
    paths.into_iter().collect()
}

fn run_git_trim(repo_root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(args)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

fn render_ci_workflow(default_branch: &str) -> String {
    format!(
        r#"name: Architecture & Pattern Lint

on:
  pull_request:
    branches: [{default_branch}]

jobs:
  af-arch-lint:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0
      - name: Run af-arch-lint
        run: |
          af-arch-lint check \
            --repo-root . \
            --config .agent-flow/arch-rules.toml \
            --base origin/{default_branch} \
            --format text
"#
    )
}
