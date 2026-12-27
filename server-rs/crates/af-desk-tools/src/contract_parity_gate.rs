#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use serde::Serialize;

use crate::ts_contracts::{DriftKind, check_contracts, render_default_contracts};

pub const GENERATED_DIR: &str = "app/apps/web/src/generated/contracts";
pub const HAND_CONTRACTS_DIR: &str = "app/packages/contracts/src";
pub const PENDING_PATH: &str = "tools/g2-contract-pending.txt";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GateReport {
    pub ok: bool,
    pub checked_symbols: usize,
    pub drift_count: usize,
    pub pending_count: usize,
    pub base_pending_count: Option<usize>,
    pub unallowed_drifts: Vec<String>,
    pub stale_pending: Vec<String>,
    pub errors: Vec<String>,
}

impl GateReport {
    fn failed(errors: Vec<String>) -> Self {
        Self {
            ok: false,
            checked_symbols: 0,
            drift_count: 0,
            pending_count: 0,
            base_pending_count: None,
            unallowed_drifts: Vec::new(),
            stale_pending: Vec::new(),
            errors,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingEntry {
    g_id: String,
    drift_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum GenConst {
    UInt(u64),
    Str(String),
    StrArray(Vec<String>),
}

type ObjectFields = BTreeMap<String, FieldShape>;
type ObjectUnionVariants = BTreeMap<String, ObjectFields>;

#[derive(Default)]
struct TsDelims {
    brace: usize,
    paren: usize,
    bracket: usize,
    angle: usize,
}

impl TsDelims {
    fn is_top(&self, track_angle: bool) -> bool {
        self.brace == 0 && self.paren == 0 && self.bracket == 0 && (!track_angle || self.angle == 0)
    }

    fn step(&mut self, bytes: &[u8], pos: usize, track_angle: bool) -> Result<(), String> {
        match bytes[pos] {
            b'{' => self.brace += 1,
            b'}' => self.brace = self.brace.saturating_sub(1),
            b'(' => self.paren += 1,
            b')' if self.paren == 0 => return Err("unbalanced `)` inside expression".to_string()),
            b')' => self.paren -= 1,
            b'[' => self.bracket += 1,
            b']' if self.bracket == 0 => return Err("unbalanced `]` inside expression".to_string()),
            b']' => self.bracket -= 1,
            b'<' if track_angle => self.angle += 1,
            b'>' if track_angle && !(pos > 0 && bytes[pos - 1] == b'=') => {
                self.angle = self.angle.saturating_sub(1);
            }
            _ => {}
        }
        Ok(())
    }
}

fn require_sources<'a>(
    generated: &'a ContractSources,
    hand_sources: &'a BTreeMap<String, String>,
    file: &str,
    errors: &mut Vec<String>,
) -> Option<(&'a str, &'a str)> {
    let Some(gen_src) = generated.files.get(file) else {
        errors.push(format!("missing generated file `{file}`"));
        return None;
    };
    let Some(hand_src) = hand_sources.get(file) else {
        errors.push(format!("missing hand-written file `{file}`"));
        return None;
    };
    Some((gen_src, hand_src))
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct FieldShape {
    optional: bool,
    nullable: bool,
    ty: NormalizedType,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum NormalizedType {
    String,
    Number,
    Boolean,
    LiteralStr(String),
    LiteralBool(bool),
    Named(String),
    Record(Box<FieldShape>, Box<FieldShape>),
    Array(Box<FieldShape>),
}

const HAND_CONTRACT_FILES: [&str; 6] = [
    "capabilities.ts",
    "checks.ts",
    "feature-discovery.ts",
    "host-mode.ts",
    "input.ts",
    "settings.ts",
];

struct ContractSources {
    files: BTreeMap<String, String>,
    consts: BTreeMap<String, GenConst>,
}

pub fn compare_object_pair(
    gen_src: &str,
    hand_src: &str,
    file: &str,
    symbol: &str,
) -> Result<Vec<String>, String> {
    let gen_fields = parse_generated_object_body(find_export_type_rhs(gen_src, symbol)?, symbol)?;
    let hand_raw =
        extract_zod_object_raw_props(find_hand_zod_schema_init(hand_src, symbol)?, symbol)?;
    let hand_fields = parse_zod_props_map(hand_src, &hand_raw)?;
    let mut drifts = BTreeSet::new();
    diff_object_fields(file, symbol, &gen_fields, &hand_fields, &mut drifts);
    Ok(drifts.into_iter().collect())
}

fn take_flag<'a>(
    after: &'a [String],
    flag: &str,
    what: &str,
    no_dash: bool,
    stderr: &mut dyn Write,
) -> Option<(&'a str, &'a [String])> {
    after
        .split_first()
        .filter(|(v, _)| !v.is_empty() && (!no_dash || !v.starts_with('-')))
        .map(|(v, tail)| (v.as_str(), tail))
        .or_else(|| {
            let _ = writeln!(stderr, "ERROR: {flag} requires {what}");
            None
        })
}

pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let (mut repo_root, mut base_ref, mut json_out, mut rest) =
        (PathBuf::from("."), None, false, args);
    while let Some((arg, after)) = rest.split_first() {
        match arg.as_str() {
            "--repo-root" => match take_flag(after, "--repo-root", "a path", false, stderr) {
                Some((v, tail)) => (repo_root, rest) = (PathBuf::from(v), tail),
                None => return 2,
            },
            "--base" => match take_flag(after, "--base", "a valid git ref", true, stderr) {
                Some((v, tail)) => (base_ref, rest) = (Some(v.to_string()), tail),
                None => return 2,
            },
            "--json" => (json_out, rest) = (true, after),
            "-h" | "--help" => {
                let _ = writeln!(
                    stdout,
                    "Usage: af-desk-tools contract-parity-gate [--repo-root <path>] [--base <git-ref>] [--json]"
                );
                return 0;
            }
            other => {
                let _ = writeln!(stderr, "ERROR: unknown argument: {other}");
                return 2;
            }
        }
    }

    let report = check_repo(&repo_root, base_ref.as_deref());
    if json_out {
        if let Err(err) = serde_json::to_string_pretty(&report).map(|s| _ = writeln!(stdout, "{s}"))
        {
            let _ = writeln!(stderr, "ERROR: failed to serialize report: {err}");
            return 1;
        }
    } else if report.ok {
        let _ = writeln!(
            stdout,
            "g2-contract-gate PASS: checked_symbols={} drifts={} pending={}",
            report.checked_symbols, report.drift_count, report.pending_count
        );
    } else {
        for err in &report.errors {
            let _ = writeln!(stderr, "g2-contract-gate FAIL: {err}");
        }
    }
    if report.ok { 0 } else { 1 }
}

pub fn check_repo(repo_root: &Path, base_ref: Option<&str>) -> GateReport {
    let mut errors = Vec::new();
    let mut unallowed_drifts = Vec::new();
    let mut stale_pending = Vec::new();
    let canon_root = match fs::canonicalize(repo_root) {
        Ok(p) => p,
        Err(err) => {
            errors.push(format!("failed to canonicalize repo root: {err}"));
            return GateReport::failed(errors);
        }
    };

    let generated_files = render_default_contracts();
    match check_contracts(&canon_root.join(GENERATED_DIR), &generated_files) {
        Ok(drift) => {
            for e in drift {
                let k = match e.kind {
                    DriftKind::Missing => "missing",
                    DriftKind::Modified => "modified",
                    DriftKind::Unexpected => "unexpected",
                };
                errors.push(format!(
                    "generated TS contract drift ({k}): {GENERATED_DIR}/{}",
                    e.file
                ));
            }
        }
        Err(err) => errors.push(format!("generated TS contract check failed: {err}")),
    }

    let pending_entries = match read_safe_repo_file(&canon_root, repo_root, PENDING_PATH) {
        Ok(raw) => parse_pending_list(&raw, PENDING_PATH, &mut errors),
        Err(err) => {
            errors.push(format!("{PENDING_PATH}: {err}"));
            Vec::new()
        }
    };

    let mut hand_sources = BTreeMap::new();
    for file in HAND_CONTRACT_FILES {
        let rel = format!("{HAND_CONTRACTS_DIR}/{file}");
        match read_safe_repo_file(&canon_root, repo_root, &rel) {
            Ok(raw) => {
                hand_sources.insert(file.to_string(), raw);
            }
            Err(err) => errors.push(format!("{rel}: {err}")),
        }
    }

    let mut observed_drifts = BTreeSet::new();
    let mut checked_symbols = 0usize;
    if hand_sources.len() == HAND_CONTRACT_FILES.len() {
        let consts = generated_files
            .get("constants.ts")
            .map(|raw| parse_generated_constants(raw, &mut errors))
            .unwrap_or_else(|| {
                errors.push("missing generated constants.ts".to_string());
                BTreeMap::new()
            });
        let generated = ContractSources {
            files: generated_files,
            consts,
        };
        checked_symbols = collect_hand_contract_drifts(
            &generated,
            &hand_sources,
            &mut observed_drifts,
            &mut errors,
        );
    }

    let mut pending_by_key = BTreeMap::new();
    for e in &pending_entries {
        if let Some(prev) = pending_by_key.insert(e.drift_key.as_str(), e.g_id.as_str()) {
            errors.push(format!(
                "{PENDING_PATH}: duplicate key `{}` ({prev}, {})",
                e.drift_key, e.g_id
            ));
        }
    }
    for key in observed_drifts
        .iter()
        .filter(|k| !pending_by_key.contains_key(k.as_str()))
    {
        unallowed_drifts.push(key.clone());
        errors.push(format!(
            "unallowed contract drift `{key}` not in {PENDING_PATH}"
        ));
    }
    for e in pending_entries
        .iter()
        .filter(|e| !observed_drifts.contains(&e.drift_key))
    {
        stale_pending.push(e.g_id.clone());
        errors.push(format!(
            "stale allowlist entry `{}` (`{}`) in {PENDING_PATH}",
            e.g_id, e.drift_key
        ));
    }

    let pending_map: BTreeMap<String, String> = pending_entries
        .iter()
        .map(|i| (i.g_id.clone(), i.drift_key.clone()))
        .collect();
    let base_pending_count = base_ref.and_then(|base| {
        check_shrink_only_against_base(repo_root, base, &pending_map, &mut errors)
    });

    GateReport {
        ok: errors.is_empty(),
        checked_symbols,
        drift_count: observed_drifts.len(),
        pending_count: pending_entries.len(),
        base_pending_count,
        unallowed_drifts,
        stale_pending,
        errors,
    }
}

fn collect_hand_contract_drifts(
    generated: &ContractSources,
    hand_sources: &BTreeMap<String, String>,
    drifts: &mut BTreeSet<String>,
    errors: &mut Vec<String>,
) -> usize {
    let mut checked = 0usize;
    for (file, symbol) in [
        ("capabilities.ts", "CapabilityId"),
        ("capabilities.ts", "CapabilityUnavailableReason"),
        ("feature-discovery.ts", "DeviceQueryKind"),
        ("feature-discovery.ts", "FeatureSettingReason"),
        ("feature-discovery.ts", "FeatureSettingSource"),
        ("feature-discovery.ts", "LspInstallMode"),
        ("feature-discovery.ts", "LspUnavailableCode"),
        ("host-mode.ts", "HostMode"),
        ("host-mode.ts", "HostPressureKind"),
        ("host-mode.ts", "HostServerSource"),
        ("settings.ts", "ImageEngineSetting"),
        ("settings.ts", "ReadAloudContent"),
        ("settings.ts", "ResponseStylePreset"),
        ("settings.ts", "UiLanguage"),
    ] {
        checked += 1;
        compare_enum(generated, hand_sources, file, symbol, drifts, errors);
    }
    for (file, symbol) in [
        ("capabilities.ts", "Capabilities"),
        ("feature-discovery.ts", "DeviceDiscoveryRequest"),
        ("feature-discovery.ts", "DeviceDiscoveryResponse"),
        ("feature-discovery.ts", "FeatureSettingStatus"),
        ("feature-discovery.ts", "FeatureStatusResponse"),
        ("feature-discovery.ts", "LspServerAvailability"),
        ("host-mode.ts", "HostStatusResponse"),
        ("host-mode.ts", "HostResumeResponse"),
        ("host-mode.ts", "HostModeChangedPayload"),
        ("host-mode.ts", "HostResourcesSnapshot"),
        ("host-mode.ts", "HostLocalServer"),
        ("host-mode.ts", "HostResourcesChangedPayload"),
        ("settings.ts", "AfAttachBackoffSettings"),
        ("settings.ts", "AfProgressSettings"),
    ] {
        checked += 1;
        compare_object(generated, hand_sources, file, symbol, drifts, errors);
    }
    for (file, symbol) in [
        ("capabilities.ts", "CAPABILITIES_SCHEMA"),
        ("capabilities.ts", "CAPABILITY_UNAVAILABLE_CODE"),
        ("checks.ts", "MAX_REVIEW_ROUNDS"),
        ("checks.ts", "MAX_FACTORY_FIX_ATTEMPTS"),
        ("feature-discovery.ts", "DEVICE_DISCOVERY_SCHEMA"),
        ("feature-discovery.ts", "FEATURE_STATUS_SCHEMA"),
        ("input.ts", "MAX_ATTACHMENTS_PER_MESSAGE"),
        ("settings.ts", "READ_ALOUD_SUMMARY_MAX_CHARS"),
        ("settings.ts", "READ_ALOUD_FULL_MAX_CHARS"),
        ("settings.ts", "RESPONSE_STYLE_MAX_CUSTOM_CHARS"),
        ("settings.ts", "RESPONSE_STYLE_PRESETS"),
    ] {
        checked += 1;
        compare_constant(generated, hand_sources, file, symbol, drifts, errors);
    }

    checked += 1;
    compare_capability_state(generated, hand_sources, drifts, errors);

    checked += 1;
    compare_capability_error_wrapper(generated, hand_sources, drifts, errors);

    checked
}

fn parse_both<G, H>(
    generated: &ContractSources,
    hand_sources: &BTreeMap<String, String>,
    file: &str,
    symbol: &str,
    errors: &mut Vec<String>,
    parse_gen: impl FnOnce(&str) -> Result<G, String>,
    parse_hand: impl FnOnce(&str) -> Result<H, String>,
) -> Option<(G, H)> {
    let (gen_src, hand_src) = require_sources(generated, hand_sources, file, errors)?;
    let g = parse_gen(gen_src)
        .map_err(|e| errors.push(format!("generated {file}:{symbol}: {e}")))
        .ok()?;
    let h = parse_hand(hand_src)
        .map_err(|e| errors.push(format!("{HAND_CONTRACTS_DIR}/{file}:{symbol}: {e}")))
        .ok()?;
    Some((g, h))
}

fn compare_enum(
    generated: &ContractSources,
    hand_sources: &BTreeMap<String, String>,
    file: &str,
    symbol: &str,
    drifts: &mut BTreeSet<String>,
    errors: &mut Vec<String>,
) {
    let Some((gen_set, hand_set)) = parse_both(
        generated,
        hand_sources,
        file,
        symbol,
        errors,
        |s| parse_generated_union_variants(s, symbol),
        |s| parse_hand_zod_enum_variants(s, symbol),
    ) else {
        return;
    };
    for v in gen_set.difference(&hand_set) {
        drifts.insert(format!("{file}:{symbol}:missing:{v}"));
    }
    for v in hand_set.difference(&gen_set) {
        drifts.insert(format!("{file}:{symbol}:extra:{v}"));
    }
}

fn compare_object(
    generated: &ContractSources,
    hand_sources: &BTreeMap<String, String>,
    file: &str,
    symbol: &str,
    drifts: &mut BTreeSet<String>,
    errors: &mut Vec<String>,
) {
    let Some((gen_fields, hand_fields)) = parse_both(
        generated,
        hand_sources,
        file,
        symbol,
        errors,
        |s| parse_generated_object_body(find_export_type_rhs(s, symbol)?, symbol),
        |s| {
            let raw = extract_zod_object_raw_props(find_hand_zod_schema_init(s, symbol)?, symbol)?;
            parse_zod_props_map(s, &raw)
        },
    ) else {
        return;
    };
    diff_object_fields(file, symbol, &gen_fields, &hand_fields, drifts);
}

fn diff_object_fields(
    file: &str,
    symbol: &str,
    gen_fields: &BTreeMap<String, FieldShape>,
    hand_fields: &BTreeMap<String, FieldShape>,
    drifts: &mut BTreeSet<String>,
) {
    for (name, gen_shape) in gen_fields {
        let tag = match hand_fields.get(name) {
            None => "missing_field",
            Some(hand_shape) if hand_shape != gen_shape => "field_mismatch",
            Some(_) => continue,
        };
        drifts.insert(format!("{file}:{symbol}:{tag}:{name}"));
    }
    for name in hand_fields.keys().filter(|n| !gen_fields.contains_key(*n)) {
        drifts.insert(format!("{file}:{symbol}:extra_field:{name}"));
    }
}

fn compare_constant(
    generated: &ContractSources,
    hand_sources: &BTreeMap<String, String>,
    file: &str,
    symbol: &str,
    drifts: &mut BTreeSet<String>,
    errors: &mut Vec<String>,
) {
    let Some(expected) = generated.consts.get(symbol) else {
        errors.push(format!("missing generated constant `{symbol}`"));
        return;
    };
    let Some(hand_src) = hand_sources.get(file) else {
        errors.push(format!("missing hand-written file `{file}`"));
        return;
    };
    match parse_hand_constant_depth(hand_src, symbol, 0) {
        Ok(actual) if actual != *expected => {
            let formatted = match &actual {
                GenConst::UInt(n) => n.to_string(),
                GenConst::Str(s) => s.clone(),
                GenConst::StrArray(items) => items.join("|"),
            };
            drifts.insert(format!("{file}:{symbol}:const_mismatch:{formatted}"));
        }
        Ok(_) => {}
        Err(err) => errors.push(format!("{HAND_CONTRACTS_DIR}/{file}:{symbol}: {err}")),
    }
}

fn compare_capability_state(
    generated: &ContractSources,
    hand_sources: &BTreeMap<String, String>,
    drifts: &mut BTreeSet<String>,
    errors: &mut Vec<String>,
) {
    let Some((gen_variants, (discriminant, hand_variants))) = parse_both(
        generated,
        hand_sources,
        "capabilities.ts",
        "CapabilityState",
        errors,
        |s| parse_generated_object_union(s, "CapabilityState"),
        |s| parse_hand_discriminated_union(s, "CapabilityState"),
    ) else {
        return;
    };
    if discriminant != "state" {
        drifts.insert(format!(
            "capabilities.ts:CapabilityState:discriminant_mismatch:{discriminant}"
        ));
        return;
    }
    for (tag, gf) in &gen_variants {
        match hand_variants.get(tag) {
            None => {
                drifts.insert(format!("capabilities.ts:CapabilityState:missing:{tag}"));
            }
            Some(hf) => diff_object_fields(
                "capabilities.ts",
                &format!("CapabilityState.{tag}"),
                gf,
                hf,
                drifts,
            ),
        }
    }
    for tag in hand_variants
        .keys()
        .filter(|t| !gen_variants.contains_key(*t))
    {
        drifts.insert(format!("capabilities.ts:CapabilityState:extra:{tag}"));
    }
}

fn compare_capability_error_wrapper(
    generated: &ContractSources,
    hand_sources: &BTreeMap<String, String>,
    drifts: &mut BTreeSet<String>,
    errors: &mut Vec<String>,
) {
    let Some((gen_src, hand_src)) =
        require_sources(generated, hand_sources, "capabilities.ts", errors)
    else {
        return;
    };
    let cap_err = |sym: &str, e: String, errs: &mut Vec<String>| {
        errs.push(format!("{HAND_CONTRACTS_DIR}/capabilities.ts:{sym}: {e}"))
    };
    let Ok(gen_body) = find_export_type_rhs(gen_src, "CapabilityUnavailableErrorBody")
        .and_then(|r| parse_generated_object_body(r, "CapabilityUnavailableErrorBody"))
        .map_err(|e| {
            errors.push(format!(
                "generated capabilities.ts:CapabilityUnavailableErrorBody: {e}"
            ))
        })
    else {
        return;
    };
    let Ok(raw_outer) = find_export_const_init(hand_src, "CapabilityUnavailableError")
        .and_then(|i| extract_zod_object_raw_props(i, "CapabilityUnavailableError"))
        .map_err(|e| cap_err("CapabilityUnavailableError", e, errors))
    else {
        return;
    };
    let Some(error_expr) = raw_outer.get("error") else {
        drifts.insert("capabilities.ts:CapabilityUnavailableError:missing_field:error".into());
        return;
    };
    for extra in raw_outer.keys().filter(|k| k.as_str() != "error") {
        drifts.insert(format!(
            "capabilities.ts:CapabilityUnavailableError:extra_field:{extra}"
        ));
    }
    let Ok(hand_body) = extract_zod_object_raw_props(error_expr, "CapabilityUnavailableErrorBody")
        .and_then(|props| parse_zod_props_map(hand_src, &props))
        .map_err(|e| cap_err("CapabilityUnavailableErrorBody", e, errors))
    else {
        return;
    };
    diff_object_fields(
        "capabilities.ts",
        "CapabilityUnavailableErrorBody",
        &gen_body,
        &hand_body,
        drifts,
    );
}

fn strip_delimited<'a>(expr: &'a str, open: u8, close: u8, label: &str) -> Result<&'a str, String> {
    let bytes = expr.as_bytes();
    let start = skip_ts_ws_comments(bytes, 0);
    if bytes.get(start) != Some(&open) {
        return Err(format!("expected `{}` for {label}", open as char));
    }
    let end = find_matching_delim(bytes, start, open, close)
        .ok_or_else(|| format!("unclosed `{}` for {label}", open as char))?;
    if skip_ts_ws_comments(bytes, end + 1) != bytes.len() {
        return Err(format!("trailing expression after {label}"));
    }
    Ok(&expr[start + 1..end])
}

fn extract_call_args<'a>(expr: &'a str, callee: &str, symbol: &str) -> Result<&'a str, String> {
    let rest = expr[skip_ts_ws_comments(expr.as_bytes(), 0)..]
        .strip_prefix(callee)
        .ok_or_else(|| format!("expected `{callee}(...)` on `{symbol}`"))?;
    let rest = &rest[skip_ts_ws_comments(rest.as_bytes(), 0)..];
    strip_delimited(rest, b'(', b')', &format!("`{callee}(...)` on `{symbol}`")).map(str::trim)
}

