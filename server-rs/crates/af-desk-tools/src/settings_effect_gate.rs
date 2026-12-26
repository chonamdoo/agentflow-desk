#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::feature_map::is_rust_test_file;
use crate::test_binaries::{TestBinaries, remove_cargo_package_env};

pub const DEFAULT_SETTINGS_SOURCE_PATH: &str = "server-rs/crates/af-desk-db-base/src/settings.rs";
pub const DEFAULT_SETTINGS_FN_NAME: &str = "default_settings_json";
pub const REGISTRY_PATH: &str = "tools/g3-settings-registry.json";
pub const PENDING_PATH: &str = "tools/g3-settings-pending.txt";
const MERGED_TARGET: &str = "all";

const JS_TEST_EXTS: [&str; 12] = [
    ".test.ts",
    ".test.tsx",
    ".test.js",
    ".test.jsx",
    ".test.mjs",
    ".test.cjs",
    ".spec.ts",
    ".spec.tsx",
    ".spec.js",
    ".spec.jsx",
    ".spec.mjs",
    ".spec.cjs",
];
const BLOCK_KWS: [&str; 19] = [
    "mod",
    "fn",
    "async",
    "unsafe",
    "const",
    "extern",
    "struct",
    "enum",
    "trait",
    "impl",
    "type",
    "static",
    "use",
    "macro_rules",
    "if",
    "for",
    "while",
    "loop",
    "match",
];

