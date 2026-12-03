use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrontmatterValue {
    Scalar(String),
    Map(BTreeMap<String, String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillBundle {
    pub skill_dir: PathBuf,
    pub skill_md_path: PathBuf,
    pub raw_text: String,
    pub byte_size: usize,
    pub line_count: usize,
    pub frontmatter: BTreeMap<String, FrontmatterValue>,
    pub body: String,
    pub headings: Vec<(usize, String)>,
    pub referenced_paths: Vec<String>,
    pub bundle_sha256: String,
    pub parse_errors: Vec<String>,
}

impl SkillBundle {
    pub fn name(&self) -> String {
        match self.frontmatter.get("name") {
            Some(FrontmatterValue::Scalar(s)) => s.trim().to_string(),
            _ => String::new(),
        }
    }

    pub fn description(&self) -> String {
        match self.frontmatter.get("description") {
            Some(FrontmatterValue::Scalar(s)) => s.trim().to_string(),
            _ => String::new(),
        }
    }

    pub fn version(&self) -> String {
        if let Some(FrontmatterValue::Map(meta)) = self.frontmatter.get("metadata")
            && let Some(ver) = meta.get("version")
            && !ver.trim().is_empty()
        {
            return ver.trim().to_string();
        }
        if let Some(FrontmatterValue::Scalar(ver)) = self.frontmatter.get("version")
            && !ver.trim().is_empty()
        {
            return ver.trim().to_string();
        }
        self.skill_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string()
    }

    pub fn license_name(&self) -> String {
        match self.frontmatter.get("license") {
            Some(FrontmatterValue::Scalar(s)) => s.trim().to_string(),
            _ => String::new(),
        }
    }
}

pub fn is_valid_kebab_slug(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() < 2 || bytes.len() > 64 {
        return false;
    }
    let Some(&first) = bytes.first() else {
        return false;
    };
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    bytes
        .iter()
        .skip(1)
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

fn unquote_yaml_scalar(raw: &str) -> String {
    let value = raw.trim();
    let bytes = value.as_bytes();
    if bytes.len() >= 2
        && let (Some(&first), Some(&last)) = (bytes.first(), bytes.last())
        && first == last
        && (first == b'\'' || first == b'"')
    {
        let inner = &value[1..value.len() - 1];
        if first == b'"' {
            return inner
                .replace("\\\"", "\"")
                .replace("\\n", "\n")
                .replace("\\\\", "\\");
        }
        return inner.to_string();
    }
    value.to_string()
}

pub fn parse_frontmatter(text: &str) -> (BTreeMap<String, FrontmatterValue>, String, Vec<String>) {
    let mut errors = Vec::new();
    let normalized = text.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    if lines.first().map(|l| l.trim()) != Some("---") {
        return (
            BTreeMap::new(),
            normalized,
            vec!["missing_frontmatter_opening_delimiter".to_string()],
        );
    }

    let mut closing_idx = None;
    for (idx, line) in lines.iter().enumerate().skip(1) {
        if line.trim() == "---" {
            closing_idx = Some(idx);
            break;
        }
    }

    let Some(close) = closing_idx else {
        return (
            BTreeMap::new(),
            normalized,
            vec!["missing_frontmatter_closing_delimiter".to_string()],
        );
    };

    let fm_lines = lines.get(1..close).unwrap_or(&[]);
    let body_lines = lines.get(close + 1..).unwrap_or(&[]);
    let body = body_lines.join("\n").trim_start_matches('\n').to_string();

    let mut data: BTreeMap<String, FrontmatterValue> = BTreeMap::new();
    let mut current_section: Option<String> = None;
    let mut idx = 0usize;

    while idx < fm_lines.len() {
        let Some(&line) = fm_lines.get(idx) else {
            break;
        };
        if line.trim().is_empty() {
            idx += 1;
            continue;
        }
        let indent = line.len() - line.trim_start_matches(' ').len();
        let stripped = line.trim();
        let Some((raw_key, raw_val_part)) = stripped.split_once(':') else {
            errors.push(format!("malformed_frontmatter_line:{}", idx + 2));
            idx += 1;
            continue;
        };

        let key = raw_key.trim().to_string();
        let raw_val = raw_val_part.trim();

        if indent == 0 {
            if raw_val.is_empty() {
                data.insert(key.clone(), FrontmatterValue::Map(BTreeMap::new()));
                current_section = Some(key);
                idx += 1;
                continue;
            }
            current_section = None;
            if matches!(raw_val, "|" | ">" | "|-" | ">-") {
                let mut block_lines = Vec::new();
                idx += 1;
                while idx < fm_lines.len() {
                    let Some(&nxt) = fm_lines.get(idx) else {
                        break;
                    };
                    let nxt_indent = nxt.len() - nxt.trim_start_matches(' ').len();
                    if !nxt.trim().is_empty() && nxt_indent == 0 {
                        break;
                    }
                    let t = nxt.trim();
                    if !t.is_empty() {
                        block_lines.push(t);
                    }
                    idx += 1;
                }
                let joiner = if raw_val.starts_with('|') { "\n" } else { " " };
                data.insert(
                    key,
                    FrontmatterValue::Scalar(block_lines.join(joiner).trim().to_string()),
                );
                continue;
            }
            data.insert(key, FrontmatterValue::Scalar(unquote_yaml_scalar(raw_val)));
            idx += 1;
            continue;
        }

        if let Some(sec) = current_section.as_deref()
            && let Some(FrontmatterValue::Map(map)) = data.get_mut(sec)
        {
            map.insert(key, unquote_yaml_scalar(raw_val));
        } else {
            errors.push(format!("unexpected_indentation_line:{}", idx + 2));
        }
        idx += 1;
    }

    (data, body, errors)
}

pub fn extract_headings(body: &str) -> Vec<(usize, String)> {
    let mut headings = Vec::new();
    let mut in_fence = false;
    for line in body.lines() {
        let stripped = line.trim();
        if stripped.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let hashes = line.bytes().take_while(|b| *b == b'#').count();
        if (1..=6).contains(&hashes)
            && let Some(rest) = line.get(hashes..)
            && let Some(first_ch) = rest.chars().next()
            && first_ch.is_whitespace()
        {
            let title = rest.trim();
            if !title.is_empty() {
                headings.push((hashes, title.to_string()));
            }
        }
    }
    headings
}

fn is_ref_path_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'-')
}

pub fn extract_local_references(body: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut seen = BTreeSet::new();

    let bytes = body.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        if bytes[pos] == b'['
            && let Some(close_bracket_rel) = body[pos + 1..].find(']')
        {
            let close_bracket = pos + 1 + close_bracket_rel;
            if close_bracket > pos + 1
                && bytes.get(close_bracket + 1) == Some(&b'(')
                && let Some(close_paren_rel) = body[close_bracket + 2..].find(')')
            {
                let raw_target = &body[close_bracket + 2..close_bracket + 2 + close_paren_rel];
                let target = raw_target
                    .trim()
                    .split('#')
                    .next()
                    .unwrap_or("")
                    .to_string();
                if !target.is_empty()
                    && !target.starts_with("http://")
                    && !target.starts_with("https://")
                    && !target.starts_with("mailto:")
                    && !target.starts_with('/')
                    && seen.insert(target.clone())
                {
                    found.push(target);
                }
                pos = close_bracket + 2 + close_paren_rel + 1;
                continue;
            }
        }
        pos += 1;
    }

    let needle = "references/";
    let mut rpos = 0usize;
    while rpos < bytes.len() {
        let Some(rel) = body[rpos..].find(needle) else {
            break;
        };
        let start = rpos + rel;
        let boundary_ok = if start == 0 {
            true
        } else {
            body[..start]
                .chars()
                .next_back()
                .is_some_and(|ch| ch.is_whitespace() || matches!(ch, '`' | '"' | '\'' | '('))
        };
        if boundary_ok {
            let mut end = start + needle.len();
            while end < bytes.len() && is_ref_path_byte(bytes[end]) {
                end += 1;
            }
            if end > start + needle.len() {
                let candidate = body[start..end]
                    .trim()
                    .trim_end_matches(['.', ',', ':', ';', ')']);
                if !candidate.contains('*')
                    && !candidate.contains('<')
                    && !candidate.contains('>')
                    && candidate.len() > needle.len()
                    && seen.insert(candidate.to_string())
                {
                    found.push(candidate.to_string());
                }
            }
            rpos = end;
        } else {
            rpos = start + 1;
        }
    }

    found
}