fn parse_exact_string_literal(raw: &str, label: &str) -> Result<String, String> {
    let t = raw.trim();
    let (s, next) = parse_ts_string_literal(t, 0)?;
    (skip_ts_ws_comments(t.as_bytes(), next) == t.len())
        .then_some(s)
        .ok_or_else(|| format!("trailing tokens after string literal in {label}"))
}

fn parse_generated_constants(raw: &str, errors: &mut Vec<String>) -> BTreeMap<String, GenConst> {
    let mut out = BTreeMap::new();
    for trimmed in raw.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let Some((name, rhs_raw)) = trimmed
            .strip_prefix("export const ")
            .and_then(|r| r.split_once('='))
        else {
            continue;
        };
        let rhs_no_semi = rhs_raw.trim().trim_end_matches(';').trim();
        let rhs = rhs_no_semi
            .strip_suffix("as const")
            .unwrap_or(rhs_no_semi)
            .trim();
        match parse_ts_const_expr(rhs) {
            Ok(val) => {
                out.insert(name.trim().to_string(), val);
            }
            Err(err) => errors.push(format!("generated constants.ts:{}: {err}", name.trim())),
        }
    }
    out
}

fn split_trimmed(src: &str, sep: u8) -> Vec<&str> {
    split_top_level_bytes(src, sep)
        .into_iter()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}