static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(crate) type RustCase = (String, CargoTargetKind, Option<String>, String);
pub(crate) type RustCache = BTreeMap<RustCase, Result<(), String>>;
type JsCache = BTreeMap<(String, String), Result<(), String>>;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsRegistry {
    pub schema_source: String,
    pub schema_function: String,
    pub entries: Vec<RegistryEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BehaviorRunner {
    Cargo,
    Vitest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CargoTargetKind {
    Lib,
    Test,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RegistryEntry {
    pub key: String,
    pub status: EntryStatus,
    pub consumer_path: Option<String>,
    pub consumer_symbol: Option<String>,
    pub behavior_runner: Option<BehaviorRunner>,
    pub behavior_package: Option<String>,
    pub behavior_target_kind: Option<CargoTargetKind>,
    pub behavior_target_name: Option<String>,
    pub behavior_test_path: Option<String>,
    pub behavior_test_id: Option<String>,
    pub g_id: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryStatus {
    Verified,
    Pending,
}

#[derive(Debug, Clone, Default)]
pub struct GateOptions {
    pub base_ref: Option<String>,
    pub vitest_bin: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GateReport {
    pub ok: bool,
    pub total_keys: usize,
    pub verified_count: usize,
    pub pending_count: usize,
    pub base_pending_count: Option<usize>,
    pub executed_rust_tests: usize,
    pub executed_js_tests: usize,
    pub errors: Vec<String>,
}

enum BehaviorTest {
    Cargo(RustCase),
    Vitest(String, PathBuf),
}

struct TempGuard(PathBuf);

impl Drop for TempGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let (mut repo_root, mut options, mut json_out, mut i) =
        (PathBuf::from("."), GateOptions::default(), false, 0usize);
    while i < args.len() {
        let flag = args[i].as_str();
        match flag {
            "--repo-root" | "--base" | "--vitest-bin" => {
                let no_dash = flag == "--base";
                let Some(v) = args
                    .get(i + 1)
                    .filter(|s| !s.is_empty() && (!no_dash || !s.starts_with('-')))
                else {
                    let _ = writeln!(stderr, "ERROR: {flag} requires a valid value");
                    return 2;
                };
                if flag == "--repo-root" {
                    repo_root = PathBuf::from(v);
                } else if flag == "--base" {
                    options.base_ref = Some(v.clone());
                } else {
                    options.vitest_bin = Some(PathBuf::from(v));
                }
                i += 2;
            }
            "--json" => {
                json_out = true;
                i += 1;
            }
            "-h" | "--help" => {
                let _ = writeln!(
                    stdout,
                    "Usage: af-desk-tools settings-effect-gate [--repo-root <path>] [--base <git-ref>] [--vitest-bin <path>] [--json]"
                );
                return 0;
            }
            other => {
                let _ = writeln!(stderr, "ERROR: unknown argument: {other}");
                return 2;
            }
        }
    }
    let report = check_repo_with_options(&repo_root, &options);
    if json_out {
        match serde_json::to_string_pretty(&report) {
            Ok(s) => {
                let _ = writeln!(stdout, "{s}");
            }
            Err(err) => {
                let _ = writeln!(stderr, "ERROR: serialize failed: {err}");
                return 1;
            }
        }
    } else if report.ok {
        let _ = writeln!(
            stdout,
            "g3-settings-gate PASS: verified={} pending={} total={} rust={} js={}",
            report.verified_count,
            report.pending_count,
            report.total_keys,
            report.executed_rust_tests,
            report.executed_js_tests
        );
    } else {
        for err in &report.errors {
            let _ = writeln!(stderr, "g3-settings-gate FAIL: {err}");
        }
    }
    i32::from(!report.ok)
}

pub fn check_repo(repo_root: &Path, base_ref: Option<&str>) -> GateReport {
    check_repo_with_options(
        repo_root,
        &GateOptions {
            base_ref: base_ref.map(ToOwned::to_owned),
            vitest_bin: None,
        },
    )
}

pub fn check_repo_with_options(repo_root: &Path, options: &GateOptions) -> GateReport {
    check_repo_with_test_binaries(repo_root, options, None)
}

pub fn check_repo_with_test_binaries(
    repo_root: &Path,
    options: &GateOptions,
    test_binaries: Option<&TestBinaries>,
) -> GateReport {
    let mut report = GateReport {
        ok: false,
        total_keys: 0,
        verified_count: 0,
        pending_count: 0,
        base_pending_count: None,
        executed_rust_tests: 0,
        executed_js_tests: 0,
        errors: Vec::new(),
    };
    let Ok(canon_root) = fs::canonicalize(repo_root) else {
        report
            .errors
            .push(format!("failed to canonicalize `{}`", repo_root.display()));
        return report;
    };
    let errors = &mut report.errors;
    let schema_keys = read_safe_repo_file(&canon_root, repo_root, DEFAULT_SETTINGS_SOURCE_PATH)
        .and_then(|(_, src)| extract_persisted_settings_keys(&src))
        .unwrap_or_else(|e| {
            errors.push(format!("{DEFAULT_SETTINGS_SOURCE_PATH}: {e}"));
            BTreeSet::new()
        });
    let registry: Option<SettingsRegistry> =
        read_safe_repo_file(&canon_root, repo_root, REGISTRY_PATH)
            .map_err(|e| format!("{REGISTRY_PATH}: {e}"))
            .and_then(|(_, raw)| {
                serde_json::from_str(&raw).map_err(|e| format!("parse {REGISTRY_PATH}: {e}"))
            })
            .map(Some)
            .unwrap_or_else(|e| {
                errors.push(e);
                None
            });
    let pending_entries = read_safe_repo_file(&canon_root, repo_root, PENDING_PATH)
        .map(|(_, raw)| parse_pending_list(&raw, PENDING_PATH, errors))
        .unwrap_or_else(|e| {
            errors.push(format!("{PENDING_PATH}: {e}"));
            Vec::new()
        });

    let (mut verified_count, mut pending_reg, mut pending_nums, mut seen_keys) =
        (0usize, BTreeMap::new(), BTreeMap::new(), BTreeSet::new());
    let (mut rust_cache, mut js_cache) = (RustCache::new(), JsCache::new());

    if let Some(reg) = registry.as_ref() {
        if reg.schema_source != DEFAULT_SETTINGS_SOURCE_PATH {
            errors.push(format!("{REGISTRY_PATH}: schemaSource mismatch"));
        }
        if reg.schema_function != DEFAULT_SETTINGS_FN_NAME {
            errors.push(format!("{REGISTRY_PATH}: schemaFunction mismatch"));
        }
        let mut planned_keys = BTreeSet::new();
        let cases: BTreeSet<RustCase> = reg
            .entries
            .iter()
            .filter(|e| planned_keys.insert(&e.key) && e.status == EntryStatus::Verified)
            .filter_map(|e| match plan_behavior_test(&canon_root, repo_root, e) {
                Ok(BehaviorTest::Cargo(case)) => Some(case),
                _ => None,
            })
            .collect();
        rust_cache = run_cargo_tests(&canon_root, &cases, test_binaries);
        for entry in &reg.entries {
            if !seen_keys.insert(entry.key.clone()) {
                errors.push(format!("{REGISTRY_PATH}: duplicate entry `{}`", entry.key));
                continue;
            }
            match entry.status {
                EntryStatus::Verified => {
                    verified_count += 1;
                    if let Err(err) = verify_verified_entry(
                        &canon_root,
                        repo_root,
                        options,
                        entry,
                        &rust_cache,
                        &mut js_cache,
                    ) {
                        errors.push(err);
                    }
                }
                EntryStatus::Pending => {
                    let Some((g_id, num)) = entry
                        .g_id
                        .as_deref()
                        .and_then(|s| parse_g_id_num(s).map(|n| (s, n)))
                    else {
                        errors.push(format!(
                            "{REGISTRY_PATH}: pending key `{}` requires G3-NNN gId",
                            entry.key
                        ));
                        continue;
                    };
                    if entry.reason.as_deref().is_none_or(|s| s.trim().is_empty()) {
                        errors.push(format!(
                            "{REGISTRY_PATH}: pending key `{}` missing reason",
                            entry.key
                        ));
                    }
                    if let Some((prev_id, prev_key)) =
                        pending_nums.insert(num, (g_id.to_string(), entry.key.clone()))
                    {
                        errors.push(format!(
                            "{REGISTRY_PATH}: duplicate numeric pending gId `{g_id}` (with `{prev_id}` on `{prev_key}`)"
                        ));
                    }
                    pending_reg.insert(g_id.to_string(), entry.key.clone());
                }
            }
        }
        if !schema_keys.is_empty() {
            for k in schema_keys.difference(&seen_keys) {
                errors.push(format!("unregistered persisted setting `{k}`"));
            }
            for k in seen_keys.difference(&schema_keys) {
                errors.push(format!("stale registry entry `{k}`"));
            }
        }
    }

    let pending_file_map: BTreeMap<String, String> = pending_entries.iter().cloned().collect();
    for (g_id, key) in &pending_reg {
        match pending_file_map.get(g_id) {
            Some(fk) if fk == key => {}
            Some(fk) => errors.push(format!(
                "{PENDING_PATH}: `{g_id}` -> `{fk}`, expected `{key}`"
            )),
            None => errors.push(format!("{PENDING_PATH}: missing `{g_id}` for `{key}`")),
        }
    }
    for (g_id, key) in &pending_file_map {
        if !pending_reg.contains_key(g_id) {
            errors.push(format!(
                "stale allowlist entry `{g_id}` (`{key}`) in {PENDING_PATH}"
            ));
        }
    }
    report.base_pending_count = options
        .base_ref
        .as_deref()
        .and_then(|b| check_shrink_only_against_base(repo_root, b, &pending_file_map, errors));
    report.ok = report.errors.is_empty();
    report.total_keys = schema_keys.len();
    report.verified_count = verified_count;
    report.pending_count = pending_entries.len();
    report.executed_rust_tests = rust_cache.len();
    report.executed_js_tests = js_cache.len();
    report
}

pub(crate) fn validate_safe_repo_file(
    canon_root: &Path,
    repo_root: &Path,
    rel: &str,
) -> Result<(String, PathBuf), String> {
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.contains('\\')
        || !Path::new(rel)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(format!("unsafe relative path `{rel}`"));
    }
    let mut cur = repo_root.to_path_buf();
    for comp in Path::new(rel).components() {
        cur.push(comp);
        if fs::symlink_metadata(&cur)
            .map_err(|e| format!("missing `{rel}`: {e}"))?
            .file_type()
            .is_symlink()
        {
            return Err(format!("symlink path `{rel}` is not allowed"));
        }
    }
    if !fs::symlink_metadata(&cur)
        .map_err(|e| format!("missing `{rel}`: {e}"))?
        .is_file()
    {
        return Err(format!("path `{rel}` is not a regular file"));
    }
    let canon_file =
        fs::canonicalize(&cur).map_err(|e| format!("canonicalize `{rel}` failed: {e}"))?;
    let rel_canon = canon_file
        .strip_prefix(canon_root)
        .map_err(|_| format!("path `{rel}` escapes repo root"))?;
    Ok((rel_canon.to_string_lossy().replace('\\', "/"), canon_file))
}

pub(crate) fn read_safe_repo_file(
    canon_root: &Path,
    repo_root: &Path,
    rel: &str,
) -> Result<(String, String), String> {
    let (canon_posix, canon_file) = validate_safe_repo_file(canon_root, repo_root, rel)?;
    Ok((
        canon_posix,
        fs::read_to_string(&canon_file).map_err(|e| format!("read failed: {e}"))?,
    ))
}

fn req_field<'a>(opt: &'a Option<String>, key: &str, field: &str) -> Result<&'a str, String> {
    opt.as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{REGISTRY_PATH}: key `{key}` missing {field}"))
}

fn verify_verified_entry(
    canon_root: &Path,
    repo_root: &Path,
    options: &GateOptions,
    entry: &RegistryEntry,
    rust_cache: &RustCache,
    js_cache: &mut JsCache,
) -> Result<(), String> {
    let key = &entry.key;
    let behavior = plan_behavior_test(canon_root, repo_root, entry)?;
    let test_id = req_field(&entry.behavior_test_id, key, "behaviorTestId")?;
    let result = match behavior {
        BehaviorTest::Cargo(case) => cargo_test_result(rust_cache, &case),
        BehaviorTest::Vitest(canon_rel, canon_abs) => js_cache
            .entry((canon_rel.clone(), test_id.to_string()))
            .or_insert_with(|| {
                run_vitest_test(
                    canon_root,
                    options.vitest_bin.as_deref(),
                    &canon_rel,
                    &canon_abs,
                    test_id,
                )
            })
            .clone(),
    };
    result.map_err(|m| format!("key `{key}` test `{test_id}` failed: {m}"))
}

fn plan_behavior_test(
    canon_root: &Path,
    repo_root: &Path,
    entry: &RegistryEntry,
) -> Result<BehaviorTest, String> {
    let key = &entry.key;
    if entry.g_id.is_some() || entry.reason.is_some() {
        return Err(format!(
            "{REGISTRY_PATH}: verified `{key}` must not set gId/reason"
        ));
    }
    let c_path = req_field(&entry.consumer_path, key, "consumerPath")?;
    let c_sym = req_field(&entry.consumer_symbol, key, "consumerSymbol")?;
    let runner = entry
        .behavior_runner
        .ok_or_else(|| format!("{REGISTRY_PATH}: `{key}` missing behaviorRunner"))?;
    let test_path = req_field(&entry.behavior_test_path, key, "behaviorTestPath")?;
    let test_id = req_field(&entry.behavior_test_id, key, "behaviorTestId")?;
    if test_id.starts_with('-') || test_id.contains('\n') || test_id.contains('\r') {
        return Err(format!(
            "{REGISTRY_PATH}: invalid behaviorTestId `{test_id}` for `{key}`"
        ));
    }
    if is_rust_test_file(c_path) || is_js_test_file(c_path) {
        return Err(format!(
            "{REGISTRY_PATH}: consumerPath `{c_path}` for `{key}` must be prod code"
        ));
    }
    let (c_rel, c_raw) = read_safe_repo_file(canon_root, repo_root, c_path)
        .map_err(|e| format!("invalid consumerPath `{c_path}` for `{key}`: {e}"))?;
    if is_rust_test_file(&c_rel) || is_js_test_file(&c_rel) {
        return Err(format!(
            "{REGISTRY_PATH}: canonical consumerPath `{c_rel}` is a test file"
        ));
    }
    let has_sym = if c_rel.ends_with(".rs") {
        contains_code_identifier(&strip_rust_cfg_test(&c_raw), c_sym, false)
    } else {
        contains_code_identifier(&c_raw, c_sym, true)
    };
    if !has_sym {
        return Err(format!(
            "consumer symbol `{c_sym}` not found in `{c_path}` for `{key}`"
        ));
    }

    let (canon_rel, canon_abs) = validate_safe_repo_file(canon_root, repo_root, test_path)
        .map_err(|e| format!("invalid behaviorTestPath `{test_path}` for `{key}`: {e}"))?;

    match runner {
        BehaviorRunner::Cargo => {
            let pkg = req_field(&entry.behavior_package, key, "behaviorPackage")?;
            if pkg.starts_with('-') || pkg.chars().any(char::is_whitespace) {
                return Err(format!("{REGISTRY_PATH}: invalid behaviorPackage `{pkg}`"));
            }
            let kind = entry
                .behavior_target_kind
                .ok_or_else(|| format!("{REGISTRY_PATH}: `{key}` missing behaviorTargetKind"))?;
            if !canon_rel.ends_with(".rs") {
                return Err(format!(
                    "{REGISTRY_PATH}: cargo path `{test_path}` must be .rs"
                ));
            }
            let target_name = match kind {
                CargoTargetKind::Lib => {
                    if entry.behavior_target_name.is_some()
                        || format!("/{canon_rel}").contains("/tests/")
                    {
                        return Err(format!(
                            "{REGISTRY_PATH}: invalid lib target metadata for `{key}`"
                        ));
                    }
                    None
                }
                CargoTargetKind::Test => {
                    let name = req_field(&entry.behavior_target_name, key, "behaviorTargetName")?;
                    if name.starts_with('-')
                        || name.chars().any(char::is_whitespace)
                        || !rust_test_path_matches_target(&canon_rel, name)
                    {
                        return Err(format!(
                            "{REGISTRY_PATH}: path `{test_path}` mismatches target `{name}`"
                        ));
                    }
                    Some(name.to_string())
                }
            };
            Ok(BehaviorTest::Cargo((
                pkg.to_string(),
                kind,
                target_name,
                test_id.to_string(),
            )))
        }
        BehaviorRunner::Vitest => {
            if entry.behavior_target_kind.is_some() || entry.behavior_target_name.is_some() {
                return Err(format!(
                    "{REGISTRY_PATH}: vitest `{key}` must not set cargo fields"
                ));
            }
            if !is_js_test_file(&canon_rel) {
                return Err(format!(
                    "{REGISTRY_PATH}: vitest path `{test_path}` must be JS/TS test"
                ));
            }
            Ok(BehaviorTest::Vitest(canon_rel, canon_abs))
        }
    }
}

pub(crate) fn rust_test_path_matches_target(canon_rel: &str, target_name: &str) -> bool {
    if !format!("/{canon_rel}").contains("/tests/") {
        return false;
    }
    let path = Path::new(canon_rel);
    if path.file_stem().and_then(|s| s.to_str()) == Some(target_name) {
        return true;
    }
    let file_name = path.file_name().and_then(|s| s.to_str());
    let parent_name = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str());
    matches!(file_name, Some("main.rs" | "mod.rs")) && parent_name == Some(target_name)
}

