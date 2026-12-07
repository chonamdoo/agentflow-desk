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

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingEntry {
    g_id: String,
    drift_key: String,
    reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum GenConst {
    UInt(u64),
    Str(String),
    StrArray(Vec<String>),
}

struct ContractSources {
    files: BTreeMap<String, String>,
    consts: BTreeMap<String, GenConst>,
}

pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let mut repo_root = PathBuf::from(".");
    let mut base_ref: Option<String> = None;
    let mut json_out = false;
    let mut i = 0usize;

    while i < args.len() {
        match args[i].as_str() {
            "--repo-root" => {
                let Some(val) = args.get(i + 1).filter(|s| !s.is_empty()) else {
                    let _ = writeln!(stderr, "ERROR: --repo-root requires a path");
                    return 2;
                };
                repo_root = PathBuf::from(val);
                i += 2;
            }
            "--base" => {
                let Some(val) = args
                    .get(i + 1)
                    .filter(|s| !s.is_empty() && !s.starts_with('-'))
                else {
                    let _ = writeln!(stderr, "ERROR: --base requires a valid git ref");
                    return 2;
                };
                base_ref = Some(val.clone());
                i += 2;
            }
            "--json" => {
                json_out = true;
                i += 1;
            }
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
            return GateReport {
                ok: false,
                checked_symbols: 0,
                drift_count: 0,
                pending_count: 0,
                base_pending_count: None,
                unallowed_drifts,
                stale_pending,
                errors,
            };
        }
    };

    let generated_files = render_default_contracts();
    let generated_out = canon_root.join(GENERATED_DIR);
    match check_contracts(&generated_out, &generated_files) {
        Ok(drift) if drift.is_empty() => {}
        Ok(drift) => {
            for entry in drift {
                let kind_str = match entry.kind {
                    DriftKind::Missing => "missing",
                    DriftKind::Modified => "modified",
                    DriftKind::Unexpected => "unexpected",
                };
                errors.push(format!(
                    "generated TS contract drift ({kind_str}): {GENERATED_DIR}/{}",
                    entry.file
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
    for file in ["capabilities.ts", "host-mode.ts", "settings.ts"] {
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
    if hand_sources.len() == 3 {
        let gen_consts = match generated_files.get("constants.ts") {
            Some(raw) => parse_generated_constants(raw, &mut errors),
            None => {
                errors.push("missing generated constants.ts".to_string());
                BTreeMap::new()
            }
        };
        let generated = ContractSources {
            files: generated_files,
            consts: gen_consts,
        };
        checked_symbols = collect_hand_contract_drifts(
            &generated,
            &hand_sources,
            &mut observed_drifts,
            &mut errors,
        );
    }

    let pending_map: BTreeMap<String, String> = pending_entries
        .iter()
        .map(|item| (item.g_id.clone(), item.drift_key.clone()))
        .collect();
    let mut pending_by_key: BTreeMap<&str, &str> = BTreeMap::new();
    for entry in &pending_entries {
        if let Some(prev_id) = pending_by_key.insert(entry.drift_key.as_str(), entry.g_id.as_str())
        {
            errors.push(format!(
                "{PENDING_PATH}: duplicate drift key `{}` on `{prev_id}` and `{}`",
                entry.drift_key, entry.g_id
            ));
        }
    }

    for drift_key in &observed_drifts {
        if !pending_by_key.contains_key(drift_key.as_str()) {
            unallowed_drifts.push(drift_key.clone());
            errors.push(format!(
                "unallowed contract drift `{drift_key}` not in {PENDING_PATH}"
            ));
        }
    }
    for entry in &pending_entries {
        if !observed_drifts.contains(&entry.drift_key) {
            stale_pending.push(entry.g_id.clone());
            errors.push(format!(
                "stale allowlist entry `{}` (`{}`) in {PENDING_PATH} is no longer drifted",
                entry.g_id, entry.drift_key
            ));
        }
    }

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
    let enum_specs: [(&str, &str); 7] = [
        ("capabilities.ts", "CapabilityId"),
        ("capabilities.ts", "CapabilityUnavailableReason"),
        ("host-mode.ts", "HostMode"),
        ("settings.ts", "ImageEngineSetting"),
        ("settings.ts", "ReadAloudContent"),
        ("settings.ts", "ResponseStylePreset"),
        ("settings.ts", "UiLanguage"),
    ];
    for (file, symbol) in enum_specs {
        checked += 1;
        compare_enum(generated, hand_sources, file, symbol, drifts, errors);
    }

    let obj_specs: [(&str, &str); 6] = [
        ("capabilities.ts", "Capabilities"),
        ("host-mode.ts", "HostStatusResponse"),
        ("host-mode.ts", "HostResumeResponse"),
        ("host-mode.ts", "HostModeChangedPayload"),
        ("settings.ts", "AfAttachBackoffSettings"),
        ("settings.ts", "AfProgressSettings"),
    ];
    for (file, symbol) in obj_specs {
        checked += 1;
        compare_object(generated, hand_sources, file, symbol, drifts, errors);
    }

    let const_specs: [(&str, &str); 6] = [
        ("capabilities.ts", "CAPABILITIES_SCHEMA"),
        ("capabilities.ts", "CAPABILITY_UNAVAILABLE_CODE"),
        ("settings.ts", "READ_ALOUD_SUMMARY_MAX_CHARS"),
        ("settings.ts", "READ_ALOUD_FULL_MAX_CHARS"),
        ("settings.ts", "RESPONSE_STYLE_MAX_CUSTOM_CHARS"),
        ("settings.ts", "RESPONSE_STYLE_PRESETS"),
    ];
    for (file, symbol) in const_specs {
        checked += 1;
        compare_constant(generated, hand_sources, file, symbol, drifts, errors);
    }

    checked += 1;
    compare_capability_error_wrapper(hand_sources, drifts, errors);

    checked
}

fn compare_enum(
    generated: &ContractSources,
    hand_sources: &BTreeMap<String, String>,
    file: &str,
    symbol: &str,
    drifts: &mut BTreeSet<String>,
    errors: &mut Vec<String>,
) {
    let Some(gen_src) = generated.files.get(file) else {
        errors.push(format!("missing generated file `{file}`"));
        return;
    };
    let Some(hand_src) = hand_sources.get(file) else {
        errors.push(format!("missing hand-written file `{file}`"));
        return;
    };
    let gen_set = match parse_generated_union_variants(gen_src, symbol) {
        Ok(set) => set,
        Err(err) => {
            errors.push(format!("generated {file}:{symbol}: {err}"));
            return;
        }
    };
    let hand_set = match parse_hand_zod_enum_variants(hand_src, symbol) {
        Ok(set) => set,
        Err(err) => {
            errors.push(format!("{HAND_CONTRACTS_DIR}/{file}:{symbol}: {err}"));
            return;
        }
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
    let Some(gen_src) = generated.files.get(file) else {
        errors.push(format!("missing generated file `{file}`"));
        return;
    };
    let Some(hand_src) = hand_sources.get(file) else {
        errors.push(format!("missing hand-written file `{file}`"));
        return;
    };
    let gen_fields = match parse_generated_object_fields(gen_src, symbol) {
        Ok(set) => set,
        Err(err) => {
            errors.push(format!("generated {file}:{symbol}: {err}"));
            return;
        }
    };
    let hand_fields = match parse_hand_zod_object_fields(hand_src, symbol) {
        Ok(set) => set,
        Err(err) => {
            errors.push(format!("{HAND_CONTRACTS_DIR}/{file}:{symbol}: {err}"));
            return;
        }
    };
    for f in gen_fields.difference(&hand_fields) {
        drifts.insert(format!("{file}:{symbol}:missing_field:{f}"));
    }
    for f in hand_fields.difference(&gen_fields) {
        drifts.insert(format!("{file}:{symbol}:extra_field:{f}"));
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
    let actual = match parse_hand_constant(hand_src, symbol) {
        Ok(val) => val,
        Err(err) => {
            errors.push(format!("{HAND_CONTRACTS_DIR}/{file}:{symbol}: {err}"));
            return;
        }
    };
    if actual != *expected {
        drifts.insert(format!(
            "{file}:{symbol}:const_mismatch:{}",
            format_gen_const(&actual)
        ));
    }
}

fn compare_capability_error_wrapper(
    hand_sources: &BTreeMap<String, String>,
    drifts: &mut BTreeSet<String>,
    errors: &mut Vec<String>,
) {
    let Some(hand_src) = hand_sources.get("capabilities.ts") else {
        return;
    };
    match parse_hand_zod_object_fields(hand_src, "CapabilityUnavailableError") {
        Ok(fields) => {
            if !fields.contains("error") {
                drifts.insert(
                    "capabilities.ts:CapabilityUnavailableError:missing_field:error".to_string(),
                );
            }
            for extra in fields.iter().filter(|f| f.as_str() != "error") {
                drifts.insert(format!(
                    "capabilities.ts:CapabilityUnavailableError:extra_field:{extra}"
                ));
            }
        }
        Err(err) => errors.push(format!(
            "{HAND_CONTRACTS_DIR}/capabilities.ts:CapabilityUnavailableError: {err}"
        )),
    }
}

fn format_gen_const(val: &GenConst) -> String {
    match val {
        GenConst::UInt(n) => n.to_string(),
        GenConst::Str(s) => s.clone(),
        GenConst::StrArray(items) => items.join("|"),
    }
}

fn parse_generated_constants(raw: &str, errors: &mut Vec<String>) -> BTreeMap<String, GenConst> {
    let mut out = BTreeMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some(rest) = trimmed.strip_prefix("export const ") else {
            continue;
        };
        let Some((name, rhs_raw)) = rest.split_once('=') else {
            continue;
        };
        let name = name.trim();
        let rhs = rhs_raw
            .trim()
            .trim_end_matches(';')
            .trim()
            .strip_suffix("as const")
            .unwrap_or(rhs_raw.trim().trim_end_matches(';'))
            .trim();
        match parse_ts_const_expr(rhs) {
            Ok(val) => {
                out.insert(name.to_string(), val);
            }
            Err(err) => errors.push(format!("generated constants.ts:{name}: {err}")),
        }
    }
    out
}

fn parse_generated_union_variants(src: &str, symbol: &str) -> Result<BTreeSet<String>, String> {
    let rhs = find_export_type_rhs(src, symbol)?;
    let mut out = BTreeSet::new();
    let bytes = rhs.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        pos = skip_ts_ws_comments(bytes, pos);
        if pos >= bytes.len() {
            break;
        }
        if bytes[pos] == b'|' {
            pos += 1;
            continue;
        }
        if matches!(bytes[pos], b'"' | b'\'') {
            let (s, next) = parse_ts_string_literal(rhs, pos)?;
            out.insert(s);
            pos = next;
            continue;
        }
        return Err(format!("unexpected token in union type `{symbol}`"));
    }
    if out.is_empty() {
        return Err(format!("empty string union `{symbol}`"));
    }
    Ok(out)
}

fn parse_generated_object_fields(src: &str, symbol: &str) -> Result<BTreeSet<String>, String> {
    let rhs = find_export_type_rhs(src, symbol)?;
    let bytes = rhs.as_bytes();
    let open = skip_ts_ws_comments(bytes, 0);
    if bytes.get(open) != Some(&b'{') {
        return Err(format!("expected object type for `{symbol}`"));
    }
    let close = find_matching_delim(bytes, open, b'{', b'}')
        .ok_or_else(|| format!("unclosed object type for `{symbol}`"))?;
    parse_ts_object_key_names(&rhs[open + 1..close])
}

fn find_export_type_rhs<'a>(src: &'a str, symbol: &str) -> Result<&'a str, String> {
    let prefix = format!("export type {symbol} =");
    for line in src.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(&prefix) {
            return Ok(rest.trim().trim_end_matches(';').trim());
        }
    }
    Err(format!("missing `export type {symbol}`"))
}

fn parse_hand_zod_enum_variants(src: &str, symbol: &str) -> Result<BTreeSet<String>, String> {
    let init = find_export_const_init(src, symbol)?;
    let bytes = init.as_bytes();
    let mut pos = skip_ts_ws_comments(bytes, 0);
    if !init[pos..].starts_with("z.enum") {
        return Err(format!("expected `z.enum(...)` on `{symbol}`"));
    }
    pos = skip_ts_ws_comments(bytes, pos + 6);
    if bytes.get(pos) != Some(&b'(') {
        return Err(format!("expected `(` after `z.enum` on `{symbol}`"));
    }
    let arg_start = skip_ts_ws_comments(bytes, pos + 1);
    let arg_end = find_matching_delim(bytes, pos, b'(', b')')
        .ok_or_else(|| format!("unclosed `z.enum(...)` on `{symbol}`"))?;
    let arg = init[arg_start..arg_end].trim();
    let items = if arg.starts_with('[') {
        parse_ts_string_array_expr(arg)?
    } else if is_ident_start_byte(arg.as_bytes().first().copied().unwrap_or(0))
        && arg.bytes().all(is_ident_byte)
    {
        match parse_hand_constant(src, arg)? {
            GenConst::StrArray(vals) => vals,
            _ => {
                return Err(format!(
                    "constant `{arg}` for `{symbol}` is not a string array"
                ));
            }
        }
    } else {
        return Err(format!("unsupported `z.enum` argument on `{symbol}`"));
    };
    if items.is_empty() {
        return Err(format!("empty `z.enum` on `{symbol}`"));
    }
    Ok(items.into_iter().collect())
}

fn parse_hand_zod_object_fields(src: &str, symbol: &str) -> Result<BTreeSet<String>, String> {
    let init = find_export_const_init(src, symbol)?;
    let bytes = init.as_bytes();
    let mut pos = skip_ts_ws_comments(bytes, 0);
    if !init[pos..].starts_with("z.object") {
        return Err(format!("expected `z.object(...)` on `{symbol}`"));
    }
    pos = skip_ts_ws_comments(bytes, pos + 8);
    if bytes.get(pos) != Some(&b'(') {
        return Err(format!("expected `(` after `z.object` on `{symbol}`"));
    }
    let obj_start = skip_ts_ws_comments(bytes, pos + 1);
    if bytes.get(obj_start) != Some(&b'{') {
        return Err(format!("expected `z.object({{ ... }})` on `{symbol}`"));
    }
    let obj_close = find_matching_delim(bytes, obj_start, b'{', b'}')
        .ok_or_else(|| format!("unclosed `z.object({{ ... }})` on `{symbol}`"))?;
    parse_ts_object_key_names(&init[obj_start + 1..obj_close])
}

fn parse_hand_constant(src: &str, symbol: &str) -> Result<GenConst, String> {
    let init = find_export_const_init(src, symbol)?;
    let trimmed = init
        .trim()
        .strip_suffix("as const")
        .unwrap_or(init.trim())
        .trim();
    parse_ts_const_expr(trimmed)
}

fn find_export_const_init<'a>(src: &'a str, symbol: &str) -> Result<&'a str, String> {
    let bytes = src.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        pos = skip_ts_non_code(bytes, pos);
        if pos >= bytes.len() {
            break;
        }
        if is_ident_start_byte(bytes[pos]) && is_word_boundary_before(bytes, pos) {
            let end = scan_ident_end(bytes, pos);
            if &src[pos..end] == "export" {
                let mut cur = skip_ts_ws_comments(bytes, end);
                if cur < bytes.len() && is_ident_start_byte(bytes[cur]) {
                    let kw_end = scan_ident_end(bytes, cur);
                    if &src[cur..kw_end] == "const" {
                        cur = skip_ts_ws_comments(bytes, kw_end);
                        if cur < bytes.len() && is_ident_start_byte(bytes[cur]) {
                            let name_end = scan_ident_end(bytes, cur);
                            if &src[cur..name_end] == symbol {
                                let after_name = skip_ts_ws_comments(bytes, name_end);
                                let eq_pos = if bytes.get(after_name) == Some(&b':') {
                                    find_top_level_char(bytes, after_name + 1, b'=')
                                } else {
                                    (bytes.get(after_name) == Some(&b'=')).then_some(after_name)
                                };
                                if let Some(eq) = eq_pos {
                                    let val_start = skip_ts_ws_comments(bytes, eq + 1);
                                    let stmt_end = find_ts_stmt_end(bytes, val_start)?;
                                    return Ok(src[val_start..stmt_end].trim());
                                }
                            }
                        }
                    }
                }
            }
            pos = end;
            continue;
        }
        pos += 1;
    }
    Err(format!("missing `export const {symbol}`"))
}

