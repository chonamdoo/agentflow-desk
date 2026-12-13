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
    "experiments/desk-gpui/crates/desk-gpui/src/generated_spacing.rs";
pub const ANDROID_SPACING_OUT_REL: &str = "mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/GeneratedAgentFlowSpacing.kt";
pub const IOS_SPACING_OUT_REL: &str =
    "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/GeneratedAgentFlowSpace.swift";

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
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SpacingDriftEntry {
    pub path: String,
    pub kind: SpacingDriftKind,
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
    if spec.base_unit_px == 0 {
        return Err("base_unit_px must be > 0".to_string());
    }
    if spec.tokens.is_empty() {
        return Err("spacing tokens list must not be empty".to_string());
    }

    let mut seen_ids = BTreeSet::new();
    let mut seen_css = BTreeSet::new();
    let mut seen_rust = BTreeSet::new();
    let mut seen_kotlin = BTreeSet::new();
    let mut seen_swift = BTreeSet::new();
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
            }),
            None => drift.push(SpacingDriftEntry {
                path: (*rel).to_string(),
                kind: SpacingDriftKind::Missing,
            }),
        }
    }
    drift.sort();
    Ok(drift)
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
                        "gen-spacing-tokens: drift ({:?}): {}",
                        entry.kind, entry.path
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