pub(crate) fn run_cargo_tests(
    canon_root: &Path,
    cases: &BTreeSet<RustCase>,
    test_binaries: Option<&TestBinaries>,
) -> RustCache {
    let mut groups: BTreeMap<(&str, CargoTargetKind, Option<&str>), Vec<&str>> = BTreeMap::new();
    for (package, kind, target_name, test_id) in cases {
        groups
            .entry((package.as_str(), *kind, target_name.as_deref()))
            .or_default()
            .push(test_id.as_str());
    }
    let mut results = RustCache::new();
    for ((package, kind, target_name), test_ids) in groups {
        let verdicts = run_cargo_test_group(
            canon_root,
            package,
            kind,
            target_name,
            &test_ids,
            test_binaries,
        )
        .unwrap_or_else(|e| vec![Err(e); test_ids.len()]);
        for (test_id, verdict) in test_ids.into_iter().zip(verdicts) {
            let case = (
                package.to_string(),
                kind,
                target_name.map(str::to_string),
                test_id.to_string(),
            );
            results.insert(case, verdict);
        }
    }
    results
}

pub(crate) fn cargo_test_result(results: &RustCache, case: &RustCase) -> Result<(), String> {
    results
        .get(case)
        .cloned()
        .unwrap_or_else(|| Err("cargo test was not executed".to_string()))
}

fn run_cargo_test_group(
    canon_root: &Path,
    package: &str,
    target_kind: CargoTargetKind,
    target_name: Option<&str>,
    test_ids: &[&str],
    test_binaries: Option<&TestBinaries>,
) -> Result<Vec<Result<(), String>>, String> {
    let manifest_path = canon_root.join("server-rs/Cargo.toml");
    let merged_module = match (target_kind, target_name) {
        (CargoTargetKind::Test, Some(name)) => merged_test_modules(canon_root, package)?
            .contains(name)
            .then_some(name),
        _ => None,
    };
    let filters: Vec<String> = test_ids
        .iter()
        .map(|id| merged_module.map_or_else(|| id.to_string(), |module| format!("{module}::{id}")))
        .collect();
    if !manifest_path.is_file() {
        return Err(format!("missing `{}`", manifest_path.display()));
    }
    let test_target = match target_kind {
        CargoTargetKind::Lib => None,
        CargoTargetKind::Test if merged_module.is_some() => Some(MERGED_TARGET),
        CargoTargetKind::Test => Some(target_name.ok_or("missing target name")?),
    };
    let prebuilt = test_binaries.and_then(|list| list.find(package, test_target));
    let (mut cmd, runner, launcher) = match prebuilt {
        Some(binary) => (
            binary.command(&canon_root.join("server-rs/crates").join(package))?,
            "test binary",
            "test binary",
        ),
        None => (
            cargo_test_command(&manifest_path, package, test_target),
            "cargo",
            "cargo test",
        ),
    };
    let out = cmd
        .arg("--exact")
        .arg("--test-threads=1")
        .args(&filters)
        .env_remove("RUST_TEST_NOCAPTURE")
        .output()
        .map_err(|e| format!("{launcher} exec failed: {e}"))?;
    let exit_error = (!out.status.success()).then(|| {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let tail: Vec<&str> = stderr.lines().rev().take(4).collect();
        format!(
            "{runner} exited {} for `{package}`: {}",
            out.status,
            tail.into_iter().rev().collect::<Vec<_>>().join(" | ")
        )
    });
    let filter_refs: Vec<&str> = filters.iter().map(String::as_str).collect();
    let verdicts = judge_cargo_test_output(
        &String::from_utf8_lossy(&out.stdout),
        exit_error.as_deref(),
        &filter_refs,
    );
    Ok(verdicts
        .into_iter()
        .zip(filter_refs.iter().zip(test_ids))
        .map(|(verdict, (filter, id))| verdict.map_err(|message| message.replace(filter, id)))
        .collect())
}