fn parse_ts_const_expr(expr: &str) -> Result<GenConst, String> {
    let trimmed = expr.trim();
    if let Some(first) = trimmed.as_bytes().first().copied() {
        if matches!(first, b'"' | b'\'') {
            let (s, next) = parse_ts_string_literal(trimmed, 0)?;
            if skip_ts_ws_comments(trimmed.as_bytes(), next) == trimmed.len() {
                return Ok(GenConst::Str(s));
            }
            return Err(format!("trailing tokens in string constant `{trimmed}`"));
        }
        if first == b'[' {
            return Ok(GenConst::StrArray(parse_ts_string_array_expr(trimmed)?));
        }
        if first.is_ascii_digit() {
            let clean: String = trimmed.chars().filter(|c| *c != '_').collect();
            if let Ok(n) = clean.parse::<u64>() {
                return Ok(GenConst::UInt(n));
            }
        }
    }
    Err(format!("unsupported constant expression `{trimmed}`"))
}

fn parse_ts_string_array_expr(expr: &str) -> Result<Vec<String>, String> {
    let bytes = expr.as_bytes();
    let open = skip_ts_ws_comments(bytes, 0);
    if bytes.get(open) != Some(&b'[') {
        return Err("expected `[` for string array".to_string());
    }
    let close =
        find_matching_delim(bytes, open, b'[', b']').ok_or("unclosed `[` in string array")?;
    let mut out = Vec::new();
    let mut pos = skip_ts_ws_comments(bytes, open + 1);
    while pos < close {
        if bytes[pos] == b',' {
            pos = skip_ts_ws_comments(bytes, pos + 1);
            continue;
        }
        let (item, next) = parse_ts_string_literal(expr, pos)?;
        out.push(item);
        pos = skip_ts_ws_comments(bytes, next);
        if pos < close && bytes[pos] != b',' {
            return Err("expected `,` between array items".to_string());
        }
        if pos < close {
            pos = skip_ts_ws_comments(bytes, pos + 1);
        }
    }
    Ok(out)
}