fn parse_generated_union_variants(src: &str, symbol: &str) -> Result<BTreeSet<String>, String> {
    let mut out = BTreeSet::new();
    for part in split_trimmed(find_export_type_rhs(src, symbol)?, b'|') {
        out.insert(parse_exact_string_literal(part, symbol)?);
    }
    (!out.is_empty())
        .then_some(out)
        .ok_or_else(|| format!("empty string union `{symbol}`"))
}

fn parse_generated_object_body(rhs: &str, symbol: &str) -> Result<ObjectFields, String> {
    let inner = strip_delimited(rhs, b'{', b'}', &format!("object type `{symbol}`"))?;
    parse_ts_object_raw_props(inner)?
        .into_iter()
        .map(|(n, (opt, ty))| Ok((n, parse_generated_field_shape(opt, &ty)?)))
        .collect()
}

fn parse_generated_object_union(src: &str, symbol: &str) -> Result<ObjectUnionVariants, String> {
    let mut variants = BTreeMap::new();
    for trimmed in split_trimmed(find_export_type_rhs(src, symbol)?, b'|') {
        let fields = parse_generated_object_body(trimmed, symbol)?;
        let Some(FieldShape {
            optional: false,
            nullable: false,
            ty: NormalizedType::LiteralStr(tag),
        }) = fields.get("state")
        else {
            return Err(format!("missing `state` literal in `{symbol}`"));
        };
        variants.insert(tag.clone(), fields);
    }
    (!variants.is_empty())
        .then_some(variants)
        .ok_or_else(|| format!("empty object union `{symbol}`"))
}

