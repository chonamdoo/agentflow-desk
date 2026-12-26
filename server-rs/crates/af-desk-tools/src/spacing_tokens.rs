use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

pub const SPACING_SCHEMA: &str = "agentflow.design.spacing.v1";
pub const SPACING_SOURCE_REL: &str = "design/tokens/spacing.json";
pub const WEB_SPACING_OUT_REL: &str = "app/apps/web/src/styles/generated-spacing.css";
pub const GPUI_SPACING_OUT_REL: &str =
    "experiments/desk-gpui/crates/desk-ui-kit/src/generated_spacing.rs";
pub const ANDROID_SPACING_OUT_REL: &str = "mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/GeneratedAgentFlowSpacing.kt";
pub const IOS_SPACING_OUT_REL: &str =
    "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/GeneratedAgentFlowSpace.swift";

pub const WEB_WIRING_REL: &str = "app/apps/web/src/index.css";
pub const GPUI_WIRING_REL: &str = "experiments/desk-gpui/crates/desk-ui-kit/src/theme.rs";
pub const ANDROID_WIRING_REL: &str = "mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/AgentFlowTheme.kt";
pub const IOS_WIRING_REL: &str =
    "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/Theme.swift";

const REQUIRED_TOKENS: [(&str, &str, &str, &str, &str, bool); 13] = [
    ("s0_5u", "--s0_5u", "S0_5U", "s0_5u", "u0_5", true),
    ("s1u", "--s1u", "S1U", "s1u", "u1", false),
    ("s1_5u", "--s1_5u", "S1_5U", "s1_5u", "u1_5", true),
    ("s2u", "--s2u", "S2U", "s2u", "u2", false),
    ("s2_5u", "--s2_5u", "S2_5U", "s2_5u", "u2_5", true),
    ("s3u", "--s3u", "S3U", "s3u", "u3", false),
    ("s3_5u", "--s3_5u", "S3_5U", "s3_5u", "u3_5", true),
    ("s4u", "--s4u", "S4U", "s4u", "u4", false),
    ("s5u", "--s5u", "S5U", "s5u", "u5", false),
    ("s6u", "--s6u", "S6U", "s6u", "u6", false),
    ("s7u", "--s7u", "S7U", "s7u", "u7", false),
    ("s8u", "--s8u", "S8U", "s8u", "u8", false),
    ("s9u", "--s9u", "S9U", "s9u", "u9", false),
];

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpacingTokenSpec {
    pub schema: String,
    pub base_unit_px: u32,
    pub tokens: Vec<SpacingToken>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpacingToken {
    pub id: String,
    pub px: u32,
    pub css: String,
    pub rust: String,
    pub kotlin: String,
    pub swift: String,
    pub half_step: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SpacingDriftKind {
    Missing,
    Modified,
    WiringDrift,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SpacingDriftEntry {
    pub path: String,
    pub kind: SpacingDriftKind,
    pub detail: String,
}

pub fn load_spec(path: &Path) -> Result<SpacingTokenSpec, String> {
    let raw = fs::read_to_string(path)
        .map_err(|err| format!("read spacing spec {}: {err}", path.display()))?;
    let spec: SpacingTokenSpec = serde_json::from_str(&raw)
        .map_err(|err| format!("parse spacing spec {}: {err}", path.display()))?;
    validate_spec(&spec)?;
    Ok(spec)
}

pub fn validate_spec(spec: &SpacingTokenSpec) -> Result<(), String> {
    if spec.schema != SPACING_SCHEMA {
        return Err(format!(
            "unsupported spacing schema {:?}; expected {:?}",
            spec.schema, SPACING_SCHEMA
        ));
    }
    if spec.base_unit_px == 0 || !spec.base_unit_px.is_multiple_of(2) {
        return Err(format!(
            "base_unit_px={} must be a positive even integer",
            spec.base_unit_px
        ));
    }
    if spec.tokens.is_empty() {
        return Err("spacing tokens list must not be empty".to_string());
    }

    let base = spec.base_unit_px;
    let half = base / 2;

    let mut seen_ids = BTreeSet::new();
    let mut seen_css = BTreeSet::new();
    let mut seen_rust = BTreeSet::new();
    let mut seen_kotlin = BTreeSet::new();
    let mut seen_swift = BTreeSet::new();
    let mut by_id = BTreeMap::new();
    let mut prev_px = 0u32;

    for token in &spec.tokens {
        if token.px == 0 {
            return Err(format!("token {:?} px must be > 0", token.id));
        }
        if token.px <= prev_px {
            return Err(format!(
                "token {:?} px={} must be strictly greater than previous {}",
                token.id, token.px, prev_px
            ));
        }
        prev_px = token.px;

        if token.half_step {
            if token.px % base != half {
                return Err(format!(
                    "half-step token {:?} px={} must satisfy px % {} == {}",
                    token.id, token.px, base, half
                ));
            }
        } else if token.px % base != 0 {
            return Err(format!(
                "full-step token {:?} px={} must be a multiple of base_unit_px={}",
                token.id, token.px, base
            ));
        }

        if !is_valid_ascii_ident(&token.id) {
            return Err(format!("invalid token id {:?}", token.id));
        }
        if !is_valid_css_var(&token.css) {
            return Err(format!("invalid css var {:?}", token.css));
        }
        if !is_valid_rust_const(&token.rust) {
            return Err(format!("invalid rust const {:?}", token.rust));
        }
        if !is_valid_ascii_ident(&token.kotlin) {
            return Err(format!("invalid kotlin ident {:?}", token.kotlin));
        }
        if !is_valid_ascii_ident(&token.swift) {
            return Err(format!("invalid swift ident {:?}", token.swift));
        }

        if !seen_ids.insert(token.id.as_str()) {
            return Err(format!("duplicate token id {:?}", token.id));
        }
        if !seen_css.insert(token.css.as_str()) {
            return Err(format!("duplicate css var {:?}", token.css));
        }
        if !seen_rust.insert(token.rust.as_str()) {
            return Err(format!("duplicate rust const {:?}", token.rust));
        }
        if !seen_kotlin.insert(token.kotlin.as_str()) {
            return Err(format!("duplicate kotlin ident {:?}", token.kotlin));
        }
        if !seen_swift.insert(token.swift.as_str()) {
            return Err(format!("duplicate swift ident {:?}", token.swift));
        }
        by_id.insert(token.id.as_str(), token);
    }

    for (req_id, req_css, req_rust, req_kotlin, req_swift, req_half) in REQUIRED_TOKENS {
        let Some(token) = by_id.get(req_id) else {
            return Err(format!("missing required spacing token {:?}", req_id));
        };
        if token.css != req_css
            || token.rust != req_rust
            || token.kotlin != req_kotlin
            || token.swift != req_swift
            || token.half_step != req_half
        {
            return Err(format!(
                "required spacing token {:?} symbol/half_step mismatch",
                req_id
            ));
        }
    }

    Ok(())
}

fn is_valid_ascii_ident(ident: &str) -> bool {
    let mut bytes = ident.bytes();
    match bytes.next() {
        Some(b) if b.is_ascii_alphabetic() || b == b'_' => {
            bytes.all(|c| c.is_ascii_alphanumeric() || c == b'_')
        }
        _ => false,
    }
}

fn is_valid_rust_const(ident: &str) -> bool {
    let mut bytes = ident.bytes();
    match bytes.next() {
        Some(b) if b.is_ascii_uppercase() => {
            bytes.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
        }
        _ => false,
    }
}

fn is_valid_css_var(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("--") else {
        return false;
    };
    !rest.is_empty()
        && rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn render_web_css(spec: &SpacingTokenSpec) -> String {
    let mut out = String::from(":root {\n");
    for token in &spec.tokens {
        out.push_str(&format!("  {}: {}px;\n", token.css, token.px));
    }
    out.push_str("}\n");
    out
}

pub fn render_gpui_rs(spec: &SpacingTokenSpec) -> String {
    let mut out = String::new();
    for token in &spec.tokens {
        out.push_str(&format!(
            "pub const {}: f32 = {}.0;\n",
            token.rust, token.px
        ));
    }
    out.push('\n');
    out.push_str(&format!(
        "pub const SPACE_SCALE: [f32; {}] = [\n",
        spec.tokens.len()
    ));
    let mut current_line = String::from("    ");
    for token in &spec.tokens {
        let piece = format!("{},", token.rust);
        let sep_len = if current_line.len() > 4 { 1 } else { 0 };
        if current_line.len() + sep_len + piece.len() > 100 && current_line.len() > 4 {
            out.push_str(&current_line);
            out.push('\n');
            current_line.clear();
            current_line.push_str("    ");
        } else if sep_len == 1 {
            current_line.push(' ');
        }
        current_line.push_str(&piece);
    }
    if current_line.len() > 4 {
        out.push_str(&current_line);
        out.push('\n');
    }
    out.push_str("];\n");
    out
}

pub fn render_android_kt(spec: &SpacingTokenSpec) -> String {
    let mut out = String::from(
        "package com.agentflow.mobile.core.designsystem.theme\n\nimport androidx.compose.ui.unit.dp\n\ninternal object GeneratedAgentFlowSpacing {\n",
    );
    for token in &spec.tokens {
        out.push_str(&format!("    val {} = {}.dp\n", token.kotlin, token.px));
    }
    out.push_str("}\n");
    out
}

pub fn render_ios_swift(spec: &SpacingTokenSpec) -> String {
    let mut out = String::from("import CoreGraphics\n\nenum GeneratedAgentFlowSpace {\n");
    for token in &spec.tokens {
        out.push_str(&format!(
            "    static let {}: CGFloat = {}\n",
            token.swift, token.px
        ));
    }
    out.push_str("}\n");
    out
}

pub fn render_all(spec: &SpacingTokenSpec) -> BTreeMap<&'static str, String> {
    let mut files = BTreeMap::new();
    files.insert(WEB_SPACING_OUT_REL, render_web_css(spec));
    files.insert(GPUI_SPACING_OUT_REL, render_gpui_rs(spec));
    files.insert(ANDROID_SPACING_OUT_REL, render_android_kt(spec));
    files.insert(IOS_SPACING_OUT_REL, render_ios_swift(spec));
    files
}

fn ensure_non_symlink_parent(path: &Path) -> Result<(), String> {
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    fs::create_dir_all(parent)
        .map_err(|err| format!("create parent dir {}: {err}", parent.display()))?;
    let meta = fs::symlink_metadata(parent)
        .map_err(|err| format!("stat parent dir {}: {err}", parent.display()))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return Err(format!(
            "refusing non-directory parent {}",
            parent.display()
        ));
    }
    Ok(())
}

fn read_regular_utf8_no_follow(path: &Path) -> Result<Option<String>, String> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    opts.custom_flags(libc::O_NOFOLLOW);
    let mut file = match opts.open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("open {}: {err}", path.display())),
    };
    let meta = file
        .metadata()
        .map_err(|err| format!("stat {}: {err}", path.display()))?;
    if !meta.file_type().is_file() {
        return Err(format!("refusing non-regular file {}", path.display()));
    }
    let mut buf = String::new();
    file.read_to_string(&mut buf)
        .map_err(|err| format!("read {}: {err}", path.display()))?;
    Ok(Some(buf))
}