fn cargo_test_command(manifest_path: &Path, package: &str, test_target: Option<&str>) -> Command {
    let mut cmd = Command::new("cargo");
    remove_cargo_package_env(&mut cmd);
    cmd.arg("test")
        .arg("--manifest-path")
        .arg(manifest_path)
        .arg("--locked")
        .arg("-p")
        .arg(package);
    if package == "af-desk-server" {
        cmd.args(["--features", "test-support"]);
    }
    match test_target {
        None => cmd.arg("--lib"),
        Some(name) => cmd.arg("--test").arg(name),
    };
    cmd.arg("--");
    cmd
}

fn merged_test_modules(canon_root: &Path, package: &str) -> Result<BTreeSet<String>, String> {
    let rel = format!("server-rs/crates/{package}/tests/suite/{MERGED_TARGET}.rs");
    let source = match fs::read_to_string(canon_root.join(&rel)) {
        Ok(source) => source,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        Err(e) => return Err(format!("read `{rel}` failed: {e}")),
    };
    parse_merged_test_modules(&source)
        .map_err(|line| format!("unrecognized merged test list `{rel}` at line {line}"))
}

fn parse_merged_test_modules(source: &str) -> Result<BTreeSet<String>, usize> {
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut modules = BTreeSet::new();
    let mut pending_path = None;
    for (index, line) in source.lines().enumerate() {
        let number = index + 1;
        if let Some(path) = line
            .strip_prefix("#[path = \"../")
            .and_then(|rest| rest.strip_suffix(".rs\"]"))
        {
            if pending_path.is_some()
                || path.is_empty()
                || !path.bytes().all(|b| is_word(b) || b == b'/')
            {
                return Err(number);
            }
            pending_path = Some(path);
        } else if let Some(name) = line
            .strip_prefix("mod ")
            .and_then(|rest| rest.strip_suffix(';'))
        {
            let path = pending_path.take().ok_or(number)?;
            if name.is_empty() || !name.bytes().all(is_word) {
                return Err(number);
            }
            if !path.contains('/') {
                if path != name {
                    return Err(number);
                }
                modules.insert(name.to_string());
            }
        } else if !line.is_empty() || pending_path.is_some() {
            return Err(number);
        }
    }
    if pending_path.is_some() {
        return Err(source.lines().count());
    }
    Ok(modules)
}

fn judge_cargo_test_output(
    stdout: &str,
    exit_error: Option<&str>,
    test_ids: &[&str],
) -> Vec<Result<(), String>> {
    let mut text = stdout.to_string();
    for id in test_ids {
        text = text.replace(
            &format!("test {id} has been running for over 60 seconds\n"),
            "",
        );
    }
    let lines: Vec<&str> = text.lines().map(|l| l.trim_end_matches('\r')).collect();
    let results = lines
        .split(|l| *l == "failures:")
        .next()
        .unwrap_or_default();
    let has_result = |id: &str, word: &str| {
        let expected = format!("test {id} ... {word}");
        results.contains(&expected.as_str())
    };
    let passed: Vec<bool> = test_ids.iter().map(|id| has_result(id, "ok")).collect();
    let ok_count = passed.iter().filter(|ok| **ok).count();
    let summaries: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| l.starts_with("test result: "))
        .collect();
    let integrity = if ok_count == test_ids.len() {
        exit_error.map_or_else(
            || verify_clean_summary(&summaries, ok_count),
            |e| Err(e.to_string()),
        )
    } else {
        match summaries.last() {
            Some(summary) if summary_counts(summary)[0].is_none_or(|p| p < ok_count) => {
                Err(format!("unexpected counts in `{summary}`"))
            }
            _ => Ok(()),
        }
    };
    if let Err(message) = integrity {
        return vec![Err(message); test_ids.len()];
    }
    test_ids
        .iter()
        .zip(passed)
        .map(|(id, ok)| {
            if ok {
                return Ok(());
            }
            Err(match exit_error {
                Some(exit) if summaries.is_empty() || has_result(id, "FAILED") => {
                    captured_tail(&lines, id)
                        .map_or_else(|| exit.to_string(), |tail| format!("{exit} | {tail}"))
                }
                _ => format!("missing `test {id} ... ok`"),
            })
        })
        .collect()
}

fn verify_clean_summary(summaries: &[&str], passed: usize) -> Result<(), String> {
    let [summary] = summaries else {
        return Err(format!(
            "expected 1 summary line, found {}",
            summaries.len()
        ));
    };
    if !summary.starts_with("test result: ok. ") {
        return Err(format!("bad summary `{summary}`"));
    }
    if summary_counts(summary) != [Some(passed), Some(0), Some(0), Some(0)] {
        return Err(format!("unexpected counts in `{summary}`"));
    }
    Ok(())
}

fn summary_counts(summary: &str) -> [Option<usize>; 4] {
    let mut counts = [None; 4];
    let fields = summary.split_once(". ").map_or("", |(_, rest)| rest);
    for part in fields.split(';') {
        let mut w = part.split_whitespace();
        if let (Some(n), Some(label)) = (w.next().and_then(|s| s.parse::<usize>().ok()), w.next())
            && let Some(slot) = ["passed", "failed", "ignored", "measured"]
                .iter()
                .position(|name| *name == label)
        {
            counts[slot] = Some(n);
        }
    }
    counts
}

fn captured_tail(lines: &[&str], test_id: &str) -> Option<String> {
    let header = format!("---- {test_id} stdout ----");
    let start = lines.iter().position(|l| *l == header)?;
    let block: Vec<&str> = lines[start + 1..]
        .iter()
        .copied()
        .take_while(|l| !l.starts_with("---- ") && *l != "failures:")
        .filter(|l| !l.is_empty())
        .collect();
    let from = block
        .iter()
        .rposition(|l| l.contains("panicked at"))
        .unwrap_or_else(|| block.len().saturating_sub(4));
    Some(block[from..block.len().min(from + 4)].join(" | "))
}

fn escape_vitest_test_pattern(test_id: &str) -> String {
    let mut out = String::with_capacity(test_id.len() + 16);
    out.push('^');
    for ch in test_id.chars() {
        if ch == ' ' {
            out.push_str("(?: > | )");
        } else {
            if matches!(
                ch,
                '\\' | '.' | '+' | '*' | '?' | '(' | ')' | '|' | '[' | ']' | '{' | '}' | '^' | '$'
            ) {
                out.push('\\');
            }
            out.push(ch);
        }
    }
    out.push('$');
    out
}