fn find_export_type_rhs<'a>(src: &'a str, symbol: &str) -> Result<&'a str, String> {
    let prefix = format!("export type {symbol} =");
    src.lines()
        .find_map(|l| {
            l.trim()
                .strip_prefix(&prefix)
                .map(|r| r.trim().trim_end_matches(';').trim())
        })
        .ok_or_else(|| format!("missing `export type {symbol}`"))
}

fn find_hand_zod_schema_init<'a>(src: &'a str, symbol: &str) -> Result<&'a str, String> {
    match find_export_const_init(src, symbol) {
        Ok(init) => Ok(init),
        Err(primary_err) => {
            let suffixed = format!("{symbol}Schema");
            find_export_const_init(src, &suffixed).map_err(|_| primary_err)
        }
    }
}

fn parse_hand_zod_enum_variants(src: &str, symbol: &str) -> Result<BTreeSet<String>, String> {
    let arg = extract_call_args(find_hand_zod_schema_init(src, symbol)?, "z.enum", symbol)?;
    let items = if arg.starts_with('[') {
        parse_ts_string_array_expr(arg)?
    } else if is_ident_expr(arg) {
        match parse_hand_constant_depth(src, arg, 0)? {
            GenConst::StrArray(vals) => vals,
            _ => return Err(format!("`{arg}` for `{symbol}` is not a string array")),
        }
    } else {
        return Err(format!("unsupported `z.enum` arg on `{symbol}`"));
    };
    (!items.is_empty())
        .then(|| items.into_iter().collect())
        .ok_or_else(|| format!("empty `z.enum` on `{symbol}`"))
}