fn parse_ts_object_key_names(inner: &str) -> Result<BTreeSet<String>, String> {
    let bytes = inner.as_bytes();
    let mut out = BTreeSet::new();
    let mut pos = skip_ts_ws_comments(bytes, 0);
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
            return Err(format!("expected object property key near byte {pos}"));
        };

        pos = skip_ts_ws_comments(bytes, pos);
        if bytes.get(pos) == Some(&b'?') {
            pos = skip_ts_ws_comments(bytes, pos + 1);
        }
        if bytes.get(pos) != Some(&b':') {
            return Err(format!("expected `:` after object key `{key}`"));
        }
        let val_start = skip_ts_ws_comments(bytes, pos + 1);
        let prop_end = find_top_level_prop_end(bytes, val_start)?;
        out.insert(key);
        pos = if matches!(bytes.get(prop_end), Some(b',' | b';')) {
            skip_ts_ws_comments(bytes, prop_end + 1)
        } else {
            prop_end
        };
    }
    if out.is_empty() {
        return Err("empty object schema".to_string());
    }
    Ok(out)
}

fn find_top_level_prop_end(bytes: &[u8], mut pos: usize) -> Result<usize, String> {
    let (mut brace, mut paren, mut bracket) = (0usize, 0usize, 0usize);
    while pos < bytes.len() {
        let next = skip_ts_non_code(bytes, pos);
        if next > pos {
            pos = next;
            continue;
        }
        match bytes[pos] {
            b'{' => brace += 1,
            b'}' if brace == 0 && paren == 0 && bracket == 0 => return Ok(pos),
            b'}' => brace = brace.saturating_sub(1),
            b'(' => paren += 1,
            b')' if paren == 0 => return Err("unbalanced `)` inside property type".to_string()),
            b')' => paren -= 1,
            b'[' => bracket += 1,
            b']' if bracket == 0 => return Err("unbalanced `]` inside property type".to_string()),
            b']' => bracket -= 1,
            b',' | b';' if brace == 0 && paren == 0 && bracket == 0 => return Ok(pos),
            _ => {}
        }
        pos += 1;
    }
    if brace != 0 || paren != 0 || bracket != 0 {
        return Err("unclosed delimiter inside object property".to_string());
    }
    Ok(bytes.len())
}