fn run_vitest_test(
    canon_root: &Path,
    vitest_bin_override: Option<&Path>,
    canon_rel_test_path: &str,
    canon_test_abs: &Path,
    test_id: &str,
) -> Result<(), String> {
    let vitest_bin = match vitest_bin_override {
        Some(bin) if bin.is_absolute() => bin.to_path_buf(),
        Some(bin) => std::env::current_dir()
            .map_err(|e| format!("current_dir failed: {e}"))?
            .join(bin),
        None => canon_root.join("app/node_modules/.bin/vitest"),
    };
    if !vitest_bin.is_file() {
        return Err(format!("vitest not found at `{}`", vitest_bin.display()));
    }
    let app_dir = canon_root.join("app");
    let (work_dir, test_arg) = if app_dir.is_dir()
        && let Ok(rel) = canon_test_abs.strip_prefix(&app_dir)
    {
        (app_dir, rel.to_string_lossy().replace('\\', "/"))
    } else {
        (canon_root.to_path_buf(), canon_rel_test_path.to_string())
    };
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp_json = TempGuard(std::env::temp_dir().join(format!(
        "af-g3-vitest-{}-{nanos}-{seq}.json",
        std::process::id()
    )));
    let out = Command::new(&vitest_bin)
        .current_dir(&work_dir)
        .args([
            "run",
            &test_arg,
            "-t",
            &escape_vitest_test_pattern(test_id),
            "--reporter=json",
            "--outputFile",
        ])
        .arg(&temp_json.0)
        .output()
        .map_err(|e| format!("vitest exec failed: {e}"))?;
    if !out.status.success() {
        let (se, so) = (
            String::from_utf8_lossy(&out.stderr),
            String::from_utf8_lossy(&out.stdout),
        );
        return Err(format!(
            "vitest exited {}: {}",
            out.status,
            if se.trim().is_empty() {
                so.trim()
            } else {
                se.trim()
            }
        ));
    }
    let raw_json =
        fs::read_to_string(&temp_json.0).map_err(|e| format!("read vitest json failed: {e}"))?;
    let v: serde_json::Value =
        serde_json::from_str(&raw_json).map_err(|e| format!("parse vitest json failed: {e}"))?;
    let ok = v["success"].as_bool() == Some(true);
    let passed = v["numPassedTests"].as_u64().unwrap_or(0);
    let failed = v["numFailedTests"].as_u64().unwrap_or(1);
    let pending = v["numPendingTests"].as_u64().unwrap_or(1);
    let todo = v["numTodoTests"].as_u64().unwrap_or(1);
    if !ok || failed != 0 || todo != 0 || passed == 0 {
        return Err(format!(
            "vitest failed (ok={ok}, passed={passed}, failed={failed}, todo={todo})"
        ));
    }
    let Some([suite]) = v["testResults"].as_array().map(Vec::as_slice) else {
        return Err("expected 1 vitest suite result".to_string());
    };
    let s_name = suite["name"].as_str().unwrap_or("");
    let canon_suite =
        fs::canonicalize(s_name).map_err(|e| format!("canonicalize `{s_name}` failed: {e}"))?;
    if canon_suite != canon_test_abs || suite["status"].as_str() != Some("passed") {
        return Err(format!("suite `{s_name}` status mismatch"));
    }
    let assertions = suite["assertionResults"]
        .as_array()
        .ok_or("missing assertionResults")?;
    let other_skipped = assertions
        .iter()
        .filter(|a| {
            a["fullName"].as_str() != Some(test_id) && a["status"].as_str() == Some("skipped")
        })
        .count() as u64;
    if pending != other_skipped {
        return Err(format!(
            "vitest pending={pending} != filtered siblings={other_skipped}"
        ));
    }
    let matched: Vec<_> = assertions
        .iter()
        .filter(|a| a["fullName"].as_str() == Some(test_id))
        .collect();
    if matched.is_empty()
        || matched
            .iter()
            .any(|a| a["status"].as_str() != Some("passed"))
    {
        return Err(format!("vitest assertion `{test_id}` missing or failed"));
    }
    Ok(())
}

fn parse_pending_list(raw: &str, label: &str, errors: &mut Vec<String>) -> Vec<(String, String)> {
    parse_pending_list_with_prefix(raw, label, "G3-", errors)
}

pub(crate) fn parse_pending_list_with_prefix(
    raw: &str,
    label: &str,
    prefix: &str,
    errors: &mut Vec<String>,
) -> Vec<(String, String)> {
    let (mut entries, mut seen_nums, mut prev_num) =
        (Vec::new(), BTreeSet::new(), None::<(u64, String)>);
    for (idx, raw_line) in raw.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let (line_no, cols) = (idx + 1, line.split('\t').collect::<Vec<_>>());
        if cols.len() != 3 || cols.iter().any(|c| c.trim().is_empty()) {
            errors.push(format!(
                "{label}:{line_no}: expected 3 tab-separated columns"
            ));
            continue;
        }
        let (g_id, key) = (cols[0].trim(), cols[1].trim());
        let Some(num) = parse_prefixed_g_id(g_id, prefix) else {
            errors.push(format!("{label}:{line_no}: invalid pending ID `{g_id}`"));
            continue;
        };
        if !seen_nums.insert(num) {
            errors.push(format!(
                "{label}:{line_no}: duplicate numeric pending ID `{g_id}` (number {num})"
            ));
            continue;
        }
        if let Some((prev_n, prev_id)) = prev_num.as_ref()
            && num <= *prev_n
        {
            errors.push(format!(
                "{label}:{line_no}: pending IDs must be sorted (`{g_id}` follows `{prev_id}`)"
            ));
        }
        prev_num = Some((num, g_id.to_string()));
        entries.push((g_id.to_string(), key.to_string()));
    }
    entries
}