fn extract_zod_object_raw_props(
    expr: &str,
    symbol: &str,
) -> Result<BTreeMap<String, String>, String> {
    let trimmed = &expr[skip_ts_ws_comments(expr.as_bytes(), 0)..];
    let callee = if trimmed.starts_with("z.strictObject") {
        "z.strictObject"
    } else {
        "z.object"
    };
    let arg = extract_call_args(expr, callee, symbol)?;
    let inner = strip_delimited(arg, b'{', b'}', symbol)?;
    parse_ts_object_raw_props(inner)?
        .into_iter()
        .map(|(k, (opt, v))| {
            if opt {
                Err(format!("unexpected `?` on Zod key `{k}` in `{symbol}`"))
            } else {
                Ok((k, v))
            }
        })
        .collect()
}

fn parse_zod_props_map(
    hand_src: &str,
    raw: &BTreeMap<String, String>,
) -> Result<ObjectFields, String> {
    raw.iter()
        .map(|(k, e)| Ok((k.clone(), parse_zod_field_shape(hand_src, e)?)))
        .collect()
}

fn parse_hand_discriminated_union(
    src: &str,
    symbol: &str,
) -> Result<(String, ObjectUnionVariants), String> {
    let args_str = extract_call_args(
        find_export_const_init(src, symbol)?,
        "z.discriminatedUnion",
        symbol,
    )?;
    let args = split_top_level_bytes(args_str, b',');
    if args.len() != 2 {
        return Err(format!(
            "expected 2 args in `z.discriminatedUnion` `{symbol}`"
        ));
    }
    let disc = parse_exact_string_literal(args[0], symbol)?;
    let arr_inner = strip_delimited(args[1].trim(), b'[', b']', symbol)?;
    let mut variants = BTreeMap::new();
    for item in split_trimmed(arr_inner, b',') {
        let fields = parse_zod_props_map(src, &extract_zod_object_raw_props(item, symbol)?)?;
        let Some(FieldShape {
            optional: false,
            nullable: false,
            ty: NormalizedType::LiteralStr(tag),
        }) = fields.get(&disc)
        else {
            return Err(format!("missing `z.literal` for `{disc}` in `{symbol}`"));
        };
        variants.insert(tag.clone(), fields);
    }
    Ok((disc, variants))
}

fn parse_generated_field_shape(opt: bool, raw_ty: &str) -> Result<FieldShape, String> {
    let (mut optional, mut nullable, mut main_parts) = (opt, false, Vec::new());
    for t in split_trimmed(raw_ty, b'|') {
        match t {
            "null" => nullable = true,
            "undefined" => optional = true,
            _ => main_parts.push(t),
        }
    }
    if main_parts.len() != 1 {
        return Err(format!("unsupported generated field union `{raw_ty}`"));
    }
    Ok(FieldShape {
        optional,
        nullable,
        ty: parse_generated_type_expr(main_parts[0])?,
    })
}

fn parse_generated_record(k_ty: &str, v_ty: &str) -> Result<NormalizedType, String> {
    Ok(NormalizedType::Record(
        Box::new(parse_generated_field_shape(false, k_ty)?),
        Box::new(parse_generated_field_shape(false, v_ty)?),
    ))
}

fn parse_generated_type_expr(raw: &str) -> Result<NormalizedType, String> {
    let t = raw.trim();
    if let Some(inner) = t.strip_prefix("Array<").and_then(|s| s.strip_suffix('>')) {
        return Ok(NormalizedType::Array(Box::new(
            parse_generated_field_shape(false, inner)?,
        )));
    }
    if let Some(elem) = t.strip_suffix("[]").map(str::trim) {
        let inner = if elem.starts_with('(')
            && find_matching_delim(elem.as_bytes(), 0, b'(', b')') == Some(elem.len() - 1)
        {
            &elem[1..elem.len() - 1]
        } else {
            elem
        };
        return Ok(NormalizedType::Array(Box::new(
            parse_generated_field_shape(false, inner)?,
        )));
    }
    if let Some(inner) = t.strip_prefix("Record<").and_then(|s| s.strip_suffix('>')) {
        let args = split_top_level_bytes(inner, b',');
        if args.len() == 2 {
            return parse_generated_record(args[0], args[1]);
        }
    }
    if let Some(after_in) = t
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .map(str::trim)
        .and_then(|i| i.strip_prefix("[key in "))
        && let Some((key_ty, rest)) = after_in.split_once(']')
        && let Some(val_ty) = rest.trim().strip_prefix(':')
    {
        return parse_generated_record(key_ty, val_ty);
    }
    match t {
        "string" => Ok(NormalizedType::String),
        "number" => Ok(NormalizedType::Number),
        "boolean" => Ok(NormalizedType::Boolean),
        "true" => Ok(NormalizedType::LiteralBool(true)),
        "false" => Ok(NormalizedType::LiteralBool(false)),
        _ if t.starts_with('"') || t.starts_with('\'') => Ok(NormalizedType::LiteralStr(
            parse_exact_string_literal(t, t)?,
        )),
        _ if is_ident_expr(t) => Ok(NormalizedType::Named(t.to_string())),
        _ => Err(format!("unsupported generated type `{t}`")),
    }
}