fn write_regular_no_follow(path: &Path, content: &str) -> Result<(), String> {
    ensure_non_symlink_parent(path)?;
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.file_type().is_file() => {
            return Err(format!("refusing non-regular target {}", path.display()));
        }
        Ok(_) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(format!("stat {}: {err}", path.display())),
    }
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    opts.custom_flags(libc::O_NOFOLLOW);
    let mut file = opts
        .open(path)
        .map_err(|err| format!("open {} for write: {err}", path.display()))?;
    file.write_all(content.as_bytes())
        .map_err(|err| format!("write {}: {err}", path.display()))
}

pub fn write_spacing_tokens(repo_root: &Path, spec: &SpacingTokenSpec) -> Result<usize, String> {
    validate_spec(spec)?;
    let rendered = render_all(spec);
    for (rel, content) in &rendered {
        write_regular_no_follow(&repo_root.join(rel), content)?;
    }
    Ok(rendered.len())
}

pub fn check_spacing_tokens(
    repo_root: &Path,
    spec: &SpacingTokenSpec,
) -> Result<Vec<SpacingDriftEntry>, String> {
    validate_spec(spec)?;
    let rendered = render_all(spec);
    let mut drift = Vec::new();
    for (rel, expected) in &rendered {
        let target = repo_root.join(rel);
        match read_regular_utf8_no_follow(&target)? {
            Some(actual) if actual == *expected => {}
            Some(_) => drift.push(SpacingDriftEntry {
                path: (*rel).to_string(),
                kind: SpacingDriftKind::Modified,
                detail: "generated file differs from design/tokens/spacing.json".to_string(),
            }),
            None => drift.push(SpacingDriftEntry {
                path: (*rel).to_string(),
                kind: SpacingDriftKind::Missing,
                detail: "generated file is missing".to_string(),
            }),
        }
    }
    check_web_wiring(repo_root, spec, &mut drift)?;
    check_gpui_wiring(repo_root, spec, &mut drift)?;
    check_android_wiring(repo_root, spec, &mut drift)?;
    check_ios_wiring(repo_root, spec, &mut drift)?;
    drift.sort();
    Ok(drift)
}

