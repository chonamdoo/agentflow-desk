use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::improvement_collectors::{CollectorLimits, ImprovementScope};

pub const EXCLUDED_DIR_NAMES: &[&str] = &[
    ".git",
    ".agent-flow",
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    ".turbo",
    "__pycache__",
    ".venv",
    "vendor",
];

pub const DOC_EXTENSIONS: &[&str] = &["md", "markdown", "mdx", "txt"];

pub const CODE_EXTENSIONS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "py", "go", "kt", "kts", "java", "swift", "c",
    "cc", "cpp", "h", "hpp",
];

pub const ARTIFACT_EXTENSIONS: &[&str] = &["bak", "orig", "tmp", "old", "unused"];

#[derive(Debug, Clone)]
pub struct ScopeFile {
    pub rel_path: String,
    pub abs_path: PathBuf,
    pub size_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct ScopeGuard {
    scope: ImprovementScope,
    canonical_root: PathBuf,
    code_scope_globs: Vec<String>,
    limits: CollectorLimits,
}

#[derive(Debug, Clone)]
pub struct WalkResult {
    pub files: Vec<ScopeFile>,
    pub skipped_symlinks: usize,
    pub skipped_outside_scope: usize,
    pub truncated: bool,
}

impl ScopeGuard {
    pub fn new(
        scope: ImprovementScope,
        project_root: &Path,
        raw_globs: &[String],
        limits: CollectorLimits,
    ) -> Result<Self, String> {
        let canonical_root = project_root
            .canonicalize()
            .map_err(|_| "project_root: unreadable_path".to_string())?;
        if !canonical_root.is_dir() {
            return Err("project_root: not_a_directory".to_string());
        }
        let mut normalized_globs = Vec::with_capacity(raw_globs.len());
        for (idx, raw) in raw_globs.iter().enumerate() {
            let norm = validate_and_normalize_glob(raw)
                .map_err(|reason| format!("codeScopeGlobs[{idx}]: {reason}"))?;
            normalized_globs.push(norm);
        }
        if scope == ImprovementScope::Mixed && normalized_globs.is_empty() {
            return Err("codeScopeGlobs: required_for_mixed_scope".to_string());
        }
        if scope == ImprovementScope::General && !normalized_globs.is_empty() {
            return Err("codeScopeGlobs: forbidden_for_general_scope".to_string());
        }
        Ok(Self {
            scope,
            canonical_root,
            code_scope_globs: normalized_globs,
            limits,
        })
    }

    pub fn scope(&self) -> ImprovementScope {
        self.scope
    }

    pub fn canonical_root(&self) -> &Path {
        &self.canonical_root
    }

    pub fn code_scope_globs(&self) -> &[String] {
        &self.code_scope_globs
    }

    pub fn limits(&self) -> &CollectorLimits {
        &self.limits
    }

    pub fn allows_coding_signal(&self) -> bool {
        matches!(
            self.scope,
            ImprovementScope::Coding | ImprovementScope::Mixed
        )
    }

    pub fn matches_code_scope(&self, rel_path: &str) -> bool {
        let Some(norm) = normalize_relative_path(rel_path) else {
            return false;
        };
        if has_excluded_segment(&norm) {
            return false;
        }
        if self.code_scope_globs.is_empty() {
            return self.scope == ImprovementScope::Coding;
        }
        self.code_scope_globs
            .iter()
            .any(|pattern| glob_matches(pattern, &norm))
    }

    pub fn allows_code_file(&self, rel_path: &str) -> bool {
        if !self.allows_coding_signal() {
            return false;
        }
        let Some(norm) = normalize_relative_path(rel_path) else {
            return false;
        };
        if has_excluded_segment(&norm) {
            return false;
        }
        match self.scope {
            ImprovementScope::General => false,
            ImprovementScope::Mixed => self.matches_code_scope(&norm),
            ImprovementScope::Coding => {
                if self.code_scope_globs.is_empty() {
                    true
                } else {
                    self.matches_code_scope(&norm)
                }
            }
        }
    }

    pub fn allows_doc_file(&self, rel_path: &str) -> bool {
        let Some(norm) = normalize_relative_path(rel_path) else {
            return false;
        };
        if has_excluded_segment(&norm) {
            return false;
        }
        if !has_extension(&norm, DOC_EXTENSIONS) {
            return false;
        }
        match self.scope {
            ImprovementScope::General => true,
            ImprovementScope::Mixed => !self.matches_code_scope(&norm),
            ImprovementScope::Coding => true,
        }
    }

    pub fn resolve_existing_file_safe(&self, candidate: &Path) -> Option<PathBuf> {
        let meta = fs::symlink_metadata(candidate).ok()?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return None;
        }
        let canonical = candidate.canonicalize().ok()?;
        if !canonical.starts_with(&self.canonical_root) {
            return None;
        }
        let rel = canonical.strip_prefix(&self.canonical_root).ok()?;
        let rel_str = path_to_posix(rel)?;
        if has_excluded_segment(&rel_str) {
            return None;
        }
        Some(canonical)
    }