fn split_call<'a>(expr: &'a str, label: &str) -> Result<(&'a str, &'a str), String> {
    let open = expr
        .find('(')
        .ok_or_else(|| format!("unsupported {label} `{expr}`"))?;
    if find_matching_delim(expr.as_bytes(), open, b'(', b')') != Some(expr.len() - 1) {
        return Err(format!("malformed {label} `{expr}`"));
    }
    Ok((expr[..open].trim(), &expr[open + 1..expr.len() - 1]))
}

fn parse_zod_field_shape(hand_src: &str, raw: &str) -> Result<FieldShape, String> {
    let segs = split_top_level_bytes(raw.trim(), b'.');
    if segs.is_empty() {
        return Err("empty Zod field expression".to_string());
    }
    let (base, chains) = if segs[0].trim() == "z" {
        if segs.len() < 2 {
            return Err("incomplete `z.` expression".to_string());
        }
        (format!("z.{}", segs[1].trim()), &segs[2..])
    } else {
        (segs[0].trim().to_string(), &segs[1..])
    };
    let (mut optional, mut nullable) = (false, false);
    for chain in chains {
        let (method, _) = split_call(chain.trim(), "Zod chain")?;
        match method {
            "optional" => optional = true,
            "nullable" => nullable = true,
            "nullish" => {
                optional = true;
                nullable = true;
            }
            "int" | "positive" | "nonnegative" | "min" | "max" | "trim" | "default" | "catch"
            | "describe" | "refine" | "superRefine" => {}
            _ => return Err(format!("unsupported Zod modifier `.{method}(...)`")),
        }
    }
    Ok(FieldShape {
        optional,
        nullable,
        ty: parse_zod_base_type(hand_src, &base)?,
    })
}

fn parse_zod_base_type(hand_src: &str, base: &str) -> Result<NormalizedType, String> {
    let b = base.trim();
    if is_ident_expr(b) {
        let normalized = b
            .strip_suffix("Schema")
            .filter(|s| !s.is_empty())
            .unwrap_or(b);
        return Ok(NormalizedType::Named(normalized.to_string()));
    }
    let (callee, args_str) = split_call(b, "Zod type")?;
    match callee {
        "z.string" if args_str.trim().is_empty() => Ok(NormalizedType::String),
        "z.number" | "z.int" if args_str.trim().is_empty() => Ok(NormalizedType::Number),
        "z.boolean" if args_str.trim().is_empty() => Ok(NormalizedType::Boolean),
        "z.array" => Ok(NormalizedType::Array(Box::new(parse_zod_field_shape(
            hand_src, args_str,
        )?))),
        "z.record" => {
            let args = split_top_level_bytes(args_str, b',');
            if args.len() != 2 {
                return Err(format!("expected 2 args in `{b}`"));
            }
            Ok(NormalizedType::Record(
                Box::new(parse_zod_field_shape(hand_src, args[0])?),
                Box::new(parse_zod_field_shape(hand_src, args[1])?),
            ))
        }
        "z.literal" => {
            let a = args_str.trim();
            match a {
                "true" => Ok(NormalizedType::LiteralBool(true)),
                "false" => Ok(NormalizedType::LiteralBool(false)),
                _ if a.starts_with('"') || a.starts_with('\'') => Ok(NormalizedType::LiteralStr(
                    parse_exact_string_literal(a, "z.literal")?,
                )),
                _ if is_ident_expr(a) => match parse_hand_constant_depth(hand_src, a, 0)? {
                    GenConst::Str(s) => Ok(NormalizedType::LiteralStr(s)),
                    GenConst::UInt(_) => Ok(NormalizedType::Number),
                    _ => Err(format!("unsupported constant `{a}` in `z.literal`")),
                },
                _ => Err(format!("unsupported `z.literal` arg `{a}`")),
            }
        }
        _ => Err(format!("unsupported Zod constructor `{callee}`")),
    }
}

fn is_ident_expr(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && is_ident_start_byte(b[0]) && b.iter().copied().all(is_ident_byte)
}

fn split_top_level_bytes(src: &str, sep: u8) -> Vec<&str> {
    let (bytes, mut parts, mut d, mut start, mut pos) = (
        src.as_bytes(),
        Vec::new(),
        TsDelims::default(),
        0usize,
        0usize,
    );
    while pos < bytes.len() {
        let next = skip_ts_non_code(bytes, pos);
        if next > pos {
            pos = next;
            continue;
        }
        if bytes[pos] == sep && d.is_top(true) {
            parts.push(&src[start..pos]);
            start = pos + 1;
        } else {
            let _ = d.step(bytes, pos, true);
        }
        pos += 1;
    }
    parts.push(&src[start..]);
    parts
}

fn parse_hand_constant_depth(src: &str, symbol: &str, depth: usize) -> Result<GenConst, String> {
    if depth > 4 {
        return Err(format!("constant recursion limit at `{symbol}`"));
    }
    let init = find_export_const_init(src, symbol)?;
    let trimmed = init
        .trim()
        .strip_suffix("as const")
        .unwrap_or(init.trim())
        .trim();
    if let Ok(val) = parse_ts_const_expr(trimmed) {
        return Ok(val);
    }
    for (op, is_sub) in [(" - ", true), (" + ", false)] {
        if let Some((lhs_raw, rhs_raw)) = trimmed.split_once(op) {
            let lhs = resolve_hand_uint_atom(src, lhs_raw.trim(), depth + 1)?;
            let rhs = resolve_hand_uint_atom(src, rhs_raw.trim(), depth + 1)?;
            let res = if is_sub {
                lhs.checked_sub(rhs)
            } else {
                lhs.checked_add(rhs)
            };
            return res
                .map(GenConst::UInt)
                .ok_or_else(|| format!("arithmetic error in `{trimmed}`"));
        }
    }
    Err(format!("unsupported constant expression `{trimmed}`"))
}

fn resolve_hand_uint_atom(src: &str, atom: &str, depth: usize) -> Result<u64, String> {
    if let Ok(n) = atom
        .chars()
        .filter(|c| *c != '_')
        .collect::<String>()
        .parse::<u64>()
    {
        return Ok(n);
    }
    if is_ident_expr(atom)
        && let GenConst::UInt(n) = parse_hand_constant_depth(src, atom, depth)?
    {
        return Ok(n);
    }
    Err(format!("invalid numeric operand `{atom}`"))
}