pub fn sha256_hex_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn has_ignored_component(path: &Path) -> bool {
    path.components().any(|c| match c {
        Component::Normal(s) => s == ".git" || s == "__pycache__",
        _ => false,
    })
}

fn collect_bundle_files(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = fs::read_dir(&dir)
            .map_err(|err| format!("Failed to read dir {}: {err}", dir.display()))?;
        for entry_res in entries {
            let entry = entry_res.map_err(|err| err.to_string())?;
            let path = entry.path();
            if let Ok(rel) = path.strip_prefix(root)
                && has_ignored_component(rel)
            {
                continue;
            }
            let ft = entry.file_type().map_err(|err| err.to_string())?;
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file() {
                files.push(path);
            }
        }
    }
    files.sort();
    Ok(files)
}

pub fn compute_bundle_sha256(skill_dir: &Path) -> Result<String, String> {
    let mut hasher = Sha256::new();
    for path in collect_bundle_files(skill_dir)? {
        let rel = path
            .strip_prefix(skill_dir)
            .unwrap_or(&path)
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        let raw =
            fs::read(&path).map_err(|err| format!("Failed to read {}: {err}", path.display()))?;
        let file_digest = sha256_hex_bytes(&raw);
        hasher.update(format!("{rel}\0{file_digest}\n").as_bytes());
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        let _ = write!(out, "{b:02x}");
    }
    Ok(out)
}