fn check_web_wiring(
    repo_root: &Path,
    spec: &SpacingTokenSpec,
    drift: &mut Vec<SpacingDriftEntry>,
) -> Result<(), String> {
    let Some(content) = read_regular_utf8_no_follow(&repo_root.join(WEB_WIRING_REL))? else {
        drift.push(SpacingDriftEntry {
            path: WEB_WIRING_REL.to_string(),
            kind: SpacingDriftKind::Missing,
            detail: "web wiring file is missing".to_string(),
        });
        return Ok(());
    };
    let has_import = content
        .lines()
        .any(|line| line.trim() == "@import \"./styles/generated-spacing.css\";");
    if !has_import {
        drift.push(SpacingDriftEntry {
            path: WEB_WIRING_REL.to_string(),
            kind: SpacingDriftKind::WiringDrift,
            detail: "missing @import \"./styles/generated-spacing.css\";".to_string(),
        });
    }
    let uncommented = strip_css_block_comments(&content);
    let mut manual_redefs = BTreeSet::new();
    for segment in uncommented.split(['{', '}', ';']) {
        if let Some((raw_prop, _)) = segment.split_once(':') {
            let prop = raw_prop.trim();
            if spec.tokens.iter().any(|token| token.css == prop) {
                manual_redefs.insert(prop.to_string());
            }
        }
    }
    for css_name in manual_redefs {
        drift.push(SpacingDriftEntry {
            path: WEB_WIRING_REL.to_string(),
            kind: SpacingDriftKind::WiringDrift,
            detail: format!("manual redefinition of {css_name} is forbidden"),
        });
    }
    Ok(())
}