fn find_export_const_init<'a>(src: &'a str, symbol: &str) -> Result<&'a str, String> {
    let (bytes, mut pos) = (src.as_bytes(), 0usize);
    while pos < bytes.len() {
        let next = skip_ts_non_code(bytes, pos);
        if next > pos {
            pos = next;
            continue;
        }
        if is_ident_start_byte(bytes[pos]) && (pos == 0 || !is_ident_byte(bytes[pos - 1])) {
            let end = scan_ident_end(bytes, pos);
            if &src[pos..end] == "export"
                && let Some(c1) = next_ident_at(src, bytes, end, "const")
                && let Some(c2) = next_ident_at(src, bytes, c1, symbol)
            {
                let after = skip_ts_ws_comments(bytes, c2);
                let eq = if bytes.get(after) == Some(&b':') {
                    find_top_level_char(bytes, after + 1, b'=')
                } else {
                    (bytes.get(after) == Some(&b'=')).then_some(after)
                };
                if let Some(eq_pos) = eq {
                    let start = skip_ts_ws_comments(bytes, eq_pos + 1);
                    let stmt_end = find_top_level_stop(bytes, start, b";", false)?
                        .ok_or_else(|| "unterminated export const statement".to_string())?;
                    return Ok(src[start..stmt_end].trim());
                }
            }
            pos = end;
            continue;
        }
        pos += 1;
    }
    Err(format!("missing `export const {symbol}`"))
}

fn next_ident_at(src: &str, bytes: &[u8], pos: usize, expected: &str) -> Option<usize> {
    let cur = skip_ts_ws_comments(bytes, pos);
    if cur < bytes.len() && is_ident_start_byte(bytes[cur]) {
        let end = scan_ident_end(bytes, cur);
        (&src[cur..end] == expected).then_some(end)
    } else {
        None
    }
}

fn parse_ts_const_expr(expr: &str) -> Result<GenConst, String> {
    let trimmed = expr.trim();
    match trimmed.as_bytes().first().copied() {
        Some(b'"' | b'\'') => Ok(GenConst::Str(parse_exact_string_literal(trimmed, trimmed)?)),
        Some(b'[') => Ok(GenConst::StrArray(parse_ts_string_array_expr(trimmed)?)),
        Some(b) if b.is_ascii_digit() => {
            let clean: String = trimmed.chars().filter(|c| *c != '_').collect();
            clean
                .parse::<u64>()
                .map(GenConst::UInt)
                .map_err(|_| format!("unsupported constant `{trimmed}`"))
        }
        _ => Err(format!("unsupported constant expression `{trimmed}`")),
    }
}

fn parse_ts_string_array_expr(expr: &str) -> Result<Vec<String>, String> {
    let inner = strip_delimited(expr, b'[', b']', "string array")?;
    split_top_level_bytes(inner, b',')
        .into_iter()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| parse_exact_string_literal(s, "string array"))
        .collect()
}

fn parse_ts_object_raw_props(inner: &str) -> Result<BTreeMap<String, (bool, String)>, String> {
    let (bytes, mut out, mut pos) = (
        inner.as_bytes(),
        BTreeMap::new(),
        skip_ts_ws_comments(inner.as_bytes(), 0),
    );
    while pos < bytes.len() {
        let key = if matches!(bytes[pos], b'"' | b'\'') {
            let (s, next) = parse_ts_string_literal(inner, pos)?;
            pos = next;
            s
        } else if is_ident_start_byte(bytes[pos]) {
            let end = scan_ident_end(bytes, pos);
            let s = inner[pos..end].to_string();
            pos = end;
            s
        } else {
            return Err(format!("expected property key near byte {pos}"));
        };
        pos = skip_ts_ws_comments(bytes, pos);
        let optional = bytes.get(pos) == Some(&b'?');
        if optional {
            pos = skip_ts_ws_comments(bytes, pos + 1);
        }
        if bytes.get(pos) != Some(&b':') {
            return Err(format!("expected `:` after `{key}`"));
        }
        let val_start = skip_ts_ws_comments(bytes, pos + 1);
        let prop_end = find_top_level_stop(bytes, val_start, b"},;", true)?.unwrap_or(bytes.len());
        out.insert(
            key,
            (optional, inner[val_start..prop_end].trim().to_string()),
        );
        pos = if matches!(bytes.get(prop_end), Some(b',' | b';')) {
            skip_ts_ws_comments(bytes, prop_end + 1)
        } else {
            prop_end
        };
    }
    (!out.is_empty())
        .then_some(out)
        .ok_or_else(|| "empty object schema".to_string())
}

fn find_top_level_stop(
    bytes: &[u8],
    mut pos: usize,
    stops: &[u8],
    check_bal: bool,
) -> Result<Option<usize>, String> {
    let mut d = TsDelims::default();
    while pos < bytes.len() {
        let next = skip_ts_non_code(bytes, pos);
        if next > pos {
            pos = next;
            continue;
        }
        if d.is_top(false) && stops.contains(&bytes[pos]) {
            return Ok(Some(pos));
        }
        let res = d.step(bytes, pos, false);
        if check_bal {
            res?;
        }
        pos += 1;
    }
    if check_bal && !d.is_top(false) {
        return Err("unclosed delimiter inside property".to_string());
    }
    Ok(None)
}

fn find_top_level_char(bytes: &[u8], mut pos: usize, target: u8) -> Option<usize> {
    let mut d = TsDelims::default();
    while pos < bytes.len() {
        let next = skip_ts_non_code(bytes, pos);
        if next > pos {
            pos = next;
            continue;
        }
        if bytes[pos] == b'=' && bytes.get(pos + 1) == Some(&b'>') {
            pos += 2;
            continue;
        }
        if bytes[pos] == target && d.is_top(true) {
            return Some(pos);
        }
        if bytes[pos] == b';' && d.is_top(false) {
            return None;
        }
        let _ = d.step(bytes, pos, true);
        pos += 1;
    }
    None
}