    pub fn resolve_doc_link_target(&self, source_rel_path: &str, raw_target: &str) -> LinkCheck {
        let target = raw_target
            .split('#')
            .next()
            .unwrap_or("")
            .split('?')
            .next()
            .unwrap_or("")
            .trim();
        if target.is_empty() {
            return LinkCheck::Ignored;
        }
        if target.starts_with('/') {
            return LinkCheck::Broken;
        }
        let source_parent = Path::new(source_rel_path)
            .parent()
            .unwrap_or_else(|| Path::new(""));
        let joined = source_parent.join(target);
        let Some(norm_rel) = normalize_path_components(&joined) else {
            return LinkCheck::EscapesRoot;
        };
        if has_excluded_segment(&norm_rel) && self.scope == ImprovementScope::General {
            return LinkCheck::EscapesRoot;
        }
        let abs = self.canonical_root.join(&norm_rel);
        let meta = match fs::symlink_metadata(&abs) {
            Ok(m) => m,
            Err(_) => return LinkCheck::Broken,
        };
        if meta.file_type().is_symlink() {
            return LinkCheck::EscapesRoot;
        }
        match abs.canonicalize() {
            Ok(canonical) if canonical.starts_with(&self.canonical_root) => LinkCheck::Valid,
            _ => LinkCheck::EscapesRoot,
        }
    }

    pub fn walk_docs(&self) -> WalkResult {
        self.walk_filtered(|rel, is_doc, _is_code, _is_artifact| {
            is_doc && self.allows_doc_file(rel)
        })
    }

    pub fn walk_code_files(&self) -> WalkResult {
        if !self.allows_coding_signal() {
            return WalkResult {
                files: Vec::new(),
                skipped_symlinks: 0,
                skipped_outside_scope: 0,
                truncated: false,
            };
        }
        self.walk_filtered(|rel, _is_doc, is_code, _is_artifact| {
            is_code && self.allows_code_file(rel)
        })
    }

    pub fn walk_code_and_artifacts(&self) -> WalkResult {
        if !self.allows_coding_signal() {
            return WalkResult {
                files: Vec::new(),
                skipped_symlinks: 0,
                skipped_outside_scope: 0,
                truncated: false,
            };
        }
        self.walk_filtered(|rel, _is_doc, is_code, is_artifact| {
            (is_code || is_artifact) && self.allows_code_file(rel)
        })
    }

    fn walk_filtered<F>(&self, accept: F) -> WalkResult
    where
        F: Fn(&str, bool, bool, bool) -> bool,
    {
        let mut files = Vec::new();
        let mut skipped_symlinks = 0usize;
        let mut skipped_outside_scope = 0usize;
        let mut truncated = false;
        let mut stack = vec![(self.canonical_root.clone(), 0usize)];
        let mut visited = BTreeSet::new();

        while let Some((dir, depth)) = stack.pop() {
            if depth > self.limits.max_depth {
                truncated = true;
                continue;
            }
            let Ok(read_dir) = fs::read_dir(&dir) else {
                continue;
            };
            let mut entries: Vec<PathBuf> = read_dir
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .collect();
            entries.sort();

            for path in entries {
                let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if EXCLUDED_DIR_NAMES.contains(&file_name) {
                    continue;
                }
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    skipped_symlinks += 1;
                    continue;
                }
                let Ok(canonical) = path.canonicalize() else {
                    continue;
                };
                if !canonical.starts_with(&self.canonical_root) {
                    skipped_symlinks += 1;
                    continue;
                }
                if !visited.insert(canonical.clone()) {
                    continue;
                }
                let Ok(rel_path) = canonical.strip_prefix(&self.canonical_root) else {
                    continue;
                };
                let Some(rel_str) = path_to_posix(rel_path) else {
                    continue;
                };
                if has_excluded_segment(&rel_str) {
                    continue;
                }
                if meta.file_type().is_dir() {
                    stack.push((canonical, depth + 1));
                    continue;
                }
                if !meta.file_type().is_file() {
                    continue;
                }
                let is_doc = has_extension(&rel_str, DOC_EXTENSIONS);
                let is_code = has_extension(&rel_str, CODE_EXTENSIONS);
                let is_artifact = has_extension(&rel_str, ARTIFACT_EXTENSIONS);
                if !accept(&rel_str, is_doc, is_code, is_artifact) {
                    if is_doc || is_code || is_artifact {
                        skipped_outside_scope += 1;
                    }
                    continue;
                }
                if files.len() >= self.limits.max_files {
                    truncated = true;
                    break;
                }
                files.push(ScopeFile {
                    rel_path: rel_str,
                    abs_path: canonical,
                    size_bytes: meta.len(),
                });
            }
            if truncated && files.len() >= self.limits.max_files {
                break;
            }
        }
        files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        WalkResult {
            files,
            skipped_symlinks,
            skipped_outside_scope,
            truncated,
        }
    }

    pub fn read_bounded_utf8(
        &self,
        file: &ScopeFile,
        remaining_bytes: &mut usize,
    ) -> Option<String> {
        let meta = fs::symlink_metadata(&file.abs_path).ok()?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return None;
        }
        let canonical = file.abs_path.canonicalize().ok()?;
        if !canonical.starts_with(&self.canonical_root) {
            return None;
        }
        let size = usize::try_from(meta.len()).ok()?;
        if size > self.limits.max_file_bytes || size > *remaining_bytes {
            return None;
        }
        let content = fs::read_to_string(&canonical).ok()?;
        *remaining_bytes = remaining_bytes.saturating_sub(content.len());
        Some(content)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkCheck {
    Ignored,
    Valid,
    Broken,
    EscapesRoot,
}