fn find_top_level_char(bytes: &[u8], mut pos: usize, target: u8) -> Option<usize> {
    let (mut brace, mut paren, mut bracket, mut angle) = (0usize, 0usize, 0usize, 0usize);
    while pos < bytes.len() {
        let next = skip_ts_non_code(bytes, pos);
        if next > pos {
            pos = next;
            continue;
        }
        let ch = bytes[pos];
        if ch == target && brace == 0 && paren == 0 && bracket == 0 && angle == 0 {
            return Some(pos);
        }
        match ch {
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'<' => angle += 1,
            b'>' if !(pos > 0 && bytes[pos - 1] == b'=') => angle = angle.saturating_sub(1),
            b';' if brace == 0 && paren == 0 && bracket == 0 => return None,
            _ => {}
        }
        pos += 1;
    }
    None
}

fn find_ts_stmt_end(bytes: &[u8], mut pos: usize) -> Result<usize, String> {
    let (mut brace, mut paren, mut bracket) = (0usize, 0usize, 0usize);
    while pos < bytes.len() {
        let next = skip_ts_non_code(bytes, pos);
        if next > pos {
            pos = next;
            continue;
        }
        match bytes[pos] {
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b';' if brace == 0 && paren == 0 && bracket == 0 => return Ok(pos),
            _ => {}
        }
        pos += 1;
    }
    Err("unterminated export const statement".to_string())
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
        let mut idx = pos + 2;
        while idx < bytes.len() && bytes[idx] != b'\n' {
            idx += 1;
        }
        return Some(idx);
    }
    if bytes[pos..].starts_with(b"/*") {
        let mut idx = pos + 2;
        while idx + 1 < bytes.len() {
            if bytes[idx..].starts_with(b"*/") {
                return Some(idx + 2);
            }
            idx += 1;
        }
        return Some(bytes.len());
    }
    None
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