fn parse_ts_string_literal(src: &str, start: usize) -> Result<(String, usize), String> {
    let bytes = src.as_bytes();
    let Some(quote) = bytes
        .get(start)
        .copied()
        .filter(|c| matches!(c, b'"' | b'\''))
    else {
        return Err(format!("expected string literal near byte {start}"));
    };
    let mut pos = start + 1;
    let mut out = String::new();
    while pos < bytes.len() {
        if bytes[pos] == b'\\' {
            pos += 1;
            if pos >= bytes.len() {
                return Err("unterminated escape in TS string".to_string());
            }
            out.push(bytes[pos] as char);
            pos += 1;
            continue;
        }
        if bytes[pos] == quote {
            return Ok((out, pos + 1));
        }
        let ch = src[pos..].chars().next().ok_or("invalid UTF-8")?;
        out.push(ch);
        pos += ch.len_utf8();
    }
    Err("unterminated TS string literal".to_string())
}

fn skip_ts_ws_comments(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() {
        if bytes[pos].is_ascii_whitespace() {
            pos += 1;
        } else if let Some(next) = skip_ts_comment(bytes, pos) {
            pos = next;
        } else {
            break;
        }
    }
    pos
}

fn skip_ts_non_code(bytes: &[u8], pos: usize) -> usize {
    if let Some(next) = skip_ts_comment(bytes, pos) {
        return next;
    }
    if matches!(bytes.get(pos), Some(b'"' | b'\'' | b'`')) {
        return scan_quoted_end(bytes, pos + 1, bytes[pos]);
    }
    pos
}

fn skip_ts_comment(bytes: &[u8], pos: usize) -> Option<usize> {
    if bytes[pos..].starts_with(b"//") {
        return Some(
            pos + bytes[pos..]
                .iter()
                .position(|&b| b == b'\n')
                .unwrap_or(bytes.len() - pos),
        );
    }
    bytes[pos..].starts_with(b"/*").then(|| {
        pos + bytes[pos + 2..]
            .windows(2)
            .position(|w| w == b"*/")
            .map_or(bytes.len() - pos, |i| i + 4)
    })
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

fn find_matching_delim(bytes: &[u8], open_pos: usize, open: u8, close: u8) -> Option<usize> {
    if bytes.get(open_pos) != Some(&open) {
        return None;
    }
    let (mut depth, mut pos) = (0usize, open_pos);
    while pos < bytes.len() {
        let next = skip_ts_non_code(bytes, pos);
        if next > pos {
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

fn is_ident_start_byte(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$'
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

fn scan_ident_end(bytes: &[u8], start: usize) -> usize {
    let mut pos = start + 1;
    while pos < bytes.len() && is_ident_byte(bytes[pos]) {
        pos += 1;
    }
    pos
}

fn read_safe_repo_file(canon_root: &Path, repo_root: &Path, rel: &str) -> Result<String, String> {
    let safe = !rel.is_empty()
        && !rel.starts_with('/')
        && !rel.contains('\\')
        && Path::new(rel)
            .components()
            .all(|c| matches!(c, Component::Normal(_)));
    if !safe {
        return Err(format!("unsafe relative path `{rel}`"));
    }
    let joined = repo_root.join(rel);
    let meta = fs::symlink_metadata(&joined).map_err(|e| format!("missing `{rel}`: {e}"))?;
    if meta.file_type().is_symlink() {
        return Err(format!("symlink path `{rel}` is not allowed"));
    }
    let canon_file =
        fs::canonicalize(&joined).map_err(|e| format!("canonicalize `{rel}` failed: {e}"))?;
    if !canon_file.starts_with(canon_root) {
        return Err(format!("path `{rel}` escapes repository root"));
    }
    fs::read_to_string(&canon_file).map_err(|e| format!("read failed: {e}"))
}

fn parse_pending_list(raw: &str, label: &str, errors: &mut Vec<String>) -> Vec<PendingEntry> {
    let (mut entries, mut seen_ids, mut seen_nums, mut prev_num) = (
        Vec::new(),
        BTreeSet::new(),
        BTreeSet::new(),
        None::<(u64, String)>,
    );
    for (idx, line) in raw
        .lines()
        .enumerate()
        .map(|(i, l)| (i + 1, l.trim()))
        .filter(|(_, l)| !l.is_empty())
    {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() != 3 || cols.iter().any(|c| c.trim().is_empty()) {
            errors.push(format!(
                "{label}:{idx}: expected 3 non-empty tab-separated columns"
            ));
            continue;
        }
        let (g_id, drift_key) = (cols[0].trim(), cols[1].trim());
        let Some(num) = g_id
            .strip_prefix("G2-")
            .filter(|d| d.len() >= 3 && d.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|d| d.parse::<u64>().ok())
        else {
            errors.push(format!("{label}:{idx}: invalid pending ID `{g_id}`"));
            continue;
        };
        if !seen_ids.insert(g_id.to_string()) || !seen_nums.insert(num) {
            errors.push(format!("{label}:{idx}: duplicate pending ID `{g_id}`"));
            continue;
        }
        if let Some((prev_n, prev_id)) = prev_num.as_ref()
            && num <= *prev_n
        {
            errors.push(format!(
                "{label}:{idx}: `{g_id}` must sort after `{prev_id}`"
            ));
        }
        prev_num = Some((num, g_id.to_string()));
        entries.push(PendingEntry {
            g_id: g_id.to_string(),
            drift_key: drift_key.to_string(),
        });
    }
    entries
}

pub(crate) fn run_git_stdout(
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

fn check_shrink_only_against_base(
    repo_root: &Path,
    base_ref: &str,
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
        &format!("invalid git base ref `{base_ref}`"),
        errors,
    )?
    .trim()
    .to_string();
    let tree = run_git_stdout(
        repo_root,
        &["ls-tree", "--name-only", &sha, "--", PENDING_PATH],
        "inspect base tree",
        errors,
    )?;
    if !tree.lines().any(|l| l.trim() == PENDING_PATH) {
        return None;
    }
    let spec = format!("{sha}:{PENDING_PATH}");
    let raw_base = run_git_stdout(
        repo_root,
        &["show", &spec],
        &format!("read `{spec}`"),
        errors,
    )?;
    let base_entries = parse_pending_list(&raw_base, &spec, errors);
    let base_map: BTreeMap<String, String> = base_entries
        .iter()
        .map(|i| (i.g_id.clone(), i.drift_key.clone()))
        .collect();
    for (g_id, drift_key) in current_map {
        match base_map.get(g_id) {
            None => errors.push(format!("shrink-only violation against `{base_ref}`: new pending ID `{g_id}` (`{drift_key}`) added in {PENDING_PATH}")),
            Some(base_key) if base_key != drift_key => errors.push(format!("shrink-only violation against `{base_ref}`: pending ID `{g_id}` changed key from `{base_key}` to `{drift_key}`")),
            Some(_) => {}
        }
    }
    Some(base_entries.len())
}