pub fn has_extension(rel_path: &str, allowed: &[&str]) -> bool {
    let ext = Path::new(rel_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    matches!(ext.as_deref(), Some(e) if allowed.contains(&e))
}

pub fn has_excluded_segment(rel_path: &str) -> bool {
    rel_path
        .split('/')
        .any(|seg| EXCLUDED_DIR_NAMES.contains(&seg))
}

pub fn validate_and_normalize_glob(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("empty_glob");
    }
    if trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return Err("absolute_glob_forbidden");
    }
    let replaced = trimmed.replace('\\', "/");
    if replaced.len() >= 2 && replaced.as_bytes()[1] == b':' {
        return Err("absolute_glob_forbidden");
    }
    let mut parts = Vec::new();
    for seg in replaced.split('/') {
        match seg {
            "" | "." => continue,
            ".." => return Err("parent_traversal_forbidden"),
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        return Err("empty_glob");
    }
    if parts.iter().any(|p| EXCLUDED_DIR_NAMES.contains(p)) {
        return Err("excluded_segment_forbidden");
    }
    Ok(parts.join("/"))
}

pub fn normalize_relative_path(raw: &str) -> Option<String> {
    let replaced = raw.trim().replace('\\', "/");
    if replaced.is_empty() || replaced.starts_with('/') {
        return None;
    }
    if replaced.len() >= 2 && replaced.as_bytes()[1] == b':' {
        return None;
    }
    let mut parts = Vec::new();
    for seg in replaced.split('/') {
        match seg {
            "" | "." => continue,
            ".." => return None,
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

fn normalize_path_components(path: &Path) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::Normal(s) => {
                parts.push(s.to_str()?.to_string());
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

fn path_to_posix(path: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for comp in path.components() {
        if let Component::Normal(s) = comp {
            parts.push(s.to_str()?);
        } else {
            return None;
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

pub fn glob_matches(pattern: &str, text: &str) -> bool {
    let Some(norm_pat) = normalize_relative_path(pattern) else {
        return false;
    };
    let Some(norm_text) = normalize_relative_path(text) else {
        return false;
    };
    let pat_segs: Vec<&str> = norm_pat.split('/').collect();
    let txt_segs: Vec<&str> = norm_text.split('/').collect();
    let mut memo = vec![vec![None; txt_segs.len() + 1]; pat_segs.len() + 1];
    match_segments_dp(&pat_segs, &txt_segs, 0, 0, &mut memo)
}

fn match_segments_dp(
    pat: &[&str],
    txt: &[&str],
    pi: usize,
    ti: usize,
    memo: &mut [Vec<Option<bool>>],
) -> bool {
    if let Some(cached) = memo[pi][ti] {
        return cached;
    }
    let res = if pi == pat.len() && ti == txt.len() {
        true
    } else if pi == pat.len() {
        false
    } else if pat[pi] == "**" {
        let skip_star = match_segments_dp(pat, txt, pi + 1, ti, memo);
        let consume_one = ti < txt.len() && match_segments_dp(pat, txt, pi, ti + 1, memo);
        skip_star || consume_one
    } else if ti == txt.len() {
        false
    } else if match_segment(pat[pi].as_bytes(), txt[ti].as_bytes()) {
        match_segments_dp(pat, txt, pi + 1, ti + 1, memo)
    } else {
        false
    };
    memo[pi][ti] = Some(res);
    res
}

fn match_segment(pat: &[u8], txt: &[u8]) -> bool {
    let mut pi = 0usize;
    let mut ti = 0usize;
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while ti < txt.len() {
        if pi < pat.len() && (pat[pi] == b'?' || pat[pi] == txt[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pat.len() && pat[pi] == b'*' {
            star_pi = Some(pi);
            pi += 1;
            star_ti = ti;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }

    while pi < pat.len() && pat[pi] == b'*' {
        pi += 1;
    }
    pi == pat.len()
}