fn run_git_stdout(
    repo_root: &Path,
    args: &[&str],
    err_ctx: &str,
    errors: &mut Vec<String>,
) -> Option<String> {
    match Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(args)
        .output()
    {
        Ok(out) if out.status.success() => Some(String::from_utf8_lossy(&out.stdout).into_owned()),
        Ok(out) => {
            errors.push(format!(
                "{err_ctx}: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
            None
        }
        Err(err) => {
            errors.push(format!("{err_ctx}: {err}"));
            None
        }
    }
}

pub(crate) fn check_shrink_only_for(
    repo_root: &Path,
    base_ref: &str,
    pending_path: &str,
    registry_path: &str,
    prefix: &str,
    current_map: &BTreeMap<String, String>,
    errors: &mut Vec<String>,
) -> Option<usize> {
    if base_ref.is_empty() || base_ref.starts_with('-') {
        errors.push(format!("invalid git base ref `{base_ref}`"));
        return None;
    }
    let rev = format!("{base_ref}^{{commit}}");
    let sha = run_git_stdout(
        repo_root,
        &["rev-parse", "--verify", "--end-of-options", &rev],
        "invalid git base ref",
        errors,
    )?
    .trim()
    .to_string();
    let tree = run_git_stdout(
        repo_root,
        &[
            "ls-tree",
            "--name-only",
            &sha,
            "--",
            pending_path,
            registry_path,
        ],
        "ls-tree failed",
        errors,
    )?;
    let present: BTreeSet<&str> = tree
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if !present.contains(pending_path) {
        if present.contains(registry_path) {
            errors.push(format!("base `{base_ref}` has {registry_path} without {pending_path}; refusing to bypass shrink-only check"));
        }
        return None;
    }
    let spec = format!("{sha}:{pending_path}");
    let raw_base = run_git_stdout(
        repo_root,
        &["show", &spec],
        &format!("read `{spec}` failed"),
        errors,
    )?;
    let base_entries = parse_pending_list_with_prefix(&raw_base, &spec, prefix, errors);
    let base_map: BTreeMap<String, String> = base_entries.iter().cloned().collect();
    for (g_id, key) in current_map {
        match base_map.get(g_id) {
            None => errors.push(format!(
                "shrink-only violation against `{base_ref}`: new pending ID `{g_id}` (`{key}`)"
            )),
            Some(bk) if bk != key => errors.push(format!(
                "shrink-only violation against `{base_ref}`: `{g_id}` `{bk}` -> `{key}`"
            )),
            Some(_) => {}
        }
    }
    Some(base_entries.len())
}

fn check_shrink_only_against_base(
    repo_root: &Path,
    base_ref: &str,
    current_map: &BTreeMap<String, String>,
    errors: &mut Vec<String>,
) -> Option<usize> {
    check_shrink_only_for(
        repo_root,
        base_ref,
        PENDING_PATH,
        REGISTRY_PATH,
        "G3-",
        current_map,
        errors,
    )
}

pub(crate) fn parse_prefixed_g_id(s: &str, prefix: &str) -> Option<u64> {
    let digits = s.strip_prefix(prefix)?;
    (digits.len() >= 3 && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| digits.parse::<u64>().ok())
        .flatten()
}

fn parse_g_id_num(s: &str) -> Option<u64> {
    parse_prefixed_g_id(s, "G3-")
}

fn is_js_test_file(rel: &str) -> bool {
    JS_TEST_EXTS.iter().any(|ext| rel.ends_with(ext))
}

fn id0(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn id1(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn scan_ident_end(bytes: &[u8], mut pos: usize) -> usize {
    pos += 1;
    while pos < bytes.len() && id1(bytes[pos]) {
        pos += 1;
    }
    pos
}

fn contains_code_identifier(source: &str, target: &str, is_js: bool) -> bool {
    if target.is_empty() {
        return false;
    }
    let (bytes, mut pos) = (source.as_bytes(), 0usize);
    while pos < bytes.len() {
        let skipped = if is_js {
            skip_rust_comment(bytes, pos).or_else(|| {
                let ch = *bytes.get(pos)?;
                matches!(ch, b'"' | b'\'' | b'`').then(|| scan_quoted_end(bytes, pos + 1, ch))
            })
        } else {
            skip_rust_non_code(bytes, pos)
        };
        if let Some(next) = skipped {
            pos = next;
            continue;
        }
        if id0(bytes[pos]) {
            let end = scan_ident_end(bytes, pos);
            if &source[pos..end] == target {
                return true;
            }
            pos = end;
            continue;
        }
        pos += 1;
    }
    false
}

pub(crate) fn strip_rust_cfg_test(source: &str) -> String {
    let bytes = source.as_bytes();
    let (mut prod, mut copy_from, mut pos) = (String::with_capacity(source.len()), 0usize, 0usize);
    while pos < bytes.len() {
        if let Some(next) = skip_rust_non_code(bytes, pos) {
            pos = next;
            continue;
        }
        if bytes[pos] == b'#' && bytes.get(pos + 1) == Some(&b'[') {
            let (attr_start, mut cursor, mut has_cfg_test) = (pos, pos, false);
            while cursor < bytes.len()
                && bytes[cursor] == b'#'
                && bytes.get(cursor + 1) == Some(&b'[')
            {
                let Some(attr_close) = find_matching_delim(bytes, cursor + 1, b'[', b']') else {
                    break;
                };
                if normalize_attr(&source[cursor..=attr_close]) == "#[cfg(test)]" {
                    has_cfg_test = true;
                }
                cursor = skip_rust_ws_comments(bytes, attr_close + 1);
            }
            if has_cfg_test && let Some(item_end) = find_rust_cfg_test_extent(source, bytes, cursor)
            {
                prod.push_str(&source[copy_from..attr_start]);
                prod.push(' ');
                pos = item_end + 1;
                copy_from = pos;
                continue;
            }
            pos = cursor.max(pos + 1);
            continue;
        }
        pos += 1;
    }
    prod.push_str(&source[copy_from..]);
    prod
}

fn find_rust_cfg_test_extent(source: &str, bytes: &[u8], start: usize) -> Option<usize> {
    let mut pos = skip_rust_ws_comments(bytes, start);
    let (mut first_kw, mut is_use, mut is_block_item) = ("", false, false);
    if pos < bytes.len() && id0(bytes[pos]) {
        let mut peek = pos;
        let first_end = scan_ident_end(bytes, peek);
        if &source[peek..first_end] == "pub" {
            peek = skip_rust_ws_comments(bytes, first_end);
            if bytes.get(peek) == Some(&b'(')
                && let Some(p_end) = find_matching_delim(bytes, peek, b'(', b')')
            {
                peek = skip_rust_ws_comments(bytes, p_end + 1);
            }
        }
        if peek < bytes.len() && id0(bytes[peek]) {
            first_kw = &source[peek..scan_ident_end(bytes, peek)];
            is_use = first_kw == "use";
            is_block_item = BLOCK_KWS.contains(&first_kw);
        }
    } else if bytes.get(pos) == Some(&b'{') {
        is_block_item = true;
    }
    let mut angle_depth = 0usize;
    while pos < bytes.len() {
        if let Some(next) = skip_rust_non_code(bytes, pos) {
            pos = next;
            continue;
        }
        match bytes[pos] {
            b';' => return Some(pos),
            b',' if !is_block_item && angle_depth == 0 => return Some(pos),
            b'}' | b')' | b']' => return pos.checked_sub(1),
            b'<' if !is_block_item
                && !bytes[pos..].starts_with(b"<<")
                && bytes.get(pos + 1) != Some(&b'=') =>
            {
                angle_depth += 1;
                pos += 1;
            }
            b'>' if !(is_block_item
                || angle_depth == 0
                || (pos > 0 && matches!(bytes[pos - 1], b'-' | b'='))) =>
            {
                angle_depth -= 1;
                pos += 1;
            }
            b'{' => {
                let end = find_matching_delim(bytes, pos, b'{', b'}')?;
                if is_use || !is_block_item {
                    pos = end + 1;
                    continue;
                }
                if first_kw == "if" {
                    let after = skip_rust_ws_comments(bytes, end + 1);
                    if after < bytes.len()
                        && id0(bytes[after])
                        && &source[after..scan_ident_end(bytes, after)] == "else"
                    {
                        pos = scan_ident_end(bytes, after);
                        continue;
                    }
                }
                return Some(end);
            }
            b'(' => pos = find_matching_delim(bytes, pos, b'(', b')')? + 1,
            b'[' => pos = find_matching_delim(bytes, pos, b'[', b']')? + 1,
            _ => pos += 1,
        }
    }
    None
}

fn normalize_attr(raw: &str) -> String {
    let (bytes, mut out, mut pos) = (raw.as_bytes(), String::with_capacity(raw.len()), 0usize);
    while pos < bytes.len() {
        if let Some(next) = skip_rust_comment(bytes, pos) {
            pos = next;
        } else if bytes[pos].is_ascii_whitespace() {
            pos += 1;
        } else if let Some(next) = skip_rust_string_or_char(bytes, pos) {
            out.push_str(&raw[pos..next]);
            pos = next;
        } else {
            let c = raw[pos..].chars().next().unwrap_or('\0');
            out.push(c);
            pos += c.len_utf8();
        }
    }
    out
}

pub fn extract_persisted_settings_keys(settings_rs_src: &str) -> Result<BTreeSet<String>, String> {
    let prod = strip_rust_cfg_test(settings_rs_src);
    let bytes = prod.as_bytes();
    let fn_pos = find_fn_default_settings_json(&prod)
        .ok_or_else(|| format!("missing `{DEFAULT_SETTINGS_FN_NAME}`"))?;
    let mut fn_brace = fn_pos;
    while fn_brace < bytes.len() {
        if let Some(next) = skip_rust_non_code(bytes, fn_brace) {
            fn_brace = next;
        } else if bytes[fn_brace] == b'{' {
            break;
        } else {
            fn_brace += 1;
        }
    }
    let fn_end =
        find_matching_delim(bytes, fn_brace, b'{', b'}').ok_or("unclosed function body brace")?;
    let body = &prod[fn_brace..=fn_end];
    let body_bytes = body.as_bytes();
    let mut j_pos = 0usize;
    let json_pos = loop {
        if j_pos >= body_bytes.len() {
            return Err("missing `json!({ ... })`".to_string());
        }
        if let Some(next) = skip_rust_non_code(body_bytes, j_pos) {
            j_pos = next;
        } else if let Some((obj, _)) = match_json_macro_brace(body_bytes, j_pos) {
            break obj;
        } else {
            j_pos += 1;
        }
    };
    let json_end =
        find_matching_delim(body_bytes, json_pos, b'{', b'}').ok_or("unclosed `json!({ ... })`")?;
    let mut keys = BTreeSet::new();
    collect_json_object_keys(&body[json_pos + 1..json_end], "", &mut keys)?;
    if keys.is_empty() {
        return Err(format!("no persisted keys in `{DEFAULT_SETTINGS_FN_NAME}`"));
    }
    Ok(keys)
}

fn find_fn_default_settings_json(src: &str) -> Option<usize> {
    let (bytes, mut pos) = (src.as_bytes(), 0usize);
    while pos < bytes.len() {
        if let Some(next) = skip_rust_non_code(bytes, pos) {
            pos = next;
            continue;
        }
        if id0(bytes[pos]) {
            let end = scan_ident_end(bytes, pos);
            if &src[pos..end] == "fn" {
                let ns = skip_rust_ws_comments(bytes, end);
                if ns < bytes.len() && id0(bytes[ns]) {
                    let ne = scan_ident_end(bytes, ns);
                    if &src[ns..ne] == DEFAULT_SETTINGS_FN_NAME
                        && bytes.get(skip_rust_ws_comments(bytes, ne)) == Some(&b'(')
                    {
                        return Some(pos);
                    }
                }
            }
            pos = end;
            continue;
        }
        pos += 1;
    }
    None
}

fn match_json_macro_brace(bytes: &[u8], pos: usize) -> Option<(usize, usize)> {
    if !bytes[pos..].starts_with(b"json!") || (pos > 0 && id1(bytes[pos - 1])) {
        return None;
    }
    let after_m = skip_rust_ws_comments(bytes, pos + 5);
    if bytes.get(after_m) != Some(&b'(') {
        return None;
    }
    let obj = skip_rust_ws_comments(bytes, after_m + 1);
    (bytes.get(obj) == Some(&b'{')).then_some((obj, after_m))
}

fn collect_json_object_keys(
    inner: &str,
    prefix: &str,
    out: &mut BTreeSet<String>,
) -> Result<(), String> {
    let bytes = inner.as_bytes();
    let mut pos = skip_rust_ws_comments(bytes, 0);
    while pos < bytes.len() {
        let (key, after_key) = parse_json_string(inner, pos)?;
        let colon = skip_rust_ws_comments(bytes, after_key);
        if bytes.get(colon) != Some(&b':') {
            return Err(format!("expected `:` after `{key}`"));
        }
        let val_start = skip_rust_ws_comments(bytes, colon + 1);
        if val_start >= bytes.len() {
            return Err(format!("missing value for `{key}`"));
        }
        let full_key = if prefix.is_empty() {
            key
        } else {
            format!("{prefix}.{key}")
        };
        let val_end = find_top_level_comma_or_end(bytes, val_start)?;
        if let Some((open, close)) = find_nested_object_bounds(bytes, val_start, val_end) {
            let before = out.len();
            collect_json_object_keys(&inner[open + 1..close], &full_key, out)?;
            if out.len() == before {
                out.insert(full_key);
            }
        } else {
            out.insert(full_key);
        }
        pos = if bytes.get(val_end) == Some(&b',') {
            skip_rust_ws_comments(bytes, val_end + 1)
        } else {
            val_end
        };
    }
    Ok(())
}

fn find_nested_object_bounds(
    bytes: &[u8],
    val_start: usize,
    val_end: usize,
) -> Option<(usize, usize)> {
    let start = skip_rust_ws_comments(bytes, val_start);
    if start >= val_end {
        return None;
    }
    if bytes[start] == b'{' {
        let close = find_matching_delim(bytes, start, b'{', b'}')?;
        return (skip_rust_ws_comments(bytes, close + 1) == val_end).then_some((start, close));
    }
    let (obj, after_m) = match_json_macro_brace(bytes, start)?;
    let (close, p_close) = (
        find_matching_delim(bytes, obj, b'{', b'}')?,
        find_matching_delim(bytes, after_m, b'(', b')')?,
    );
    (skip_rust_ws_comments(bytes, close + 1) == p_close
        && skip_rust_ws_comments(bytes, p_close + 1) == val_end)
        .then_some((obj, close))
}

fn parse_json_string(src: &str, start: usize) -> Result<(String, usize), String> {
    let bytes = src.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return Err(format!("expected quoted JSON key near byte {start}"));
    }
    let (mut pos, mut out) = (start + 1, String::new());
    while pos < bytes.len() {
        if bytes[pos] == b'\\' {
            pos += 1;
            if pos >= bytes.len() {
                return Err("unterminated escape in JSON key".to_string());
            }
            out.push(bytes[pos] as char);
            pos += 1;
            continue;
        }
        if bytes[pos] == b'"' {
            return Ok((out, pos + 1));
        }
        let c = src[pos..].chars().next().ok_or("invalid UTF-8 in key")?;
        out.push(c);
        pos += c.len_utf8();
    }
    Err("unterminated JSON string key".to_string())
}

fn find_top_level_comma_or_end(bytes: &[u8], mut pos: usize) -> Result<usize, String> {
    let (mut brace, mut paren, mut bracket) = (0usize, 0usize, 0usize);
    while pos < bytes.len() {
        if let Some(next) = skip_rust_non_code(bytes, pos) {
            pos = next;
            continue;
        }
        match bytes[pos] {
            b'{' => brace += 1,
            b'}' if brace == 0 && paren == 0 && bracket == 0 => return Ok(pos),
            b'}' => brace = brace.saturating_sub(1),
            b'(' => paren += 1,
            b')' if paren == 0 => return Err("unbalanced `)` in settings value".to_string()),
            b')' => paren -= 1,
            b'[' => bracket += 1,
            b']' if bracket == 0 => return Err("unbalanced `]` in settings value".to_string()),
            b']' => bracket -= 1,
            b',' if brace == 0 && paren == 0 && bracket == 0 => return Ok(pos),
            _ => {}
        }
        pos += 1;
    }
    if brace != 0 || paren != 0 || bracket != 0 {
        return Err("unclosed delimiter in settings value".to_string());
    }
    Ok(bytes.len())
}

fn skip_rust_ws_comments(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() {
        if bytes[pos].is_ascii_whitespace() {
            pos += 1;
        } else if let Some(next) = skip_rust_comment(bytes, pos) {
            pos = next;
        } else {
            break;
        }
    }
    pos
}

fn skip_rust_comment(bytes: &[u8], pos: usize) -> Option<usize> {
    if bytes[pos..].starts_with(b"//") {
        let mut idx = pos + 2;
        while idx < bytes.len() && bytes[idx] != b'\n' {
            idx += 1;
        }
        return Some(idx);
    }
    if bytes[pos..].starts_with(b"/*") {
        let (mut depth, mut idx) = (1usize, pos + 2);
        while idx + 1 < bytes.len() && depth > 0 {
            if bytes[idx..].starts_with(b"/*") {
                depth += 1;
                idx += 2;
            } else if bytes[idx..].starts_with(b"*/") {
                depth -= 1;
                idx += 2;
            } else {
                idx += 1;
            }
        }
        return Some(if depth == 0 { idx } else { bytes.len() });
    }
    None
}

fn skip_rust_string_or_char(bytes: &[u8], pos: usize) -> Option<usize> {
    if bytes[pos] == b'"' {
        return Some(scan_quoted_end(bytes, pos + 1, b'"'));
    }
    if bytes[pos] == b'\'' {
        return match_char_literal(bytes, pos);
    }
    if pos > 0 && id1(bytes[pos - 1]) {
        return None;
    }
    match (bytes[pos], bytes.get(pos + 1).copied()) {
        (b'r', _) => match_raw_string(bytes, pos),
        (b'b' | b'c', Some(b'"')) => Some(scan_quoted_end(bytes, pos + 2, b'"')),
        (b'b' | b'c', Some(b'r')) => match_raw_string(bytes, pos + 1),
        (b'b', Some(b'\'')) => match_char_literal(bytes, pos + 1),
        _ => None,
    }
}

fn skip_rust_non_code(bytes: &[u8], pos: usize) -> Option<usize> {
    skip_rust_comment(bytes, pos).or_else(|| skip_rust_string_or_char(bytes, pos))
}

fn scan_quoted_end(bytes: &[u8], mut idx: usize, quote: u8) -> usize {
    while idx < bytes.len() {
        if bytes[idx] == b'\\' {
            idx = (idx + 2).min(bytes.len());
        } else if bytes[idx] == quote {
            return idx + 1;
        } else {
            idx += 1;
        }
    }
    bytes.len()
}

fn match_char_literal(bytes: &[u8], quote_pos: usize) -> Option<usize> {
    let (next, first) = (quote_pos + 1, *bytes.get(quote_pos + 1)?);
    if bytes.get(quote_pos) != Some(&b'\'') || first == b'\'' || first == b'\n' {
        return None;
    }
    if first == b'\\' {
        let (mut idx, limit) = (next + 2, (next + 12).min(bytes.len()));
        while idx < limit && bytes[idx] != b'\n' {
            if bytes[idx] == b'\'' {
                return Some(idx + 1);
            }
            idx += 1;
        }
        return None;
    }
    let ch_len = std::str::from_utf8(&bytes[next..])
        .ok()
        .and_then(|s| s.chars().next())
        .map_or(1, char::len_utf8);
    (bytes.get(next + ch_len) == Some(&b'\'')).then_some(next + ch_len + 1)
}

fn match_raw_string(bytes: &[u8], r_pos: usize) -> Option<usize> {
    let (mut hashes, mut idx) = (0usize, r_pos + 1);
    while bytes.get(idx) == Some(&b'#') {
        hashes += 1;
        idx += 1;
    }
    if bytes.get(r_pos) != Some(&b'r') || bytes.get(idx) != Some(&b'"') {
        return None;
    }
    idx += 1;
    while idx < bytes.len() {
        if bytes[idx] == b'"' && (0..hashes).all(|m| bytes.get(idx + 1 + m) == Some(&b'#')) {
            return Some(idx + 1 + hashes);
        }
        idx += 1;
    }
    Some(bytes.len())
}

fn find_matching_delim(bytes: &[u8], open_pos: usize, open: u8, close: u8) -> Option<usize> {
    if bytes.get(open_pos) != Some(&open) {
        return None;
    }
    let (mut depth, mut pos) = (0usize, open_pos);
    while pos < bytes.len() {
        if let Some(next) = skip_rust_non_code(bytes, pos) {
            pos = next;
            continue;
        }
        if bytes[pos] == open {
            depth += 1;
        } else if bytes[pos] == close {
            depth -= 1;
            if depth == 0 {
                return Some(pos);
            }
        }
        pos += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::judge_cargo_test_output;

    #[test]
    fn slow_test_warning_does_not_turn_a_pass_into_a_failure() {
        let stdout = "running 1 test\ntest slow ... test slow has been running for over 60 seconds\nok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 61.00s\n";
        assert_eq!(
            judge_cargo_test_output(stdout, None, &["slow"]),
            vec![Ok(())]
        );
    }

    #[test]
    fn aborted_run_keeps_finished_tests_and_fails_the_rest() {
        let stdout = "running 3 tests\ntest first ... ok\ntest second ... ";
        let verdicts =
            judge_cargo_test_output(stdout, Some("cargo exited"), &["first", "second", "third"]);
        assert_eq!(
            verdicts,
            vec![
                Ok(()),
                Err("cargo exited".to_string()),
                Err("cargo exited".to_string())
            ]
        );
    }

    #[test]
    fn more_ok_lines_than_counted_passes_fails_every_test() {
        let stdout = "test first ... ok\ntest second ... ok\ntest third ... FAILED\n\ntest result: FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out\n";
        let verdicts =
            judge_cargo_test_output(stdout, Some("cargo exited"), &["first", "second", "third"]);
        assert_eq!(verdicts.len(), 3);
        assert!(verdicts.iter().all(Result::is_err), "{verdicts:?}");
    }

    #[test]
    fn exit_failure_after_every_ok_line_fails_every_test() {
        let stdout = "test first ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n";
        assert_eq!(
            judge_cargo_test_output(stdout, Some("cargo exited"), &["first"]),
            vec![Err("cargo exited".to_string())]
        );
    }

    #[test]
    fn clean_summary_rejects_every_count_that_differs_from_the_requested_tests() {
        let summary = |counts: &str| format!("test result: ok. {counts}; 0 filtered out");
        let clean = summary("2 passed; 0 failed; 0 ignored; 0 measured");
        assert_eq!(super::verify_clean_summary(&[&clean], 2), Ok(()));
        for counts in [
            "1 passed; 0 failed; 0 ignored; 0 measured",
            "3 passed; 0 failed; 0 ignored; 0 measured",
            "2 passed; 1 failed; 0 ignored; 0 measured",
            "2 passed; 0 failed; 1 ignored; 0 measured",
            "2 passed; 0 failed; 0 ignored; 1 measured",
        ] {
            let line = summary(counts);
            assert_eq!(
                super::verify_clean_summary(&[&line], 2),
                Err(format!("unexpected counts in `{line}`")),
                "{counts}"
            );
        }
    }

    #[test]
    fn merged_test_list_names_only_the_top_level_test_files() {
        let source = "#[path = \"../common/codemode.rs\"]\nmod support;\n\n#[path = \"../foo_bar.rs\"]\nmod foo_bar;\n";
        assert_eq!(
            super::parse_merged_test_modules(source),
            Ok(std::iter::once("foo_bar".to_string()).collect())
        );
    }

    #[test]
    fn merged_test_list_rejects_every_other_line_shape() {
        for (source, line) in [
            ("mod foo;\n", 1),
            ("pub mod foo;\n", 1),
            ("#[cfg(unix)]\n#[path = \"../foo.rs\"]\nmod foo;\n", 1),
            ("#[path = \"../foo.rs\"]\n", 1),
            ("#[path = \"../foo.rs\"]\n\nmod foo;\n", 2),
            ("#[path = \"../foo.rs\"]\n#[path = \"../foo.rs\"]\n", 2),
            ("#[path = \"../foo.rs\"]\nmod bar;\n", 2),
            ("#[path = \"../foo.rs\"]\nmod foo {}\n", 2),
        ] {
            assert_eq!(
                super::parse_merged_test_modules(source),
                Err(line),
                "{source:?}"
            );
        }
    }
}