fn strip_css_block_comments(content: &str) -> String {
    let mut out = String::with_capacity(content.len());
    let bytes = content.as_bytes();
    let mut i = 0usize;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < bytes.len() {
                out.push('\\');
                i += 1;
                if let Some(ch) = content[i..].chars().next() {
                    out.push(ch);
                    i += ch.len_utf8();
                }
                continue;
            }
            if b == q {
                quote = None;
            }
            if let Some(ch) = content[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }
        if matches!(b, b'"' | b'\'') {
            quote = Some(b);
            out.push(b as char);
            i += 1;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i < bytes.len() {
                if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    i += 2;
                    break;
                }
                i += 1;
            }
            out.push(' ');
            continue;
        }
        if let Some(ch) = content[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn check_gpui_wiring(
    repo_root: &Path,
    spec: &SpacingTokenSpec,
    drift: &mut Vec<SpacingDriftEntry>,
) -> Result<(), String> {
    let Some(content) = read_regular_utf8_no_follow(&repo_root.join(GPUI_WIRING_REL))? else {
        drift.push(SpacingDriftEntry {
            path: GPUI_WIRING_REL.to_string(),
            kind: SpacingDriftKind::Missing,
            detail: "gpui wiring file is missing".to_string(),
        });
        return Ok(());
    };
    if !content.contains("#[path = \"generated_spacing.rs\"]")
        || !content.contains("mod generated_spacing;")
    {
        drift.push(SpacingDriftEntry {
            path: GPUI_WIRING_REL.to_string(),
            kind: SpacingDriftKind::WiringDrift,
            detail: "missing #[path = \"generated_spacing.rs\"] mod generated_spacing;".to_string(),
        });
    }
    let compact_gpui: String = content.chars().filter(|c| !c.is_whitespace()).collect();
    let has_valid_space_scale = compact_gpui.contains("pubusegenerated_spacing::SPACE_SCALE;")
        || compact_gpui.contains(
            "pubconstSPACE_SCALE:[f32;generated_spacing::SPACE_SCALE.len()]=generated_spacing::SPACE_SCALE;",
        );
    if !has_valid_space_scale {
        drift.push(SpacingDriftEntry {
            path: GPUI_WIRING_REL.to_string(),
            kind: SpacingDriftKind::WiringDrift,
            detail: "SPACE_SCALE must delegate directly to generated_spacing::SPACE_SCALE"
                .to_string(),
        });
    }
    let Some(space_block) = extract_braced_block(&content, "pub mod space") else {
        drift.push(SpacingDriftEntry {
            path: GPUI_WIRING_REL.to_string(),
            kind: SpacingDriftKind::WiringDrift,
            detail: "missing pub mod space block".to_string(),
        });
        return Ok(());
    };
    let space_top = strip_nested_block(space_block, "pub mod legacy");
    let reexported = collect_gpui_reexported_consts(&space_top);
    for token in &spec.tokens {
        let manual_decl = format!("pub const {}", token.rust);
        if space_top.contains(&manual_decl) {
            drift.push(SpacingDriftEntry {
                path: GPUI_WIRING_REL.to_string(),
                kind: SpacingDriftKind::WiringDrift,
                detail: format!("manual declaration of space::{} is forbidden", token.rust),
            });
        } else if !reexported.contains(token.rust.as_str()) {
            drift.push(SpacingDriftEntry {
                path: GPUI_WIRING_REL.to_string(),
                kind: SpacingDriftKind::WiringDrift,
                detail: format!(
                    "space::{} is not re-exported from super::generated_spacing",
                    token.rust
                ),
            });
        }
    }
    Ok(())
}

fn check_android_wiring(
    repo_root: &Path,
    spec: &SpacingTokenSpec,
    drift: &mut Vec<SpacingDriftEntry>,
) -> Result<(), String> {
    let Some(content) = read_regular_utf8_no_follow(&repo_root.join(ANDROID_WIRING_REL))? else {
        drift.push(SpacingDriftEntry {
            path: ANDROID_WIRING_REL.to_string(),
            kind: SpacingDriftKind::Missing,
            detail: "android wiring file is missing".to_string(),
        });
        return Ok(());
    };
    let Some(block) = extract_braced_block(&content, "object AgentFlowSpacing") else {
        drift.push(SpacingDriftEntry {
            path: ANDROID_WIRING_REL.to_string(),
            kind: SpacingDriftKind::WiringDrift,
            detail: "missing object AgentFlowSpacing block".to_string(),
        });
        return Ok(());
    };
    if block.contains(".dp") || block.contains("Dp(") {
        drift.push(SpacingDriftEntry {
            path: ANDROID_WIRING_REL.to_string(),
            kind: SpacingDriftKind::WiringDrift,
            detail: "manual dp literal inside object AgentFlowSpacing is forbidden".to_string(),
        });
    }
    for token in &spec.tokens {
        let expected = format!(
            "val {} = GeneratedAgentFlowSpacing.{}",
            token.kotlin, token.kotlin
        );
        let found = block.lines().any(|line| normalize_ws(line) == expected);
        if !found {
            drift.push(SpacingDriftEntry {
                path: ANDROID_WIRING_REL.to_string(),
                kind: SpacingDriftKind::WiringDrift,
                detail: format!(
                    "AgentFlowSpacing.{} must delegate to GeneratedAgentFlowSpacing.{}",
                    token.kotlin, token.kotlin
                ),
            });
        }
    }
    Ok(())
}

fn check_ios_wiring(
    repo_root: &Path,
    spec: &SpacingTokenSpec,
    drift: &mut Vec<SpacingDriftEntry>,
) -> Result<(), String> {
    let Some(content) = read_regular_utf8_no_follow(&repo_root.join(IOS_WIRING_REL))? else {
        drift.push(SpacingDriftEntry {
            path: IOS_WIRING_REL.to_string(),
            kind: SpacingDriftKind::Missing,
            detail: "ios wiring file is missing".to_string(),
        });
        return Ok(());
    };
    let Some(block) = extract_braced_block(&content, "public enum AgentFlowSpace") else {
        drift.push(SpacingDriftEntry {
            path: IOS_WIRING_REL.to_string(),
            kind: SpacingDriftKind::WiringDrift,
            detail: "missing public enum AgentFlowSpace block".to_string(),
        });
        return Ok(());
    };
    for token in &spec.tokens {
        let expected = format!(
            "public static let {}: CGFloat = GeneratedAgentFlowSpace.{}",
            token.swift, token.swift
        );
        let found = block.lines().any(|line| normalize_ws(line) == expected);
        if !found {
            drift.push(SpacingDriftEntry {
                path: IOS_WIRING_REL.to_string(),
                kind: SpacingDriftKind::WiringDrift,
                detail: format!(
                    "AgentFlowSpace.{} must delegate to GeneratedAgentFlowSpace.{}",
                    token.swift, token.swift
                ),
            });
        }
    }
    Ok(())
}

fn extract_braced_block<'a>(source: &'a str, header: &str) -> Option<&'a str> {
    let start = source.find(header)?;
    let after = &source[start + header.len()..];
    let open_rel = after.find('{')?;
    let body_start = start + header.len() + open_rel + 1;
    let bytes = source.as_bytes();
    let mut depth = 1usize;
    let mut i = body_start;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(&source[body_start..i]);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn strip_nested_block(source: &str, header: &str) -> String {
    let Some(start) = source.find(header) else {
        return source.to_string();
    };
    let after = &source[start + header.len()..];
    let Some(open_rel) = after.find('{') else {
        return source.to_string();
    };
    let body_start = start + header.len() + open_rel + 1;
    let bytes = source.as_bytes();
    let mut depth = 1usize;
    let mut i = body_start;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return format!("{}{}", &source[..start], &source[i + 1..]);
                }
            }
            _ => {}
        }
        i += 1;
    }
    source.to_string()
}