pub fn resolve_skill_md_path(skill_path: &Path) -> Result<PathBuf, String> {
    let resolved = fs::canonicalize(skill_path)
        .map_err(|_| format!("Skill file not found: {}", skill_path.display()))?;
    if resolved.is_dir() {
        let candidate = resolved.join("SKILL.md");
        if !candidate.is_file() {
            return Err(format!(
                "SKILL.md not found in directory: {}",
                resolved.display()
            ));
        }
        return Ok(candidate);
    }
    if !resolved.is_file() {
        return Err(format!("Skill file not found: {}", resolved.display()));
    }
    Ok(resolved)
}

pub fn load_skill_bundle(skill_path: &Path) -> Result<SkillBundle, String> {
    let skill_md_path = resolve_skill_md_path(skill_path)?;
    let skill_dir = skill_md_path
        .parent()
        .ok_or_else(|| format!("Invalid skill path: {}", skill_md_path.display()))?
        .to_path_buf();
    let raw_bytes = fs::read(&skill_md_path)
        .map_err(|err| format!("Failed to read {}: {err}", skill_md_path.display()))?;
    let raw_text = String::from_utf8(raw_bytes.clone())
        .map_err(|err| format!("Invalid UTF-8 in {}: {err}", skill_md_path.display()))?;
    let (frontmatter, body, parse_errors) = parse_frontmatter(&raw_text);
    let headings = extract_headings(&body);
    let referenced_paths = extract_local_references(&body);
    let bundle_sha256 = compute_bundle_sha256(&skill_dir)?;
    let line_count = raw_text.lines().count();

    Ok(SkillBundle {
        skill_dir,
        skill_md_path,
        raw_text,
        byte_size: raw_bytes.len(),
        line_count,
        frontmatter,
        body,
        headings,
        referenced_paths,
        bundle_sha256,
        parse_errors,
    })
}
