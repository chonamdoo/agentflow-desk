#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use af_protocol::capabilities::CapabilityId;
use serde::{Deserialize, Serialize};

use crate::contract_parity_gate;
use crate::settings_effect_gate::{
    CargoTargetKind, GateOptions, cargo_test_result,
    check_repo_with_test_binaries as check_g3_repo, check_shrink_only_for,
    parse_pending_list_with_prefix, parse_prefixed_g_id, read_safe_repo_file, run_cargo_tests,
    rust_test_path_matches_target, strip_rust_cfg_test, validate_safe_repo_file,
};
use crate::test_binaries::TestBinaries;

pub const AUDIT_MANIFEST_PATH: &str = "tools/g5-release-audit.json";
pub const PENDING_PATH: &str = "tools/g5-release-pending.txt";
const CAP_MOD_PATH: &str = "server-rs/crates/af-desk-server/src/capability/mod.rs";
const CAP_DIR_PREFIX: &str = "server-rs/crates/af-desk-server/src/capability/";
const SERVER_RS_PATH: &str = "server-rs/crates/af-desk-server/src/server.rs";

#[derive(Debug, Clone, Default)]
pub struct AuditOptions {
    pub base_ref: Option<String>,
    pub release_mode: bool,
    pub vitest_bin: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseAuditReport {
    pub ok: bool,
    pub release_mode: bool,
    pub g1_pending_count: Option<usize>,
    pub g2_ok: bool,
    pub g2_pending_count: usize,
    pub g3_ok: bool,
    pub g3_pending_count: usize,
    pub g4_ok: bool,
    pub executed_journey_tests: usize,
    pub capability_gated_count: usize,
    pub g5_pending_count: usize,
    pub total_ungated_non_works: usize,
    pub base_pending_count: Option<usize>,
    pub errors: Vec<String>,
}

impl ReleaseAuditReport {
    fn failed(errors: Vec<String>) -> Self {
        Self {
            ok: false,
            release_mode: false,
            g1_pending_count: None,
            g2_ok: false,
            g2_pending_count: 0,
            g3_ok: false,
            g3_pending_count: 0,
            g4_ok: false,
            executed_journey_tests: 0,
            capability_gated_count: 0,
            g5_pending_count: 0,
            total_ungated_non_works: 0,
            base_pending_count: None,
            errors,
        }
    }