fn is_word_boundary_before(bytes: &[u8], pos: usize) -> bool {
    pos == 0 || !is_ident_byte(bytes[pos - 1])
}

fn scan_ident_end(bytes: &[u8], start: usize) -> usize {
    let mut pos = start + 1;
    while pos < bytes.len() && is_ident_byte(bytes[pos]) {
        pos += 1;
    }
    pos
}

fn read_safe_repo_file(canon_root: &Path, repo_root: &Path, rel: &str) -> Result<String, String> {
    if !is_safe_rel_path(rel) {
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

fn is_safe_rel_path(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.starts_with('/')
        && !rel.contains('\\')
        && Path::new(rel)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

fn parse_g_id_num(s: &str) -> Option<u64> {
    let digits = s.strip_prefix("G2-")?;
    (digits.len() >= 3 && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| digits.parse::<u64>().ok())
        .flatten()
}

fn parse_pending_list(raw: &str, label: &str, errors: &mut Vec<String>) -> Vec<PendingEntry> {
    let mut entries = Vec::new();
    let mut seen_ids = BTreeSet::new();
    let mut prev_num: Option<(u64, String)> = None;
    for (idx, raw_line) in raw.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let line_no = idx + 1;
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() != 3 || cols.iter().any(|c| c.trim().is_empty()) {
            errors.push(format!("{label}:{line_no}: expected 3 non-empty tab-separated columns (G2-NNN<TAB>drift_key<TAB>reason)"));
            continue;
        }
        let (g_id, drift_key, reason) = (cols[0].trim(), cols[1].trim(), cols[2].trim());
        let Some(num) = parse_g_id_num(g_id) else {
            errors.push(format!(
                "{label}:{line_no}: invalid pending ID `{g_id}` (expected G2-NNN)"
            ));
            continue;
        };
        if !seen_ids.insert(g_id.to_string()) {
            errors.push(format!("{label}:{line_no}: duplicate pending ID `{g_id}`"));
            continue;
        }
        if let Some((prev_n, prev_id)) = prev_num.as_ref()
            && num < *prev_n
        {
            errors.push(format!(
                "{label}:{line_no}: pending IDs must be sorted (`{g_id}` follows `{prev_id}`)"
            ));
        }
        prev_num = Some((num, g_id.to_string()));
        entries.push(PendingEntry {
            g_id: g_id.to_string(),
            drift_key: drift_key.to_string(),
            reason: reason.to_string(),
        });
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
    let rev_arg = format!("{base_ref}^{{commit}}");
    let base_sha = run_git_stdout(
        repo_root,
        &["rev-parse", "--verify", "--end-of-options", &rev_arg],
        &format!("invalid git base ref `{base_ref}`"),
        errors,
    )?
    .trim()
    .to_string();

    let tree_stdout = run_git_stdout(
        repo_root,
        &["ls-tree", "--name-only", &base_sha, "--", PENDING_PATH],
        &format!("failed to inspect base tree `{base_sha}`"),
        errors,
    )?;
    if !tree_stdout.lines().any(|line| line.trim() == PENDING_PATH) {
        return None;
    }

    let spec = format!("{base_sha}:{PENDING_PATH}");
    let raw_base = run_git_stdout(
        repo_root,
        &["show", &spec],
        &format!("failed to read `{spec}`"),
        errors,
    )?;
    let base_entries = parse_pending_list(&raw_base, &spec, errors);
    let base_map: BTreeMap<String, String> = base_entries
        .iter()
        .map(|i| (i.g_id.clone(), i.drift_key.clone()))
        .collect();

    for (g_id, drift_key) in current_map {
        match base_map.get(g_id) {
            None => errors.push(format!(
                "shrink-only violation against `{base_ref}`: new pending ID `{g_id}` (`{drift_key}`) added in {PENDING_PATH}"
            )),
            Some(base_key) if base_key != drift_key => errors.push(format!(
                "shrink-only violation against `{base_ref}`: pending ID `{g_id}` changed key from `{base_key}` to `{drift_key}`"
            )),
            Some(_) => {}
        }
    }
    Some(base_entries.len())
}