fn collect_gpui_reexported_consts(space_top: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let compact: String = space_top
        .chars()
        .map(|c| if c.is_ascii_whitespace() { ' ' } else { c })
        .collect();
    let prefix = "pub use super::generated_spacing::";
    let mut rest = compact.as_str();
    while let Some(pos) = rest.find(prefix) {
        let after = &rest[pos + prefix.len()..];
        let Some(semi) = after.find(';') else {
            break;
        };
        let item = after[..semi].trim();
        if let Some(inner) = item.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            for part in inner.split(',') {
                let ident = part.trim();
                if !ident.is_empty() {
                    names.insert(ident.to_string());
                }
            }
        } else if !item.is_empty() {
            names.insert(item.to_string());
        }
        rest = &after[semi + 1..];
    }
    names
}

fn normalize_ws(line: &str) -> String {
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn run_cli<W1: Write + ?Sized, W2: Write + ?Sized>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> i32 {
    let mut repo_root = PathBuf::from(".");
    let mut source_override: Option<PathBuf> = None;
    let mut write_mode = false;
    let mut check_mode = false;
    let mut idx = 0usize;

    while idx < args.len() {
        match args[idx].as_str() {
            "--write" => write_mode = true,
            "--check" => check_mode = true,
            "--repo-root" => {
                idx += 1;
                if idx >= args.len() || args[idx].is_empty() {
                    let _ = writeln!(stderr, "gen-spacing-tokens: --repo-root requires a path");
                    return 2;
                }
                repo_root = PathBuf::from(&args[idx]);
            }
            "--source" => {
                idx += 1;
                if idx >= args.len() || args[idx].is_empty() {
                    let _ = writeln!(stderr, "gen-spacing-tokens: --source requires a path");
                    return 2;
                }
                source_override = Some(PathBuf::from(&args[idx]));
            }
            "-h" | "--help" => {
                let _ = writeln!(
                    stdout,
                    "Usage: af-desk-tools gen-spacing-tokens (--write | --check) [--repo-root <DIR>] [--source <FILE>]"
                );
                return 0;
            }
            other => {
                let _ = writeln!(stderr, "gen-spacing-tokens: unknown argument: {other}");
                return 2;
            }
        }
        idx += 1;
    }

    if write_mode == check_mode {
        let _ = writeln!(
            stderr,
            "gen-spacing-tokens: specify exactly one of --write or --check"
        );
        return 2;
    }

    let source_path = source_override.unwrap_or_else(|| repo_root.join(SPACING_SOURCE_REL));
    let spec = match load_spec(&source_path) {
        Ok(spec) => spec,
        Err(err) => {
            let _ = writeln!(stderr, "gen-spacing-tokens: {err}");
            return 1;
        }
    };

    if check_mode {
        return match check_spacing_tokens(&repo_root, &spec) {
            Ok(drift) if drift.is_empty() => {
                let _ = writeln!(
                    stdout,
                    "gen-spacing-tokens: OK ({} files, {} tokens)",
                    4,
                    spec.tokens.len()
                );
                0
            }
            Ok(drift) => {
                for entry in &drift {
                    let _ = writeln!(
                        stderr,
                        "gen-spacing-tokens: drift ({:?}): {} ({})",
                        entry.kind, entry.path, entry.detail
                    );
                }
                1
            }
            Err(err) => {
                let _ = writeln!(stderr, "gen-spacing-tokens: {err}");
                1
            }
        };
    }

    match write_spacing_tokens(&repo_root, &spec) {
        Ok(count) => {
            let _ = writeln!(
                stdout,
                "gen-spacing-tokens: wrote {count} files ({} tokens)",
                spec.tokens.len()
            );
            0
        }
        Err(err) => {
            let _ = writeln!(stderr, "gen-spacing-tokens: {err}");
            1
        }
    }
}