    pub fn release_verdict(&self) -> Self {
        let mut report = self.clone();
        if !report.release_mode {
            report.release_mode = true;
            if report.total_ungated_non_works > 0 {
                report.errors.push(format!(
                    "release blocked: {} ungated non-WORKS item(s) remain (g1={}, g2={}, g3={}, g5={})",
                    report.total_ungated_non_works,
                    report.g1_pending_count.unwrap_or(0),
                    report.g2_pending_count,
                    report.g3_pending_count,
                    report.g5_pending_count
                ));
                report.ok = false;
            }
        }
        report
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReleaseAuditManifest {
    schema_version: u32,
    g1_pending_path: Option<String>,
    journey_tests: Vec<JourneyTestEntry>,
    non_works_items: Vec<NonWorksItem>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct JourneyTestEntry {
    package: String,
    target_name: String,
    test_path: String,
    test_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NonWorksItem {
    g_id: String,
    feature_key: String,
    status: NonWorksStatus,
    capability_id: Option<String>,
    capability_gate_source: Option<String>,
    reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum NonWorksStatus {
    CapabilityGated,
    Pending,
}

pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let mut repo_root = PathBuf::from(".");
    let mut options = AuditOptions::default();
    let mut json_out = false;
    let mut rest = args;
    while let Some((arg, after)) = rest.split_first() {
        match arg.as_str() {
            "--repo-root" => match after.split_first().filter(|(v, _)| !v.is_empty()) {
                Some((v, tail)) => {
                    repo_root = PathBuf::from(v);
                    rest = tail;
                }
                None => return cli_err(stderr, "ERROR: --repo-root requires a path"),
            },
            "--base" => match after
                .split_first()
                .filter(|(v, _)| !v.is_empty() && !v.starts_with('-'))
            {
                Some((v, tail)) => {
                    options.base_ref = Some(v.clone());
                    rest = tail;
                }
                None => return cli_err(stderr, "ERROR: --base requires a valid git ref"),
            },
            "--vitest-bin" => match after.split_first().filter(|(v, _)| !v.is_empty()) {
                Some((v, tail)) => {
                    options.vitest_bin = Some(PathBuf::from(v));
                    rest = tail;
                }
                None => return cli_err(stderr, "ERROR: --vitest-bin requires a path"),
            },
            "--release" => {
                options.release_mode = true;
                rest = after;
            }
            "--json" => {
                json_out = true;
                rest = after;
            }
            "-h" | "--help" => {
                let _ = writeln!(
                    stdout,
                    "Usage: af-desk-tools release-audit-gate [--repo-root <path>] [--base <git-ref>] [--release] [--vitest-bin <path>] [--json]"
                );
                return 0;
            }
            other => return cli_err(stderr, &format!("ERROR: unknown argument: {other}")),
        }
    }

    let report = check_repo_with_options(&repo_root, &options);
    if json_out {
        match serde_json::to_string_pretty(&report) {
            Ok(serialized) => {
                let _ = writeln!(stdout, "{serialized}");
            }
            Err(err) => {
                let _ = writeln!(stderr, "ERROR: failed to serialize report: {err}");
                return 1;
            }
        }
    } else if report.ok {
        let _ = writeln!(
            stdout,
            "g5-release-audit PASS: g2_pending={} g3_pending={} g5_pending={} capability_gated={} journeys={} ungated={}",
            report.g2_pending_count,
            report.g3_pending_count,
            report.g5_pending_count,
            report.capability_gated_count,
            report.executed_journey_tests,
            report.total_ungated_non_works
        );
    } else {
        for err in &report.errors {
            let _ = writeln!(stderr, "g5-release-audit FAIL: {err}");
        }
    }
    if report.ok { 0 } else { 1 }
}

fn cli_err(stderr: &mut dyn Write, msg: &str) -> i32 {
    let _ = writeln!(stderr, "{msg}");
    2
}

pub fn check_repo(
    repo_root: &Path,
    base_ref: Option<&str>,
    release_mode: bool,
) -> ReleaseAuditReport {
    check_repo_with_options(
        repo_root,
        &AuditOptions {
            base_ref: base_ref.map(str::to_string),
            release_mode,
            vitest_bin: None,
        },
    )
}

pub fn check_repo_with_options(repo_root: &Path, options: &AuditOptions) -> ReleaseAuditReport {
    check_repo_with_test_binaries(repo_root, options, None)
}

pub fn check_repo_with_test_binaries(
    repo_root: &Path,
    options: &AuditOptions,
    test_binaries: Option<&TestBinaries>,
) -> ReleaseAuditReport {
    let report = audit_repo(repo_root, options, test_binaries);
    if options.release_mode {
        report.release_verdict()
    } else {
        report
    }
}

fn audit_repo(
    repo_root: &Path,
    options: &AuditOptions,
    test_binaries: Option<&TestBinaries>,
) -> ReleaseAuditReport {
    let canon_root = match fs::canonicalize(repo_root) {
        Ok(p) => p,
        Err(err) => {
            return ReleaseAuditReport::failed(vec![format!(
                "invalid repo root `{}`: {err}",
                repo_root.display()
            )]);
        }
    };
    let mut errors = Vec::new();
    let manifest_raw = match read_safe_repo_file(&canon_root, repo_root, AUDIT_MANIFEST_PATH) {
        Ok((_, raw)) => raw,
        Err(err) => {
            errors.push(format!("{AUDIT_MANIFEST_PATH}: {err}"));
            return ReleaseAuditReport::failed(errors);
        }
    };
    let manifest: ReleaseAuditManifest = match serde_json::from_str(&manifest_raw) {
        Ok(m) => m,
        Err(err) => {
            errors.push(format!("parse {AUDIT_MANIFEST_PATH} failed: {err}"));
            return ReleaseAuditReport::failed(errors);
        }
    };
    if manifest.schema_version != 1 {
        errors.push(format!(
            "{AUDIT_MANIFEST_PATH}: unsupported schemaVersion {}",
            manifest.schema_version
        ));
    }

    let pending_raw = match read_safe_repo_file(&canon_root, repo_root, PENDING_PATH) {
        Ok((_, raw)) => raw,
        Err(err) => {
            errors.push(format!("{PENDING_PATH}: {err}"));
            String::new()
        }
    };
    let pending_list =
        parse_pending_list_with_prefix(&pending_raw, PENDING_PATH, "G5-", &mut errors);

    let g1_pending_count = match manifest.g1_pending_path.as_deref() {
        Some(rel) => read_optional_pending_count(&canon_root, repo_root, rel, &mut errors),
        None => None,
    };

    let g2 = contract_parity_gate::check_repo(&canon_root, options.base_ref.as_deref());
    if !g2.ok {
        for err in &g2.errors {
            errors.push(format!("g2 failed: {err}"));
        }
    }

    let g3_opts = GateOptions {
        base_ref: options.base_ref.clone(),
        vitest_bin: options.vitest_bin.clone(),
    };
    let g3 = check_g3_repo(&canon_root, &g3_opts, test_binaries);
    if !g3.ok {
        for err in &g3.errors {
            errors.push(format!("g3 failed: {err}"));
        }
    }

    let (g4_ok, executed_journey_tests) = run_journey_subset(
        &canon_root,
        repo_root,
        &manifest.journey_tests,
        test_binaries,
        &mut errors,
    );

    let (cap_gated_count, manifest_pending) = verify_non_works_items(
        &canon_root,
        repo_root,
        &manifest.non_works_items,
        &mut errors,
    );

    let pending_file_map: BTreeMap<String, String> = pending_list.iter().cloned().collect();
    for (g_id, feat) in &manifest_pending {
        if pending_file_map.get(g_id) != Some(feat) {
            errors.push(format!(
                "{PENDING_PATH}: missing or mismatched pending item `{g_id}` (`{feat}`)"
            ));
        }
    }
    for (g_id, feat) in &pending_file_map {
        if manifest_pending.get(g_id) != Some(feat) {
            errors.push(format!(
                "{PENDING_PATH}: stale pending `{g_id}` (`{feat}`) not pending in {AUDIT_MANIFEST_PATH}"
            ));
        }
    }

    let base_pending_count = options.base_ref.as_deref().and_then(|base_ref| {
        check_shrink_only_for(
            &canon_root,
            base_ref,
            PENDING_PATH,
            AUDIT_MANIFEST_PATH,
            "G5-",
            &pending_file_map,
            &mut errors,
        )
    });

    let g5_pending_count = pending_file_map.len();
    let total_ungated_non_works =
        g1_pending_count.unwrap_or(0) + g2.pending_count + g3.pending_count + g5_pending_count;

    ReleaseAuditReport {
        ok: errors.is_empty(),
        release_mode: false,
        g1_pending_count,
        g2_ok: g2.ok,
        g2_pending_count: g2.pending_count,
        g3_ok: g3.ok,
        g3_pending_count: g3.pending_count,
        g4_ok,
        executed_journey_tests,
        capability_gated_count: cap_gated_count,
        g5_pending_count,
        total_ungated_non_works,
        base_pending_count,
        errors,
    }
}

fn read_optional_pending_count(
    canon_root: &Path,
    repo_root: &Path,
    rel: &str,
    errors: &mut Vec<String>,
) -> Option<usize> {
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.contains('\\')
        || !Path::new(rel)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        errors.push(format!(
            "{AUDIT_MANIFEST_PATH}: unsafe g1PendingPath `{rel}`"
        ));
        return None;
    }
    let mut cur = repo_root.to_path_buf();
    for comp in Path::new(rel).components() {
        cur.push(comp);
        match fs::symlink_metadata(&cur) {
            Ok(meta) if meta.file_type().is_symlink() => {
                errors.push(format!("symlink path `{rel}` is not allowed"));
                return None;
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(e) => {
                errors.push(format!("check `{rel}` failed: {e}"));
                return None;
            }
        }
    }
    let (_, raw) = match read_safe_repo_file(canon_root, repo_root, rel) {
        Ok(v) => v,
        Err(e) => {
            errors.push(format!("{rel}: {e}"));
            return None;
        }
    };
    Some(raw.lines().filter(|l| !l.trim().is_empty()).count())
}

fn run_journey_subset(
    canon_root: &Path,
    repo_root: &Path,
    tests: &[JourneyTestEntry],
    test_binaries: Option<&TestBinaries>,
    errors: &mut Vec<String>,
) -> (bool, usize) {
    if tests.is_empty() {
        errors.push(format!(
            "{AUDIT_MANIFEST_PATH}: journeyTests must not be empty"
        ));
        return (false, 0);
    }
    let mut executed = BTreeSet::new();
    let mut planned = Vec::new();
    let initial_err_count = errors.len();
    for entry in tests {
        if entry.package.is_empty()
            || entry.package.starts_with('-')
            || entry.package.chars().any(char::is_whitespace)
            || entry.target_name.is_empty()
            || entry.target_name.starts_with('-')
            || entry.target_name.chars().any(char::is_whitespace)
            || entry.test_id.is_empty()
            || entry.test_id.starts_with('-')
            || entry.test_id.chars().any(|c| c == '\n' || c == '\r')
        {
            planned.push(Err(format!(
                "{AUDIT_MANIFEST_PATH}: invalid journey test coordinates (`{}` / `{}`)",
                entry.target_name, entry.test_id
            )));
            continue;
        }
        let (canon_rel, _) = match validate_safe_repo_file(canon_root, repo_root, &entry.test_path)
        {
            Ok(v) => v,
            Err(e) => {
                planned.push(Err(format!("{AUDIT_MANIFEST_PATH}: journey testPath: {e}")));
                continue;
            }
        };
        if !rust_test_path_matches_target(&canon_rel, &entry.target_name) {
            planned.push(Err(format!(
                "{AUDIT_MANIFEST_PATH}: journey testPath `{canon_rel}` does not match target `{}`",
                entry.target_name
            )));
            continue;
        }
        let case = (
            entry.package.clone(),
            CargoTargetKind::Test,
            Some(entry.target_name.clone()),
            entry.test_id.clone(),
        );
        if executed.insert(case.clone()) {
            planned.push(Ok((entry, case)));
        }
    }
    let results = run_cargo_tests(canon_root, &executed, test_binaries);
    for item in planned {
        match item {
            Err(message) => errors.push(message),
            Ok((entry, case)) => {
                if let Err(msg) = cargo_test_result(&results, &case) {
                    errors.push(format!(
                        "journey `{}` (`{}`) failed: {msg}",
                        entry.target_name, entry.test_id
                    ));
                }
            }
        }
    }
    (errors.len() == initial_err_count, executed.len())
}

fn verify_non_works_items(
    canon_root: &Path,
    repo_root: &Path,
    items: &[NonWorksItem],
    errors: &mut Vec<String>,
) -> (usize, BTreeMap<String, String>) {
    let cap_variants: BTreeMap<&str, String> = CapabilityId::ALL
        .iter()
        .map(|c| (c.id(), format!("{c:?}")))
        .collect();
    let mod_prod = read_safe_repo_file(canon_root, repo_root, CAP_MOD_PATH)
        .map(|(_, s)| strip_rust_cfg_test(&s))
        .unwrap_or_else(|e| {
            errors.push(format!("{CAP_MOD_PATH}: {e}"));
            String::new()
        });
    let server_prod = read_safe_repo_file(canon_root, repo_root, SERVER_RS_PATH)
        .map(|(_, s)| strip_rust_cfg_test(&s))
        .unwrap_or_else(|e| {
            errors.push(format!("{SERVER_RS_PATH}: {e}"));
            String::new()
        });
    if !server_prod.is_empty() && !has_rust_qualified_ident(&server_prod, &["capability"], "gate") {
        errors.push(format!(
            "{SERVER_RS_PATH}: missing production `capability::gate` call"
        ));
    }

    let mut source_cache: BTreeMap<String, String> = BTreeMap::new();
    let mut seen_features = BTreeSet::new();
    let mut seen_nums = BTreeSet::new();
    let mut prev_num: Option<(u64, String)> = None;
    let mut capability_gated_count = 0usize;
    let mut manifest_pending = BTreeMap::new();

    for item in items {
        let Some(num) = parse_prefixed_g_id(&item.g_id, "G5-") else {
            errors.push(format!(
                "{AUDIT_MANIFEST_PATH}: invalid non-WORKS gId `{}`",
                item.g_id
            ));
            continue;
        };
        if !seen_nums.insert(num) {
            errors.push(format!(
                "{AUDIT_MANIFEST_PATH}: duplicate numeric gId `{}` (number {num})",
                item.g_id
            ));
            continue;
        }
        if let Some((prev_n, prev_id)) = prev_num.as_ref()
            && num <= *prev_n
        {
            errors.push(format!(
                "{AUDIT_MANIFEST_PATH}: nonWorksItems must be sorted by numeric gId (`{}` follows `{prev_id}`)",
                item.g_id
            ));
        }
        prev_num = Some((num, item.g_id.clone()));
        if item.feature_key.trim().is_empty() || !seen_features.insert(item.feature_key.clone()) {
            errors.push(format!(
                "{AUDIT_MANIFEST_PATH}: empty or duplicate featureKey `{}`",
                item.feature_key
            ));
            continue;
        }

        match item.status {
            NonWorksStatus::Pending => {
                if item.capability_id.is_some() || item.capability_gate_source.is_some() {
                    errors.push(format!(
                        "{AUDIT_MANIFEST_PATH}: pending `{}` must not set capability fields",
                        item.g_id
                    ));
                    continue;
                }
                if item.reason.as_deref().is_none_or(|r| r.trim().is_empty()) {
                    errors.push(format!(
                        "{AUDIT_MANIFEST_PATH}: pending `{}` missing reason",
                        item.g_id
                    ));
                    continue;
                }
                manifest_pending.insert(item.g_id.clone(), item.feature_key.clone());
            }
            NonWorksStatus::CapabilityGated => {
                let Some(cap_id) = item.capability_id.as_deref().filter(|s| !s.is_empty()) else {
                    errors.push(format!(
                        "{AUDIT_MANIFEST_PATH}: `{}` missing capabilityId",
                        item.g_id
                    ));
                    continue;
                };
                let Some(variant) = cap_variants.get(cap_id) else {
                    errors.push(format!(
                        "{AUDIT_MANIFEST_PATH}: `{}` references unknown capabilityId `{cap_id}`",
                        item.g_id
                    ));
                    continue;
                };
                let Some(src_rel) = item
                    .capability_gate_source
                    .as_deref()
                    .filter(|s| !s.is_empty())
                else {
                    errors.push(format!(
                        "{AUDIT_MANIFEST_PATH}: `{}` missing capabilityGateSource",
                        item.g_id
                    ));
                    continue;
                };
                if let Some(prod) = load_capability_source(
                    canon_root,
                    repo_root,
                    src_rel,
                    &mod_prod,
                    &mut source_cache,
                    errors,
                ) && !has_rust_qualified_ident(prod, &["Capability", "CapabilityId"], variant)
                {
                    errors.push(format!(
                        "`{}` (`{}`): `Capability::{variant}` missing in `{src_rel}`",
                        item.g_id, item.feature_key
                    ));
                    continue;
                }
                capability_gated_count += 1;
            }
        }
    }

    (capability_gated_count, manifest_pending)
}

fn load_capability_source<'a>(
    canon_root: &Path,
    repo_root: &Path,
    rel: &str,
    mod_prod: &str,
    cache: &'a mut BTreeMap<String, String>,
    errors: &mut Vec<String>,
) -> Option<&'a str> {
    if !cache.contains_key(rel) {
        let (canon_rel, raw) = match read_safe_repo_file(canon_root, repo_root, rel) {
            Ok(v) => v,
            Err(e) => {
                errors.push(format!("capabilityGateSource `{rel}`: {e}"));
                return None;
            }
        };
        if !canon_rel.starts_with(CAP_DIR_PREFIX)
            || !canon_rel.ends_with(".rs")
            || canon_rel == CAP_MOD_PATH
        {
            errors.push(format!(
                "capabilityGateSource `{canon_rel}` must be a module file under `{CAP_DIR_PREFIX}`"
            ));
            return None;
        }
        let Some(stem) = Path::new(&canon_rel).file_stem().and_then(|s| s.to_str()) else {
            errors.push(format!("invalid capability source stem `{canon_rel}`"));
            return None;
        };
        if !mod_prod.is_empty() && !has_rust_mod_decl(mod_prod, stem) {
            errors.push(format!(
                "{CAP_MOD_PATH}: missing `mod {stem};` for `{canon_rel}`"
            ));
            return None;
        }
        cache.insert(rel.to_string(), strip_rust_cfg_test(&raw));
    }
    cache.get(rel).map(String::as_str)
}

fn next_rust_code_token(bytes: &[u8], src: &str, pos: &mut usize) -> Option<String> {
    while *pos < bytes.len() {
        let b = bytes[*pos];
        if b.is_ascii_whitespace() {
            *pos += 1;
            continue;
        }
        if b == b'/' && bytes.get(*pos + 1) == Some(&b'/') {
            *pos += 2;
            while *pos < bytes.len() && bytes[*pos] != b'\n' {
                *pos += 1;
            }
            continue;
        }
        if b == b'/' && bytes.get(*pos + 1) == Some(&b'*') {
            *pos += 2;
            let mut depth = 1usize;
            while *pos < bytes.len() && depth > 0 {
                if bytes[*pos] == b'/' && bytes.get(*pos + 1) == Some(&b'*') {
                    depth += 1;
                    *pos += 2;
                } else if bytes[*pos] == b'*' && bytes.get(*pos + 1) == Some(&b'/') {
                    depth -= 1;
                    *pos += 2;
                } else {
                    *pos += 1;
                }
            }
            continue;
        }
        if b == b'"' {
            *pos += 1;
            while *pos < bytes.len() {
                if bytes[*pos] == b'\\' {
                    *pos = (*pos + 2).min(bytes.len());
                } else if bytes[*pos] == b'"' {
                    *pos += 1;
                    break;
                } else {
                    *pos += 1;
                }
            }
            return Some(String::from("\""));
        }
        if b == b'r'
            && let Some(next) = skip_rust_raw_str(bytes, *pos)
        {
            *pos = next;
            return Some(String::from("\""));
        }
        if b == b':' && bytes.get(*pos + 1) == Some(&b':') {
            *pos += 2;
            return Some(String::from("::"));
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = *pos;
            *pos += 1;
            while *pos < bytes.len() && (bytes[*pos].is_ascii_alphanumeric() || bytes[*pos] == b'_')
            {
                *pos += 1;
            }
            return Some(src[start..*pos].to_string());
        }
        *pos += 1;
        return Some(String::from(char::from(b)));
    }
    None
}

fn skip_rust_raw_str(bytes: &[u8], pos: usize) -> Option<usize> {
    let mut k = pos + 1;
    let mut hashes = 0usize;
    while bytes.get(k) == Some(&b'#') {
        hashes += 1;
        k += 1;
    }
    if bytes.get(k) != Some(&b'"') {
        return None;
    }
    let mut i = k + 1;
    while i < bytes.len() {
        if bytes[i] == b'"' && bytes[i + 1..].starts_with(&vec![b'#'; hashes]) {
            return Some(i + 1 + hashes);
        }
        i += 1;
    }
    Some(bytes.len())
}

fn has_rust_qualified_ident(source: &str, lefts: &[&str], right: &str) -> bool {
    let bytes = source.as_bytes();
    let (mut pos, mut tokens) = (0usize, Vec::new());
    while let Some(tok) = next_rust_code_token(bytes, source, &mut pos) {
        tokens.push(tok);
    }
    tokens
        .windows(3)
        .any(|w| lefts.contains(&w[0].as_str()) && w[1] == "::" && w[2] == right)
}

fn has_rust_mod_decl(source: &str, stem: &str) -> bool {
    let bytes = source.as_bytes();
    let (mut pos, mut tokens) = (0usize, Vec::new());
    while let Some(tok) = next_rust_code_token(bytes, source, &mut pos) {
        tokens.push(tok);
    }
    tokens
        .windows(3)
        .any(|w| w[0] == "mod" && w[1] == stem && w[2] == ";")
}
