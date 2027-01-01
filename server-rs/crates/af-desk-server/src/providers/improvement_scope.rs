use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use af_desk_db::models::{ProjectMode, ProjectRecord, path_matches_any_code_scope_glob};
use af_desk_db::{DbError, DeskDb};
use af_skill_bundle::fs_no_follow::{DirEntryKind, PinnedDirHandle};
#[cfg(unix)]
use af_skill_bundle::fs_no_follow::{DirIdentity, dir_identity_for_existing_path};
use http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::artifact_security::{
    is_forbidden_secret_filename, is_nlink_single, is_single_safe_component,
};
use crate::cli_turn_types::{CliTurnError, ToolProfile};
use crate::providers::BotWriteMode;

pub const CODEBASE_GARDENER_SKILL_ID: &str = "codebase-gardener";
pub const CODEBASE_GARDENER_LEGACY_VERSION: &str = "1.0.0";
pub const CODEBASE_GARDENER_CURRENT_VERSION: &str = "3.0.0";

pub const GENERAL_PROJECT_SKIP_NOTICE: &str =
    "일반 프로젝트라 코드 점검은 건너뛰었어요. 기록과 문서는 점검할 수 있어요.";
pub const GIT_UNAVAILABLE_SKIP_NOTICE: &str = "Git 저장소를 확인할 수 없어 코드 점검은 건너뛰었어요. Git을 초기화하거나 저장소 폴더를 연결한 뒤 다시 시도해 주세요.";
pub const PROJECTLESS_SELECT_NOTICE: &str = "대상 코드 프로젝트를 먼저 골라 주세요.";
pub const MIXED_SCOPE_UNENFORCEABLE_CODE: &str = "mixed_scope_unenforceable";
pub const MIXED_SCOPE_TOO_LARGE_CODE: &str = "mixed_scope_too_large";
pub const GENERAL_PROJECT_SKILL_BLOCKED_CODE: &str = "general_project_skill_blocked";
pub const PROJECT_REQUIRED_CODE: &str = "project_required";
pub const GIT_UNAVAILABLE_CODE: &str = "git_unavailable";
pub const OUTSIDE_CODE_SCOPE_CODE: &str = "outside_code_scope";
pub const CONFLICTING_SKILL_PINS_CODE: &str = "conflicting_skill_pins";
pub const CONFLICTING_SKILL_PINS_MSG: &str =
    "Multiple conflicting versions of codebase-gardener are pinned or installed.";
pub const GENERAL_GUIDANCE_UNAVAILABLE_CODE: &str = "general_guidance_unavailable";
pub const MIXED_SCOPE_UNENFORCEABLE_MSG: &str =
    "Mixed project codeScopeGlobs is missing, invalid, or unenforceable for this skill release.";

pub const MAX_ISOLATED_CODE_SCOPE_FILES: usize = 2_000;
pub const MAX_ISOLATED_CODE_SCOPE_FILE_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_ISOLATED_CODE_SCOPE_TOTAL_BYTES: u64 = 32 * 1024 * 1024;
const MAX_ISOLATED_CODE_SCOPE_DIR_ENTRIES: usize = 10_000;
const MAX_ISOLATED_CODE_SCOPE_DEPTH: usize = 32;
const MAX_ISOLATED_CODE_SCOPE_VISITED_DIRS: usize = 5_000;
const ISOLATED_COPY_BUFFER_BYTES: usize = 64 * 1024;

const IGNORED_CODE_SCOPE_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    ".ssh",
    ".aws",
    ".gnupg",
    ".kube",
    ".docker",
    "node_modules",
    "target",
    ".next",
    "dist",
    "build",
    ".turbo",
    ".cache",
    ".venv",
    "venv",
    "__pycache__",
];

pub const GENERAL_DOC_REFERENCES: &[&str] = &[
    "references/general.md",
    "references/measurements.md",
    "references/refutation.md",
    "references/report-template.md",
];

pub const CODING_REFERENCES: &[&str] = &[
    "references/coding.md",
    "references/general.md",
    "references/theo-10.md",
    "references/measurements.md",
    "references/refutation.md",
    "references/report-template.md",
];

pub fn is_codebase_gardener_bot(slug: &str, origin_template_id: Option<&str>) -> bool {
    let template_match = origin_template_id
        .map(|s| s.trim().to_ascii_lowercase())
        .is_some_and(|tpl| matches!(tpl.as_str(), "codebase-gardener" | "codebase_gardener"));
    let normalized_slug = slug.trim().to_ascii_lowercase();
    template_match
        || normalized_slug == "codebase-gardener"
        || normalized_slug.starts_with("codebase-gardener-")
}

pub fn is_strict_codebase_gardener_bot(slug: &str, origin_template_id: Option<&str>) -> bool {
    let template = origin_template_id
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    if let Some(tpl) = template {
        return matches!(tpl.as_str(), "codebase-gardener" | "codebase_gardener");
    }
    matches!(
        slug.trim().to_ascii_lowercase().as_str(),
        "codebase-gardener" | "codebase_gardener"
    )
}

pub fn is_codebase_gardener_bot_value(bot: &Value) -> bool {
    let slug = bot.get("slug").and_then(Value::as_str).unwrap_or_default();
    let origin_template = bot
        .get("originTemplateId")
        .or_else(|| bot.get("origin_template_id"))
        .and_then(Value::as_str);
    is_codebase_gardener_bot(slug, origin_template)
}

pub fn is_strict_codebase_gardener_bot_value(bot: &Value) -> bool {
    let slug = bot.get("slug").and_then(Value::as_str).unwrap_or_default();
    let origin_template = bot
        .get("originTemplateId")
        .or_else(|| bot.get("origin_template_id"))
        .and_then(Value::as_str);
    is_strict_codebase_gardener_bot(slug, origin_template)
}

pub fn is_codebase_gardener_skill_id(skill_id: &str) -> bool {
    skill_id
        .trim()
        .eq_ignore_ascii_case(CODEBASE_GARDENER_SKILL_ID)
}

pub fn is_codebase_gardener_legacy_v1_version(version: &str) -> bool {
    version
        .trim()
        .eq_ignore_ascii_case(CODEBASE_GARDENER_LEGACY_VERSION)
}

pub fn is_codebase_gardener_skill_label(label: &str) -> bool {
    let normalized = label.trim().to_ascii_lowercase();
    normalized == CODEBASE_GARDENER_SKILL_ID
        || normalized
            .strip_prefix(CODEBASE_GARDENER_SKILL_ID)
            .is_some_and(|rest| rest.starts_with('@'))
}

pub fn is_codebase_gardener_legacy_v1_label(label: &str) -> bool {
    label.trim().eq_ignore_ascii_case("codebase-gardener@1.0.0")
}

pub struct IsolatedDocScratchDir {
    path: PathBuf,
}

impl IsolatedDocScratchDir {
    pub fn create() -> std::io::Result<Self> {
        let raw = std::env::temp_dir().join(format!("af-doc-scratch-{}", uuid::Uuid::new_v4()));
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&raw)?;
        let path = std::fs::canonicalize(&raw).unwrap_or(raw);
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for IsolatedDocScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[derive(Debug, Clone, Copy)]
struct IsolatedCodeScopeLimits {
    max_files: usize,
    max_file_bytes: u64,
    max_total_bytes: u64,
    max_dir_entries: usize,
    max_depth: usize,
    max_visited_dirs: usize,
}

impl IsolatedCodeScopeLimits {
    const fn default_limits() -> Self {
        Self {
            max_files: MAX_ISOLATED_CODE_SCOPE_FILES,
            max_file_bytes: MAX_ISOLATED_CODE_SCOPE_FILE_BYTES,
            max_total_bytes: MAX_ISOLATED_CODE_SCOPE_TOTAL_BYTES,
            max_dir_entries: MAX_ISOLATED_CODE_SCOPE_DIR_ENTRIES,
            max_depth: MAX_ISOLATED_CODE_SCOPE_DEPTH,
            max_visited_dirs: MAX_ISOLATED_CODE_SCOPE_VISITED_DIRS,
        }
    }
}

#[derive(Default)]
struct IsolatedCopyCounters {
    files_copied: usize,
    bytes_copied: u64,
    visited_dirs: usize,
}

struct IsolatedCopyContext<'a> {
    dest_root: &'a PinnedDirHandle,
    globs: &'a [String],
    limits: IsolatedCodeScopeLimits,
    counters: IsolatedCopyCounters,
}

pub struct IsolatedCodeScopeDir {
    path: PathBuf,
    #[cfg(unix)]
    identity: Option<DirIdentity>,
    _dir_handle: PinnedDirHandle,
    copied_files: usize,
    copied_bytes: u64,
}

impl IsolatedCodeScopeDir {
    pub fn materialize(project_root: &Path, raw_globs: &[String]) -> Result<Self, CliTurnError> {
        Self::materialize_with_parent_and_limits(
            project_root,
            &std::env::temp_dir(),
            raw_globs,
            IsolatedCodeScopeLimits::default_limits(),
        )
    }

    fn materialize_with_parent_and_limits(
        project_root: &Path,
        dest_parent: &Path,
        raw_globs: &[String],
        limits: IsolatedCodeScopeLimits,
    ) -> Result<Self, CliTurnError> {
        if raw_globs.is_empty() {
            return Err(CliTurnError::new(
                MIXED_SCOPE_UNENFORCEABLE_CODE,
                MIXED_SCOPE_UNENFORCEABLE_MSG,
            ));
        }
        let globs = af_desk_db::models::validate_code_scope_globs(raw_globs, Some(project_root))
            .map_err(|err| {
                CliTurnError::new(
                    MIXED_SCOPE_UNENFORCEABLE_CODE,
                    format!("{MIXED_SCOPE_UNENFORCEABLE_MSG} ({err})"),
                )
            })?;
        let (src_root, _resolved_src) =
            PinnedDirHandle::open_trusted_root(project_root).map_err(|err| {
                CliTurnError::new(
                    MIXED_SCOPE_UNENFORCEABLE_CODE,
                    format!("Project root cannot be opened safely for mixed code scope: {err}"),
                )
            })?;

        let (dest_parent_handle, resolved_parent) = PinnedDirHandle::open_trusted_root(dest_parent)
            .map_err(|err| {
                CliTurnError::new(
                    MIXED_SCOPE_UNENFORCEABLE_CODE,
                    format!(
                        "Isolated mixed code scope parent directory could not be pinned: {err}"
                    ),
                )
            })?;
        let child_name = format!("af-mixed-scope-{}", uuid::Uuid::new_v4());
        let dest_root = dest_parent_handle
            .create_or_open_child_dir_no_follow(&child_name)
            .map_err(|err| {
                CliTurnError::new(
                    MIXED_SCOPE_UNENFORCEABLE_CODE,
                    format!("Isolated mixed code scope directory could not be created: {err}"),
                )
            })?;
        #[cfg(unix)]
        let dest_identity = dest_root.identity().map_err(|err| {
            CliTurnError::new(
                MIXED_SCOPE_UNENFORCEABLE_CODE,
                format!("Isolated mixed code scope directory identity could not be read: {err}"),
            )
        })?;
        let resolved_dest = resolved_parent.join(&child_name);
        let mut guard = Self {
            path: resolved_dest,
            #[cfg(unix)]
            identity: Some(dest_identity),
            _dir_handle: dest_root,
            copied_files: 0,
            copied_bytes: 0,
        };
        guard.verify_live_identity()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let meta = std::fs::symlink_metadata(&guard.path).map_err(|err| {
                CliTurnError::new(
                    MIXED_SCOPE_UNENFORCEABLE_CODE,
                    format!(
                        "Isolated mixed code scope directory metadata could not be read: {err}"
                    ),
                )
            })?;
            if (meta.permissions().mode() & 0o077) != 0 {
                return Err(CliTurnError::new(
                    MIXED_SCOPE_UNENFORCEABLE_CODE,
                    "Isolated mixed code scope directory failed identity or mode verification",
                ));
            }
        }

        let counters = {
            let mut ctx = IsolatedCopyContext {
                dest_root: &guard._dir_handle,
                globs: &globs,
                limits,
                counters: IsolatedCopyCounters::default(),
            };
            let mut rel_segs = Vec::new();
            copy_code_scope_dir(&src_root, &mut rel_segs, 0, &mut ctx)?;
            ctx.counters
        };
        guard.copied_files = counters.files_copied;
        guard.copied_bytes = counters.bytes_copied;
        Ok(guard)
    }

    pub fn verify_live_identity(&self) -> Result<(), CliTurnError> {
        #[cfg(unix)]
        {
            let Some(expected) = self.identity else {
                return Err(CliTurnError::new(
                    MIXED_SCOPE_UNENFORCEABLE_CODE,
                    "Isolated mixed code scope directory identity is missing",
                ));
            };
            let meta = std::fs::symlink_metadata(&self.path).map_err(|err| {
                CliTurnError::new(
                    MIXED_SCOPE_UNENFORCEABLE_CODE,
                    format!(
                        "Isolated mixed code scope directory metadata could not be read: {err}"
                    ),
                )
            })?;
            if meta.file_type().is_symlink()
                || !meta.file_type().is_dir()
                || dir_identity_for_existing_path(&self.path) != Some(expected)
            {
                return Err(CliTurnError::new(
                    MIXED_SCOPE_UNENFORCEABLE_CODE,
                    "Isolated mixed code scope directory failed live identity verification",
                ));
            }
        }
        #[cfg(not(unix))]
        {
            let meta = std::fs::symlink_metadata(&self.path).map_err(|err| {
                CliTurnError::new(
                    MIXED_SCOPE_UNENFORCEABLE_CODE,
                    format!(
                        "Isolated mixed code scope directory metadata could not be read: {err}"
                    ),
                )
            })?;
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                return Err(CliTurnError::new(
                    MIXED_SCOPE_UNENFORCEABLE_CODE,
                    "Isolated mixed code scope directory failed live identity verification",
                ));
            }
        }
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn copied_files(&self) -> usize {
        self.copied_files
    }

    pub fn copied_bytes(&self) -> u64 {
        self.copied_bytes
    }
}

impl Drop for IsolatedCodeScopeDir {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            let Some(expected) = self.identity else {
                return;
            };
            let is_real_dir = std::fs::symlink_metadata(&self.path)
                .is_ok_and(|meta| !meta.file_type().is_symlink() && meta.file_type().is_dir());
            if !is_real_dir || dir_identity_for_existing_path(&self.path) != Some(expected) {
                return;
            }
        }
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn is_safe_isolated_entry_name(name: &str) -> bool {
    is_single_safe_component(name)
}

fn is_ignored_code_scope_dir(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    IGNORED_CODE_SCOPE_DIRS.contains(&lower.as_str())
}

fn is_secret_code_scope_filename(name: &str) -> bool {
    if is_forbidden_secret_filename(name) {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    lower.starts_with("id_rsa.")
        || lower.starts_with("id_ed25519.")
        || lower.starts_with("id_ecdsa.")
        || lower.starts_with("id_dsa.")
}

fn match_glob_segment(pattern: &[char], text: &[char]) -> bool {
    let mut pi = 0usize;
    let mut ti = 0usize;
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;
    while ti < text.len() {
        if pi < pattern.len() && pattern[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if pi < pattern.len() && (pattern[pi] == '?' || pattern[pi] == text[ti]) {
            pi += 1;
            ti += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < pattern.len() && pattern[pi] == '*' {
        pi += 1;
    }
    pi == pattern.len()
}

fn glob_can_match_descendant(pattern: &str, dir_segs: &[String]) -> bool {
    let pat_segs: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let m = pat_segs.len();
    let n = dir_segs.len();
    if m == 0 {
        return false;
    }
    let mut dp = vec![vec![false; n + 1]; m + 1];
    dp[0][0] = true;
    for i in 0..m {
        if pat_segs[i] == "**" {
            for j in 0..=n {
                if !dp[i][j] {
                    continue;
                }
                if j == n {
                    return true;
                }
                dp[i + 1][j] = true;
                dp[i][j + 1] = true;
            }
        } else {
            let pat_chars: Vec<char> = pat_segs[i].chars().collect();
            for j in 0..=n {
                if !dp[i][j] {
                    continue;
                }
                if j == n {
                    return true;
                }
                let text_chars: Vec<char> = dir_segs[j].chars().collect();
                if match_glob_segment(&pat_chars, &text_chars) {
                    dp[i + 1][j + 1] = true;
                }
            }
        }
    }
    false
}

fn glob_can_match_descendant_any(globs: &[String], dir_segs: &[String]) -> bool {
    globs
        .iter()
        .any(|glob| glob_can_match_descendant(glob, dir_segs))
}

fn ensure_dest_dir(
    dest_root: &PinnedDirHandle,
    rel_segs: &[String],
) -> Result<PinnedDirHandle, CliTurnError> {
    let mut current = dest_root.try_clone_cloexec().map_err(|err| {
        CliTurnError::new(
            MIXED_SCOPE_UNENFORCEABLE_CODE,
            format!("Failed to clone isolated root handle: {err}"),
        )
    })?;
    for seg in rel_segs {
        if !is_safe_isolated_entry_name(seg) {
            return Err(CliTurnError::new(
                MIXED_SCOPE_UNENFORCEABLE_CODE,
                format!("Unsafe directory segment rejected: {seg}"),
            ));
        }
        current = current
            .create_or_open_child_dir_no_follow(seg)
            .map_err(|err| {
                CliTurnError::new(
                    MIXED_SCOPE_UNENFORCEABLE_CODE,
                    format!("Failed to create isolated directory segment: {err}"),
                )
            })?;
    }
    Ok(current)
}

fn copy_single_pinned_file(
    src_dir: &PinnedDirHandle,
    dest_root: &PinnedDirHandle,
    dest_dir_cache: &mut Option<PinnedDirHandle>,
    rel_segs: &[String],
    entry_name: &str,
    ctx: &mut IsolatedCopyContext<'_>,
) -> Result<(), CliTurnError> {
    let (mut src_file, meta) = match src_dir.open_child_regular_file_no_follow(entry_name) {
        Ok(pair) => pair,
        Err(err) => {
            if matches!(
                err.code(),
                "symlink_rejected" | "non_regular_file" | "path_escape"
            ) {
                return Ok(());
            }
            return Err(CliTurnError::new(
                MIXED_SCOPE_UNENFORCEABLE_CODE,
                format!("Failed to open scoped source file: {err}"),
            ));
        }
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() || !is_nlink_single(&meta) {
        return Ok(());
    }
    if ctx.counters.files_copied >= ctx.limits.max_files {
        return Err(CliTurnError::new(
            MIXED_SCOPE_TOO_LARGE_CODE,
            format!(
                "Mixed code scope exceeds maximum file limit ({})",
                ctx.limits.max_files
            ),
        ));
    }
    if meta.len() > ctx.limits.max_file_bytes {
        return Err(CliTurnError::new(
            MIXED_SCOPE_TOO_LARGE_CODE,
            format!(
                "Mixed code scope file exceeds maximum size ({} bytes)",
                ctx.limits.max_file_bytes
            ),
        ));
    }
    if ctx.counters.bytes_copied.saturating_add(meta.len()) > ctx.limits.max_total_bytes {
        return Err(CliTurnError::new(
            MIXED_SCOPE_TOO_LARGE_CODE,
            format!(
                "Mixed code scope exceeds maximum total size ({} bytes)",
                ctx.limits.max_total_bytes
            ),
        ));
    }
    if dest_dir_cache.is_none() {
        *dest_dir_cache = Some(ensure_dest_dir(dest_root, rel_segs)?);
    }
    let dest_dir = dest_dir_cache.as_ref().expect("dest dir initialized");
    let mut dest_file = dest_dir
        .create_child_regular_file_new_no_follow(entry_name)
        .map_err(|err| {
            CliTurnError::new(
                MIXED_SCOPE_UNENFORCEABLE_CODE,
                format!("Failed to create isolated destination file: {err}"),
            )
        })?;
    let mut buf = [0u8; ISOLATED_COPY_BUFFER_BYTES];
    let mut file_bytes = 0u64;
    loop {
        let read_len = src_file.read(&mut buf).map_err(|err| {
            CliTurnError::new(
                MIXED_SCOPE_UNENFORCEABLE_CODE,
                format!("Failed to read scoped source file: {err}"),
            )
        })?;
        if read_len == 0 {
            break;
        }
        let chunk_len = read_len as u64;
        file_bytes = file_bytes.saturating_add(chunk_len);
        let next_total = ctx.counters.bytes_copied.saturating_add(chunk_len);
        if file_bytes > ctx.limits.max_file_bytes {
            return Err(CliTurnError::new(
                MIXED_SCOPE_TOO_LARGE_CODE,
                format!(
                    "Mixed code scope file exceeds maximum size ({} bytes)",
                    ctx.limits.max_file_bytes
                ),
            ));
        }
        if next_total > ctx.limits.max_total_bytes {
            return Err(CliTurnError::new(
                MIXED_SCOPE_TOO_LARGE_CODE,
                format!(
                    "Mixed code scope exceeds maximum total size ({} bytes)",
                    ctx.limits.max_total_bytes
                ),
            ));
        }
        dest_file.write_all(&buf[..read_len]).map_err(|err| {
            CliTurnError::new(
                MIXED_SCOPE_UNENFORCEABLE_CODE,
                format!("Failed to write isolated destination file: {err}"),
            )
        })?;
        ctx.counters.bytes_copied = next_total;
    }
    ctx.counters.files_copied += 1;
    Ok(())
}

fn copy_code_scope_dir(
    src_dir: &PinnedDirHandle,
    rel_segs: &mut Vec<String>,
    depth: usize,
    ctx: &mut IsolatedCopyContext<'_>,
) -> Result<(), CliTurnError> {
    if depth > ctx.limits.max_depth {
        return Err(CliTurnError::new(
            MIXED_SCOPE_TOO_LARGE_CODE,
            format!(
                "Mixed code scope exceeds maximum directory depth ({})",
                ctx.limits.max_depth
            ),
        ));
    }
    if ctx.counters.visited_dirs >= ctx.limits.max_visited_dirs {
        return Err(CliTurnError::new(
            MIXED_SCOPE_TOO_LARGE_CODE,
            format!(
                "Mixed code scope exceeds maximum visited directory limit ({})",
                ctx.limits.max_visited_dirs
            ),
        ));
    }
    ctx.counters.visited_dirs += 1;
    let (entries, truncated) = src_dir
        .read_dir_entries_no_follow(ctx.limits.max_dir_entries)
        .map_err(|err| {
            CliTurnError::new(
                MIXED_SCOPE_UNENFORCEABLE_CODE,
                format!("Failed to list scoped source directory: {err}"),
            )
        })?;
    if truncated {
        return Err(CliTurnError::new(
            MIXED_SCOPE_TOO_LARGE_CODE,
            format!(
                "Mixed code scope directory exceeds entry limit ({})",
                ctx.limits.max_dir_entries
            ),
        ));
    }
    let mut dest_dir_cache: Option<PinnedDirHandle> = None;
    for entry in entries {
        if !is_safe_isolated_entry_name(&entry.name) {
            continue;
        }
        match entry.kind {
            DirEntryKind::Symlink | DirEntryKind::Other => continue,
            DirEntryKind::Directory => {
                if is_ignored_code_scope_dir(&entry.name) {
                    continue;
                }
                rel_segs.push(entry.name.clone());
                let can_match = glob_can_match_descendant_any(ctx.globs, rel_segs);
                if can_match {
                    match src_dir.open_child_dir_no_follow(&entry.name) {
                        Ok(child_dir) => {
                            let res = copy_code_scope_dir(&child_dir, rel_segs, depth + 1, ctx);
                            rel_segs.pop();
                            res?;
                        }
                        Err(err) => {
                            rel_segs.pop();
                            if matches!(
                                err.code(),
                                "symlink_rejected" | "not_a_directory" | "path_escape"
                            ) {
                                continue;
                            }
                            return Err(CliTurnError::new(
                                MIXED_SCOPE_UNENFORCEABLE_CODE,
                                format!("Failed to enter scoped source directory: {err}"),
                            ));
                        }
                    }
                } else {
                    rel_segs.pop();
                }
            }
            DirEntryKind::RegularFile => {
                if is_secret_code_scope_filename(&entry.name) {
                    continue;
                }
                let rel_posix = if rel_segs.is_empty() {
                    entry.name.clone()
                } else {
                    format!("{}/{}", rel_segs.join("/"), entry.name)
                };
                if !path_matches_any_code_scope_glob(&rel_posix, ctx.globs) {
                    continue;
                }
                copy_single_pinned_file(
                    src_dir,
                    ctx.dest_root,
                    &mut dest_dir_cache,
                    rel_segs,
                    &entry.name,
                    ctx,
                )?;
            }
        }
    }
    Ok(())
}

pub fn is_git_dot_path(path: &Path) -> bool {
    path.components()
        .any(|c| matches!(c, Component::Normal(part) if part == ".git"))
}

pub fn filter_non_git_dirs(dirs: Vec<PathBuf>) -> Vec<PathBuf> {
    dirs.into_iter().filter(|d| !is_git_dot_path(d)).collect()
}

pub fn cap_to_readonly_explorer(profile: ToolProfile) -> ToolProfile {
    match profile {
        ToolProfile::ReadOnlyExplorer => ToolProfile::ReadOnlyExplorer,
        ToolProfile::NoTools | ToolProfile::WriteWorker => ToolProfile::NoTools,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImprovementScope {
    General,
    Mixed,
    Coding,
    Projectless,
}

impl ImprovementScope {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Mixed => "mixed",
            Self::Coding => "coding",
            Self::Projectless => "projectless",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImprovementPhase {
    Doc,
    Code,
    ProjectlessNotice,
}

impl ImprovementPhase {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Doc => "doc",
            Self::Code => "code",
            Self::ProjectlessNotice => "projectless_notice",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "doc" | "general" => Some(Self::Doc),
            "code" | "coding" => Some(Self::Code),
            _ => None,
        }
    }
}

pub fn parse_requested_improvement_phase(body: &Value) -> Option<ImprovementPhase> {
    body.get("improvementPhase")
        .and_then(Value::as_str)
        .and_then(ImprovementPhase::parse)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GardenerSkillFilter {
    pub allowed_refs: &'static [&'static str],
    pub allow_legacy_v1: bool,
    pub block_skill: bool,
}

impl GardenerSkillFilter {
    pub const fn block_all() -> Self {
        Self {
            allowed_refs: &[],
            allow_legacy_v1: false,
            block_skill: true,
        }
    }

    pub fn allows_ref(&self, rel: &str) -> bool {
        !self.block_skill && self.allowed_refs.contains(&rel)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImprovementPhasePlan {
    pub phase: ImprovementPhase,
    pub tool_profile: ToolProfile,
    pub write_mode: BotWriteMode,
    pub strip_ci_env: bool,
    pub allow_repo_instructions: bool,
    pub allow_external_mcp: bool,
    pub allow_legacy_v1_skill: bool,
    pub allow_git_paths: bool,
    pub allowed_references: &'static [&'static str],
    pub code_scope_globs: Vec<String>,
    pub skip_reason: Option<&'static str>,
}

impl ImprovementPhasePlan {
    pub fn skill_filter(&self) -> GardenerSkillFilter {
        match self.phase {
            ImprovementPhase::Doc => GardenerSkillFilter {
                allowed_refs: self.allowed_references,
                allow_legacy_v1: false,
                block_skill: false,
            },
            ImprovementPhase::ProjectlessNotice => GardenerSkillFilter::block_all(),
            ImprovementPhase::Code => GardenerSkillFilter {
                allowed_refs: self.allowed_references,
                allow_legacy_v1: self.allow_legacy_v1_skill,
                block_skill: false,
            },
        }
    }

    pub fn allows_readonly_mcp(&self) -> bool {
        self.tool_profile != ToolProfile::NoTools
    }

    pub fn requires_isolated_code_scope(&self) -> bool {
        self.phase == ImprovementPhase::Code && !self.code_scope_globs.is_empty()
    }

    pub fn is_path_in_code_scope(&self, rel: &str) -> bool {
        if self.phase != ImprovementPhase::Code {
            return false;
        }
        if self.code_scope_globs.is_empty() {
            return true;
        }
        path_matches_any_code_scope_glob(rel, &self.code_scope_globs)
    }

    pub fn check_path_in_code_scope(&self, rel: &str) -> Result<(), CliTurnError> {
        let normalized = rel.trim().replace('\\', "/");
        if normalized.is_empty()
            || normalized.starts_with('/')
            || normalized.split('/').any(|part| part == "..")
            || !self.is_path_in_code_scope(&normalized)
        {
            return Err(CliTurnError::new(
                OUTSIDE_CODE_SCOPE_CODE,
                format!("Path '{normalized}' is outside allowed codeScopeGlobs"),
            ));
        }
        Ok(())
    }

    pub fn filter_readable_dirs_for_project(
        &self,
        project_root: &Path,
        dirs: Vec<PathBuf>,
    ) -> Vec<PathBuf> {
        let raw_root = project_root;
        let canonical_root =
            std::fs::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
        dirs.into_iter()
            .filter(|dir| {
                if !self.allow_git_paths && is_git_dot_path(dir) {
                    return false;
                }
                let need_canonical = !self.allow_git_paths
                    || (self.phase == ImprovementPhase::Code && !self.code_scope_globs.is_empty());
                let resolved = need_canonical
                    .then(|| std::fs::canonicalize(dir).ok())
                    .flatten();
                if !self.allow_git_paths && resolved.as_deref().is_some_and(is_git_dot_path) {
                    return false;
                }
                if self.phase != ImprovementPhase::Code || self.code_scope_globs.is_empty() {
                    return true;
                }
                let resolved = resolved.unwrap_or_else(|| dir.clone());
                let rel = match resolved.strip_prefix(&canonical_root) {
                    Ok(rel) => rel,
                    Err(_) => {
                        if dir.starts_with(raw_root) {
                            return false;
                        }
                        return true;
                    }
                };
                if rel.as_os_str().is_empty() {
                    return false;
                }
                let rel_posix = rel.to_string_lossy().replace('\\', "/");
                self.is_path_in_code_scope(&rel_posix)
            })
            .collect()
    }

    pub fn filter_readable_dirs_for_isolated_scope(
        &self,
        project_root: &Path,
        isolated_root: &Path,
        dirs: Vec<PathBuf>,
    ) -> Vec<PathBuf> {
        let Ok(canonical_root) = std::fs::canonicalize(project_root) else {
            return Vec::new();
        };
        let Ok(canonical_isolated) = std::fs::canonicalize(isolated_root) else {
            return Vec::new();
        };
        dirs.into_iter()
            .filter(|dir| {
                if dir.components().any(|c| matches!(c, Component::ParentDir)) {
                    return false;
                }
                if !self.allow_git_paths && is_git_dot_path(dir) {
                    return false;
                }
                if dir.starts_with(project_root) || project_root.starts_with(dir) {
                    return false;
                }
                if std::fs::symlink_metadata(dir).is_ok_and(|m| m.file_type().is_symlink()) {
                    return false;
                }
                let Ok(res) = std::fs::canonicalize(dir) else {
                    return false;
                };
                if !self.allow_git_paths && is_git_dot_path(&res) {
                    return false;
                }
                if res.starts_with(&canonical_root) || canonical_root.starts_with(&res) {
                    return false;
                }
                if res != canonical_isolated && canonical_isolated.starts_with(&res) {
                    return false;
                }
                if let Ok(rel) = res.strip_prefix(&canonical_isolated) {
                    if rel.as_os_str().is_empty() {
                        return true;
                    }
                    let rel_posix = rel.to_string_lossy().replace('\\', "/");
                    return self.is_path_in_code_scope(&rel_posix);
                }
                true
            })
            .collect()
    }

    pub fn allows_reference(&self, rel: &str) -> bool {
        self.allowed_references.contains(&rel)
    }
}

pub fn should_attach_readonly_mcp(
    improvement_phase: Option<&ImprovementPhasePlan>,
    tool_profile: ToolProfile,
) -> bool {
    improvement_phase
        .is_none_or(|phase| phase.allows_readonly_mcp() && tool_profile != ToolProfile::NoTools)
}

pub fn check_material_rel_in_improvement_phase(
    phase: &ImprovementPhasePlan,
    rel_posix: &str,
) -> Result<(), CliTurnError> {
    if !phase.allow_git_paths && is_git_dot_path(Path::new(rel_posix)) {
        return Err(CliTurnError::new(
            OUTSIDE_CODE_SCOPE_CODE,
            "Git metadata paths are blocked in this improvement phase",
        ));
    }
    if phase.phase == ImprovementPhase::Code && !phase.code_scope_globs.is_empty() {
        return phase.check_path_in_code_scope(rel_posix);
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImprovementPlan {
    pub scope: ImprovementScope,
    pub project_id: Option<String>,
    pub project_mode: Option<ProjectMode>,
    pub is_legacy_v1_pin: bool,
    pub has_conflicting_skill_pins: bool,
    pub is_git_repo: bool,
    pub code_scope_globs: Vec<String>,
    pub phases: Vec<ImprovementPhasePlan>,
    pub notice: Option<&'static str>,
    pub skip_reason: Option<&'static str>,
}

pub struct ImprovementPlanInput<'a> {
    pub project: Option<&'a ProjectRecord>,
    pub base_tool_profile: ToolProfile,
    pub is_legacy_v1_pin: bool,
}

fn doc_phase_plan(skip_reason: Option<&'static str>) -> ImprovementPhasePlan {
    ImprovementPhasePlan {
        phase: ImprovementPhase::Doc,
        tool_profile: ToolProfile::NoTools,
        write_mode: BotWriteMode::ReadOnly,
        strip_ci_env: true,
        allow_repo_instructions: false,
        allow_external_mcp: false,
        allow_legacy_v1_skill: false,
        allow_git_paths: false,
        allowed_references: GENERAL_DOC_REFERENCES,
        code_scope_globs: Vec::new(),
        skip_reason,
    }
}

fn projectless_phase_plan() -> ImprovementPhasePlan {
    ImprovementPhasePlan {
        phase: ImprovementPhase::ProjectlessNotice,
        tool_profile: ToolProfile::NoTools,
        write_mode: BotWriteMode::ReadOnly,
        strip_ci_env: true,
        allow_repo_instructions: false,
        allow_external_mcp: false,
        allow_legacy_v1_skill: false,
        allow_git_paths: false,
        allowed_references: &[],
        code_scope_globs: Vec::new(),
        skip_reason: Some(PROJECT_REQUIRED_CODE),
    }
}

pub fn resolve_improvement_plan(input: ImprovementPlanInput<'_>) -> ImprovementPlan {
    let Some(project) = input.project else {
        return ImprovementPlan {
            scope: ImprovementScope::Projectless,
            project_id: None,
            project_mode: None,
            is_legacy_v1_pin: input.is_legacy_v1_pin,
            has_conflicting_skill_pins: false,
            is_git_repo: false,
            code_scope_globs: Vec::new(),
            phases: vec![projectless_phase_plan()],
            notice: Some(PROJECTLESS_SELECT_NOTICE),
            skip_reason: Some("projectless"),
        };
    };

    match project.project_mode {
        ProjectMode::General => ImprovementPlan {
            scope: ImprovementScope::General,
            project_id: Some(project.id.clone()),
            project_mode: Some(ProjectMode::General),
            is_legacy_v1_pin: input.is_legacy_v1_pin,
            has_conflicting_skill_pins: false,
            is_git_repo: project.is_git_repo,
            code_scope_globs: Vec::new(),
            phases: vec![doc_phase_plan(Some("general_project"))],
            notice: Some(GENERAL_PROJECT_SKIP_NOTICE),
            skip_reason: Some("general_project"),
        },
        ProjectMode::Mixed => {
            let mut phases = vec![doc_phase_plan(None)];
            let validated_globs = match project.code_scope_globs.as_deref() {
                Some(raw) if !raw.is_empty() => af_desk_db::models::validate_code_scope_globs(
                    raw,
                    Some(Path::new(&project.path)),
                )
                .ok(),
                _ => None,
            };
            let code_scope_globs = if input.is_legacy_v1_pin {
                Vec::new()
            } else {
                validated_globs.unwrap_or_default()
            };
            let skip_reason = if code_scope_globs.is_empty() {
                Some(MIXED_SCOPE_UNENFORCEABLE_CODE)
            } else {
                phases.push(ImprovementPhasePlan {
                    phase: ImprovementPhase::Code,
                    tool_profile: cap_to_readonly_explorer(input.base_tool_profile),
                    write_mode: BotWriteMode::ReadOnly,
                    strip_ci_env: true,
                    allow_repo_instructions: true,
                    allow_external_mcp: false,
                    allow_legacy_v1_skill: false,
                    allow_git_paths: false,
                    allowed_references: CODING_REFERENCES,
                    code_scope_globs: code_scope_globs.clone(),
                    skip_reason: None,
                });
                None
            };
            ImprovementPlan {
                scope: ImprovementScope::Mixed,
                project_id: Some(project.id.clone()),
                project_mode: Some(ProjectMode::Mixed),
                is_legacy_v1_pin: input.is_legacy_v1_pin,
                has_conflicting_skill_pins: false,
                is_git_repo: project.is_git_repo,
                code_scope_globs,
                phases,
                notice: None,
                skip_reason,
            }
        }
        ProjectMode::Coding => {
            if !project.is_git_repo {
                return ImprovementPlan {
                    scope: ImprovementScope::Coding,
                    project_id: Some(project.id.clone()),
                    project_mode: Some(ProjectMode::Coding),
                    is_legacy_v1_pin: input.is_legacy_v1_pin,
                    has_conflicting_skill_pins: false,
                    is_git_repo: false,
                    code_scope_globs: Vec::new(),
                    phases: vec![doc_phase_plan(Some(GIT_UNAVAILABLE_CODE))],
                    notice: Some(GIT_UNAVAILABLE_SKIP_NOTICE),
                    skip_reason: Some(GIT_UNAVAILABLE_CODE),
                };
            }
            ImprovementPlan {
                scope: ImprovementScope::Coding,
                project_id: Some(project.id.clone()),
                project_mode: Some(ProjectMode::Coding),
                is_legacy_v1_pin: input.is_legacy_v1_pin,
                has_conflicting_skill_pins: false,
                is_git_repo: true,
                code_scope_globs: Vec::new(),
                phases: vec![ImprovementPhasePlan {
                    phase: ImprovementPhase::Code,
                    tool_profile: cap_to_readonly_explorer(input.base_tool_profile),
                    write_mode: BotWriteMode::ReadOnly,
                    strip_ci_env: false,
                    allow_repo_instructions: true,
                    allow_external_mcp: true,
                    allow_legacy_v1_skill: input.is_legacy_v1_pin,
                    allow_git_paths: true,
                    allowed_references: CODING_REFERENCES,
                    code_scope_globs: Vec::new(),
                    skip_reason: None,
                }],
                notice: None,
                skip_reason: None,
            }
        }
    }
}

impl ImprovementPlan {
    pub fn doc_phase(&self) -> Option<&ImprovementPhasePlan> {
        self.phases
            .iter()
            .find(|p| p.phase == ImprovementPhase::Doc)
    }

    pub fn code_phase(&self) -> Option<&ImprovementPhasePlan> {
        self.phases
            .iter()
            .find(|p| p.phase == ImprovementPhase::Code)
    }

    pub fn allows_code_phase(&self) -> bool {
        self.code_phase().is_some()
    }

    pub fn active_phase(&self, requested: Option<ImprovementPhase>) -> &ImprovementPhasePlan {
        if requested == Some(ImprovementPhase::Code)
            && let Some(code) = self.code_phase()
        {
            return code;
        }
        if requested == Some(ImprovementPhase::Doc)
            && let Some(doc) = self.doc_phase()
        {
            return doc;
        }
        if self.scope == ImprovementScope::Coding
            && let Some(code) = self.code_phase()
        {
            return code;
        }
        if let Some(doc) = self.doc_phase() {
            return doc;
        }
        &self.phases[0]
    }

    pub fn blocked_error(
        &self,
        is_legacy_v1: bool,
        requested_phase: Option<ImprovementPhase>,
    ) -> Option<(StatusCode, &'static str, &'static str)> {
        if self.has_conflicting_skill_pins {
            return Some((
                StatusCode::CONFLICT,
                CONFLICTING_SKILL_PINS_CODE,
                CONFLICTING_SKILL_PINS_MSG,
            ));
        }
        match self.scope {
            ImprovementScope::Projectless => Some((
                StatusCode::CONFLICT,
                PROJECT_REQUIRED_CODE,
                PROJECTLESS_SELECT_NOTICE,
            )),
            ImprovementScope::General => {
                if is_legacy_v1 || requested_phase == Some(ImprovementPhase::Code) {
                    Some((
                        StatusCode::CONFLICT,
                        GENERAL_PROJECT_SKILL_BLOCKED_CODE,
                        GENERAL_PROJECT_SKIP_NOTICE,
                    ))
                } else {
                    None
                }
            }
            ImprovementScope::Mixed => {
                if !self.allows_code_phase()
                    && (is_legacy_v1 || requested_phase == Some(ImprovementPhase::Code))
                {
                    let code = self.skip_reason.unwrap_or(MIXED_SCOPE_UNENFORCEABLE_CODE);
                    let msg = if code == GIT_UNAVAILABLE_CODE {
                        GIT_UNAVAILABLE_SKIP_NOTICE
                    } else {
                        MIXED_SCOPE_UNENFORCEABLE_MSG
                    };
                    Some((StatusCode::FORBIDDEN, code, msg))
                } else {
                    None
                }
            }
            ImprovementScope::Coding => {
                if !self.is_git_repo
                    && (is_legacy_v1 || requested_phase == Some(ImprovementPhase::Code))
                {
                    Some((
                        StatusCode::CONFLICT,
                        GIT_UNAVAILABLE_CODE,
                        GIT_UNAVAILABLE_SKIP_NOTICE,
                    ))
                } else {
                    None
                }
            }
        }
    }

    pub fn render_phase_guidance(
        &self,
        phase: &ImprovementPhasePlan,
    ) -> Result<String, CliTurnError> {
        match phase.phase {
            ImprovementPhase::ProjectlessNotice => Ok(format!(
                "<improvement-scope scope=\"projectless\" phase=\"projectless_notice\" reason=\"projectless\">\n{PROJECTLESS_SELECT_NOTICE}\n</improvement-scope>"
            )),
            ImprovementPhase::Doc => {
                let mut header = format!(
                    "<improvement-scope scope=\"{}\" phase=\"doc\"",
                    self.scope.as_str()
                );
                if let Some(reason) = phase.skip_reason.or(self.skip_reason) {
                    header.push_str(&format!(" reason=\"{reason}\""));
                }
                header.push('>');
                let mut body = header;
                if let Some(notice) = self.notice {
                    body.push('\n');
                    body.push_str(notice);
                }
                body.push_str("\nDo not inspect .git, run builds/tests/git commands, use coding-only tools, or apply coding rules.");
                let general_md = load_general_guidance_markdown()?;
                body.push_str("\n\n<loaded-skill-reference name=\"codebase-gardener\" rel=\"references/general.md\">\n");
                body.push_str(general_md.trim());
                body.push_str("\n</loaded-skill-reference>");
                body.push_str("\n</improvement-scope>");
                Ok(body)
            }
            ImprovementPhase::Code => {
                if !phase.code_scope_globs.is_empty() {
                    let joined = phase.code_scope_globs.join(",");
                    Ok(format!(
                        "<improvement-scope scope=\"{}\" phase=\"code\" code_scope_globs=\"{joined}\">\nRestrict code inspection strictly to paths matching codeScopeGlobs: {joined}. Do not run repository-wide code checks outside these globs.\n</improvement-scope>",
                        self.scope.as_str()
                    ))
                } else {
                    Ok(format!(
                        "<improvement-scope scope=\"{}\" phase=\"code\">\n</improvement-scope>",
                        self.scope.as_str()
                    ))
                }
            }
        }
    }
}

pub fn load_general_guidance_markdown() -> Result<String, CliTurnError> {
    let release = af_skill_bundle::registry::find_reviewed_release(
        CODEBASE_GARDENER_SKILL_ID,
        CODEBASE_GARDENER_CURRENT_VERSION,
    )
    .map_err(|err| {
        CliTurnError::new(
            GENERAL_GUIDANCE_UNAVAILABLE_CODE,
            format!("Failed to load reviewed {CODEBASE_GARDENER_SKILL_ID}@{CODEBASE_GARDENER_CURRENT_VERSION} release: {err}"),
        )
    })?
    .ok_or_else(|| {
        CliTurnError::new(
            GENERAL_GUIDANCE_UNAVAILABLE_CODE,
            format!("Reviewed {CODEBASE_GARDENER_SKILL_ID}@{CODEBASE_GARDENER_CURRENT_VERSION} release is missing"),
        )
    })?;
    let (_, bytes) = release
        .files
        .iter()
        .find(|(path, _)| *path == "references/general.md")
        .ok_or_else(|| {
            CliTurnError::new(
                GENERAL_GUIDANCE_UNAVAILABLE_CODE,
                format!("Mandatory references/general.md is missing from {CODEBASE_GARDENER_SKILL_ID}@{CODEBASE_GARDENER_CURRENT_VERSION}"),
            )
        })?;
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|err| {
            CliTurnError::new(
                GENERAL_GUIDANCE_UNAVAILABLE_CODE,
                format!("Mandatory references/general.md is invalid UTF-8: {err}"),
            )
        })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ExplicitGardenerPinVersions {
    has_explicit_version: bool,
    saw_legacy_v1: bool,
    saw_unversioned_pin: bool,
    versions: std::collections::BTreeSet<String>,
}

fn evaluate_explicit_gardener_pins(pinned_skill_labels: &[String]) -> ExplicitGardenerPinVersions {
    let mut has_explicit_version = false;
    let mut saw_legacy_v1 = false;
    let mut saw_unversioned_pin = false;
    let mut versions = std::collections::BTreeSet::new();
    for label in pinned_skill_labels {
        if !is_codebase_gardener_skill_label(label) {
            continue;
        }
        match label.split_once('@') {
            Some((_, raw_ver)) => {
                let ver = raw_ver.trim();
                if ver.is_empty() {
                    saw_unversioned_pin = true;
                } else {
                    has_explicit_version = true;
                    let normalized = ver.to_ascii_lowercase();
                    if is_codebase_gardener_legacy_v1_version(&normalized) {
                        saw_legacy_v1 = true;
                    }
                    versions.insert(normalized);
                }
            }
            None => {
                saw_unversioned_pin = true;
            }
        }
    }
    ExplicitGardenerPinVersions {
        has_explicit_version,
        saw_legacy_v1,
        saw_unversioned_pin,
        versions,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct InstalledGardenerPinVersions {
    saw_legacy_v1: bool,
    versions: std::collections::BTreeSet<String>,
}

fn evaluate_installed_gardener_pins(bot_skills: &[Value]) -> InstalledGardenerPinVersions {
    let mut saw_legacy_v1 = false;
    let mut versions = std::collections::BTreeSet::new();
    for item in bot_skills {
        let Some(skill_id) = item.get("skillId").and_then(Value::as_str) else {
            continue;
        };
        if !is_codebase_gardener_skill_id(skill_id) {
            continue;
        }
        let ver = item
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if is_codebase_gardener_legacy_v1_version(&ver) {
            saw_legacy_v1 = true;
        }
        if !ver.is_empty() {
            versions.insert(ver);
        }
    }
    InstalledGardenerPinVersions {
        saw_legacy_v1,
        versions,
    }
}

pub(crate) fn is_project_git_repo_live(project: &ProjectRecord) -> bool {
    crate::features::af_cli::delegation::is_real_git_repo(Path::new(&project.path))
}

pub fn resolve_bot_improvement_plan(
    db: &DeskDb,
    bot: &Value,
    project_id: Option<&str>,
    pinned_skill_labels: &[String],
    requested_skill: Option<&str>,
    base_tool_profile: ToolProfile,
) -> Result<Option<ImprovementPlan>, DbError> {
    let bot_id = bot
        .get("botId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let explicitly_pinned_or_requested = pinned_skill_labels
        .iter()
        .any(|label| is_codebase_gardener_skill_label(label))
        || requested_skill.is_some_and(is_codebase_gardener_skill_label);
    let is_gardener = is_strict_codebase_gardener_bot_value(bot) || explicitly_pinned_or_requested;
    if !is_gardener {
        return Ok(None);
    }
    let bot_skills = if bot_id.is_empty() {
        Vec::new()
    } else {
        db.list_bot_skills(bot_id)?
    };
    let explicit = evaluate_explicit_gardener_pins(pinned_skill_labels);
    let installed = evaluate_installed_gardener_pins(&bot_skills);
    let (is_legacy_v1_pin, has_conflicting_skill_pins) = if explicit.has_explicit_version {
        let mut combined_versions = explicit.versions.clone();
        let mut saw_legacy_v1 = explicit.saw_legacy_v1;
        if explicit.saw_unversioned_pin {
            combined_versions.extend(installed.versions.iter().cloned());
            saw_legacy_v1 |= installed.saw_legacy_v1;
        }
        (saw_legacy_v1, combined_versions.len() > 1)
    } else {
        (installed.saw_legacy_v1, installed.versions.len() > 1)
    };
    let project = match project_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(pid) => match db.get_project(pid) {
            Ok(mut proj) => {
                if proj.project_mode != ProjectMode::General {
                    proj.is_git_repo = is_project_git_repo_live(&proj);
                }
                Some(proj)
            }
            Err(DbError::NotFound { .. }) => None,
            Err(err) => return Err(err),
        },
        None => None,
    };
    let mut plan = resolve_improvement_plan(ImprovementPlanInput {
        project: project.as_ref(),
        base_tool_profile,
        is_legacy_v1_pin,
    });
    plan.has_conflicting_skill_pins = has_conflicting_skill_pins;
    Ok(Some(plan))
}

pub fn improvement_blocked_db_error(
    status: StatusCode,
    code: &'static str,
    message: &'static str,
) -> DbError {
    if status == StatusCode::FORBIDDEN {
        DbError::Forbidden {
            code,
            message: message.to_string(),
        }
    } else {
        DbError::Conflict {
            code,
            message: message.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_project(
        id: &str,
        path: &Path,
        mode: ProjectMode,
        is_git_repo: bool,
        globs: Option<Vec<&str>>,
    ) -> ProjectRecord {
        ProjectRecord {
            id: id.to_string(),
            kind: "local".to_string(),
            name: id.to_string(),
            slug: id.to_string(),
            path: path.display().to_string(),
            is_git_repo,
            project_mode: mode,
            code_scope_globs: globs.map(|items| items.into_iter().map(str::to_string).collect()),
            default_branch: None,
            default_provider: None,
            default_model: None,
            default_effort: None,
            default_accounts: std::collections::BTreeMap::new(),
            autonomy: None,
            autonomy_mode: "ask".to_string(),
            vision_path: String::new(),
            factory_limits: None,
            kill_switch: false,
            timezone: None,
            agent_ci_env: true,
            no_comment_policy: false,
            execution: af_desk_db::models::ProjectExecution {
                backend: "local".to_string(),
            },
            pinned: false,
            sort_order: 0,
            github: None,
            remote_warning: None,
            created_at: "2026-12-29T00:00:00Z".to_string(),
            updated_at: "2026-12-29T00:00:00Z".to_string(),
            archived_at: None,
        }
    }

    #[test]
    fn general_plan_forces_no_tools_readonly_ci_strip_and_injects_general_md() {
        let dir = std::env::temp_dir().join(format!("af-imp-general-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let project = sample_project("p-gen", &dir, ProjectMode::General, true, None);
        let plan = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&project),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: false,
        });
        assert_eq!(plan.scope, ImprovementScope::General);
        assert!(plan.code_phase().is_none());
        let phase = plan.active_phase(Some(ImprovementPhase::Code));
        assert_eq!(phase.phase, ImprovementPhase::Doc);
        assert_eq!(phase.tool_profile, ToolProfile::NoTools);
        assert_eq!(phase.write_mode, BotWriteMode::ReadOnly);
        assert!(phase.strip_ci_env);
        assert!(!phase.allow_repo_instructions);
        assert!(!phase.allow_external_mcp);
        assert!(!phase.allow_git_paths);
        assert!(!phase.allow_legacy_v1_skill);
        assert!(!phase.allows_readonly_mcp());
        assert!(phase.allows_reference("references/general.md"));
        assert!(!phase.allows_reference("references/coding.md"));
        assert!(!phase.allows_reference("references/theo-10.md"));
        let guidance = plan.render_phase_guidance(phase).expect("guidance");
        assert!(guidance.contains(GENERAL_PROJECT_SKIP_NOTICE));
        assert!(guidance.contains("rel=\"references/general.md\""));
        assert!(!guidance.contains("references/coding.md"));
        assert!(!guidance.contains("references/theo-10.md"));
        let doc_filter = phase.skill_filter();
        assert!(!doc_filter.block_skill);
        assert!(!doc_filter.allow_legacy_v1);
        assert!(doc_filter.allows_ref("references/general.md"));
        assert!(doc_filter.allows_ref("references/report-template.md"));
        assert!(!doc_filter.allows_ref("references/coding.md"));
        assert!(!doc_filter.allows_ref("references/theo-10.md"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mixed_plan_allows_doc_and_isolated_code_phase_when_globs_valid() {
        let dir = std::env::temp_dir().join(format!("af-imp-mixed-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("src")).expect("src dir");
        let bounded = sample_project(
            "p-mix",
            &dir,
            ProjectMode::Mixed,
            true,
            Some(vec!["src/**"]),
        );
        let plan = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&bounded),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: false,
        });
        assert_eq!(plan.scope, ImprovementScope::Mixed);
        assert_eq!(plan.phases.len(), 2);
        let doc = plan.doc_phase().expect("doc phase");
        assert_eq!(doc.tool_profile, ToolProfile::NoTools);
        assert_eq!(doc.write_mode, BotWriteMode::ReadOnly);
        assert!(doc.strip_ci_env);
        assert!(!doc.allow_git_paths);
        assert!(!doc.allows_readonly_mcp());
        assert!(!doc.requires_isolated_code_scope());
        assert_eq!(plan.skip_reason, None);
        assert_eq!(plan.active_phase(None).phase, ImprovementPhase::Doc);
        assert!(
            plan.blocked_error(false, Some(ImprovementPhase::Code))
                .is_none()
        );

        let code = plan.code_phase().expect("mixed code phase");
        assert_eq!(
            plan.active_phase(Some(ImprovementPhase::Code)).phase,
            ImprovementPhase::Code
        );
        assert_eq!(code.tool_profile, ToolProfile::ReadOnlyExplorer);
        assert_eq!(code.write_mode, BotWriteMode::ReadOnly);
        assert!(code.strip_ci_env);
        assert!(code.allow_repo_instructions);
        assert!(!code.allow_external_mcp);
        assert!(!code.allow_git_paths);
        assert!(!code.allow_legacy_v1_skill);
        assert!(code.requires_isolated_code_scope());
        assert!(code.is_path_in_code_scope("src/main.rs"));
        assert!(!code.is_path_in_code_scope("docs/plan.md"));
        assert!(code.check_path_in_code_scope("src/main.rs").is_ok());
        assert_eq!(
            code.check_path_in_code_scope("docs/plan.md")
                .expect_err("out of scope rejected")
                .code,
            OUTSIDE_CODE_SCOPE_CODE
        );
        std::fs::create_dir_all(dir.join("docs")).expect("docs dir");
        let isolated_dir =
            std::env::temp_dir().join(format!("af-imp-iso-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(isolated_dir.join("src")).expect("iso src dir");
        let external_att =
            std::env::temp_dir().join(format!("af-imp-att-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&external_att).expect("external att dir");
        let missing_att =
            std::env::temp_dir().join(format!("af-imp-missing-{}", uuid::Uuid::new_v4()));
        let parent_dir = dir.parent().expect("project parent").to_path_buf();
        let traversal_dir = dir.join("src/..");
        let filtered_dirs = code.filter_readable_dirs_for_project(
            &dir,
            vec![
                dir.clone(),
                dir.join("src"),
                dir.join("docs"),
                external_att.clone(),
            ],
        );
        assert!(filtered_dirs.contains(&dir.join("src")));
        assert!(!filtered_dirs.contains(&dir));
        assert!(!filtered_dirs.contains(&dir.join("docs")));
        assert!(filtered_dirs.contains(&external_att));
        let isolated_parent = isolated_dir
            .parent()
            .expect("isolated parent")
            .to_path_buf();
        let iso_filtered_dirs = code.filter_readable_dirs_for_isolated_scope(
            &dir,
            &isolated_dir,
            vec![
                dir.clone(),
                parent_dir,
                isolated_parent,
                PathBuf::from("/"),
                traversal_dir,
                missing_att,
                dir.join("src"),
                dir.join("docs"),
                isolated_dir.join("src"),
                external_att.clone(),
            ],
        );
        assert_eq!(
            iso_filtered_dirs,
            vec![isolated_dir.join("src"), external_att.clone()]
        );
        let code_guidance = plan.render_phase_guidance(code).expect("code guidance");
        assert!(code_guidance.contains("code_scope_globs=\"src/**\""));

        #[cfg(unix)]
        {
            let outside_sym =
                std::env::temp_dir().join(format!("af-imp-sym-out-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&outside_sym).expect("outside sym dir");
            std::os::unix::fs::symlink(&outside_sym, dir.join("esc-link"))
                .expect("symlink escaping project root");
            let sym_project = sample_project(
                "p-mix-sym",
                &dir,
                ProjectMode::Mixed,
                true,
                Some(vec!["esc-link/**"]),
            );
            let sym_plan = resolve_improvement_plan(ImprovementPlanInput {
                project: Some(&sym_project),
                base_tool_profile: ToolProfile::ReadOnlyExplorer,
                is_legacy_v1_pin: false,
            });
            assert!(sym_plan.code_phase().is_none());
            assert_eq!(sym_plan.skip_reason, Some(MIXED_SCOPE_UNENFORCEABLE_CODE));
            let sym_err = sym_plan
                .blocked_error(false, Some(ImprovementPhase::Code))
                .expect("symlink prefix glob must stay blocked");
            assert_eq!(sym_err.0, StatusCode::FORBIDDEN);
            assert_eq!(sym_err.1, MIXED_SCOPE_UNENFORCEABLE_CODE);
            let _ = std::fs::remove_dir_all(&outside_sym);
        }

        for invalid in [None, Some(vec![]), Some(vec!["../escape/**"])] {
            let empty = sample_project("p-mix-empty", &dir, ProjectMode::Mixed, true, invalid);
            let blocked = resolve_improvement_plan(ImprovementPlanInput {
                project: Some(&empty),
                base_tool_profile: ToolProfile::ReadOnlyExplorer,
                is_legacy_v1_pin: false,
            });
            assert_eq!(blocked.scope, ImprovementScope::Mixed);
            assert!(blocked.code_phase().is_none());
            assert_eq!(blocked.skip_reason, Some(MIXED_SCOPE_UNENFORCEABLE_CODE));
            assert_eq!(
                blocked.active_phase(Some(ImprovementPhase::Code)).phase,
                ImprovementPhase::Doc
            );
            let blocked_err = blocked
                .blocked_error(false, Some(ImprovementPhase::Code))
                .expect("invalid mixed globs must stay blocked");
            assert_eq!(blocked_err.0, StatusCode::FORBIDDEN);
            assert_eq!(blocked_err.1, MIXED_SCOPE_UNENFORCEABLE_CODE);
        }

        let legacy_mixed = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&bounded),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: true,
        });
        assert!(legacy_mixed.code_phase().is_none());
        assert_eq!(
            legacy_mixed.skip_reason,
            Some(MIXED_SCOPE_UNENFORCEABLE_CODE)
        );
        let _ = std::fs::remove_dir_all(&external_att);
        let _ = std::fs::remove_dir_all(&isolated_dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn isolated_code_scope_dir_pins_copies_only_safe_matched_files_and_cleans_up() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let base = std::env::temp_dir().join(format!("af-imp-iso-test-{}", uuid::Uuid::new_v4()));
        let root = base.join("proj");
        let outside = base.join("outside");
        std::fs::create_dir_all(root.join("src/nested")).expect("src/nested");
        std::fs::create_dir_all(root.join("docs")).expect("docs");
        std::fs::create_dir_all(root.join(".git")).expect("git");
        std::fs::create_dir_all(root.join(".gnupg")).expect("gnupg");
        std::fs::create_dir_all(root.join(".kube")).expect("kube");
        std::fs::create_dir_all(root.join(".docker")).expect("docker");
        std::fs::create_dir_all(root.join("node_modules/pkg")).expect("node_modules");
        std::fs::create_dir_all(root.join("target/debug")).expect("target");
        std::fs::create_dir_all(root.join("src/build")).expect("src/build");
        std::fs::create_dir_all(root.join("src/dist")).expect("src/dist");
        std::fs::create_dir_all(root.join("src/.next")).expect("src/.next");
        std::fs::create_dir_all(&outside).expect("outside");

        std::fs::write(root.join("src/main.rs"), "fn main() {}\n").expect("main.rs");
        std::fs::write(root.join("src/nested/lib.rs"), "pub fn ok() {}\n").expect("lib.rs");
        std::fs::write(root.join("docs/notes.md"), "OUT_OF_SCOPE").expect("notes.md");
        std::fs::write(root.join(".git/config"), "GIT_SECRET").expect("git config");
        std::fs::write(root.join(".gnupg/secring.gpg"), "GPG_SECRET").expect("gnupg");
        std::fs::write(root.join(".kube/config"), "KUBE_SECRET").expect("kube");
        std::fs::write(root.join(".docker/config.json"), "DOCKER_SECRET").expect("docker");
        std::fs::write(root.join("node_modules/pkg/index.js"), "NM_SKIP").expect("nm");
        std::fs::write(root.join("target/debug/out"), "TGT_SKIP").expect("tgt");
        std::fs::write(root.join("src/build/gen.rs"), "BUILD_SKIP").expect("build");
        std::fs::write(root.join("src/dist/out.js"), "DIST_SKIP").expect("dist");
        std::fs::write(root.join("src/.next/chunk.js"), "NEXT_SKIP").expect("next");
        std::fs::write(root.join("src/.env"), "SECRET=1").expect(".env");
        std::fs::write(root.join("src/.env.local"), "SECRET=2").expect(".env.local");
        std::fs::write(root.join("src/server.pem"), "PEM_SECRET").expect("pem");
        std::fs::write(root.join("src/private.key"), "KEY_SECRET").expect("key");
        std::fs::write(root.join("src/id_rsa"), "RSA_SECRET").expect("id_rsa");
        std::fs::write(root.join("src/id_ed25519"), "ED_SECRET").expect("id_ed25519");
        std::fs::write(outside.join("secret.rs"), "OUTSIDE_LEAK").expect("outside secret");

        let hardlink_target = outside.join("hardlink_src.rs");
        std::fs::write(&hardlink_target, "HARDLINK_LEAK").expect("hardlink src");
        std::fs::hard_link(&hardlink_target, root.join("src/hardlink.rs")).expect("hard link");
        symlink(outside.join("secret.rs"), root.join("src/symlink.rs")).expect("file symlink");
        symlink(&outside, root.join("src/linked_dir")).expect("dir symlink");

        let backslash_name = "src\\..\\..\\escaped";
        std::fs::write(root.join(backslash_name), "ESCAPED_PAYLOAD").expect("backslash file");
        std::fs::write(root.join("src/bad\\..\\name.rs"), "ESCAPED_INNER")
            .expect("backslash inner");

        let globs = vec!["src/**".to_string()];
        let isolated = IsolatedCodeScopeDir::materialize(&root, &globs).expect("materialize");
        assert!(isolated.verify_live_identity().is_ok());
        let iso_path = isolated.path().to_path_buf();
        let mode = std::fs::metadata(&iso_path)
            .expect("iso meta")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700);
        assert_eq!(isolated.copied_files(), 2);
        assert!(iso_path.join("src/main.rs").is_file());
        assert!(iso_path.join("src/nested/lib.rs").is_file());
        assert!(!iso_path.join("docs/notes.md").exists());
        assert!(!iso_path.join(".git").exists());
        assert!(!iso_path.join("node_modules").exists());
        assert!(!iso_path.join("target").exists());
        assert!(!iso_path.join("src/build").exists());
        assert!(!iso_path.join("src/dist").exists());
        assert!(!iso_path.join("src/.next").exists());
        assert!(!iso_path.join("src/.env").exists());
        assert!(!iso_path.join("src/.env.local").exists());
        assert!(!iso_path.join("src/server.pem").exists());
        assert!(!iso_path.join("src/private.key").exists());
        assert!(!iso_path.join("src/id_rsa").exists());
        assert!(!iso_path.join("src/id_ed25519").exists());
        assert!(!iso_path.join("src/hardlink.rs").exists());
        assert!(!iso_path.join("src/symlink.rs").exists());
        assert!(!iso_path.join("src/linked_dir").exists());
        assert!(!iso_path.join(backslash_name).exists());
        assert!(!iso_path.join("src/bad\\..\\name.rs").exists());
        assert!(!iso_path.parent().expect("parent").join("escaped").exists());

        let wild_isolated =
            IsolatedCodeScopeDir::materialize(&root, &["**".to_string()]).expect("wild");
        let wild_path = wild_isolated.path().to_path_buf();
        assert!(!wild_path.join(backslash_name).exists());
        assert!(!wild_path.join(".git").exists());
        assert!(!wild_path.join(".gnupg").exists());
        assert!(!wild_path.join(".kube").exists());
        assert!(!wild_path.join(".docker").exists());
        assert!(!wild_path.join("node_modules").exists());
        assert!(!wild_path.join("target").exists());
        assert!(!wild_path.join("src/.env.local").exists());
        assert!(wild_path.join("docs/notes.md").is_file());
        assert!(!wild_path.parent().expect("parent").join("escaped").exists());
        drop(wild_isolated);
        assert!(!wild_path.exists());

        let escaped_glob =
            IsolatedCodeScopeDir::materialize(&root, &["src\\..\\..\\escaped".to_string()]);
        assert_eq!(
            escaped_glob.err().expect("traversal glob rejected").code,
            MIXED_SCOPE_UNENFORCEABLE_CODE
        );

        let empty_err = IsolatedCodeScopeDir::materialize(&root, &[]);
        assert_eq!(
            empty_err.err().expect("empty globs rejected").code,
            MIXED_SCOPE_UNENFORCEABLE_CODE
        );

        let symlink_prefix_err = IsolatedCodeScopeDir::materialize_with_parent_and_limits(
            &root,
            &base,
            &["src/linked_dir/**".to_string()],
            IsolatedCodeScopeLimits::default_limits(),
        );
        assert_eq!(
            symlink_prefix_err
                .err()
                .expect("symlink prefix glob rejected")
                .code,
            MIXED_SCOPE_UNENFORCEABLE_CODE
        );
        let leftover_after_sym: Vec<_> = std::fs::read_dir(&base)
            .expect("read base")
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("af-mixed-scope-"))
            .collect();
        assert!(
            leftover_after_sym.is_empty(),
            "unexpected leftover dirs: {leftover_after_sym:?}"
        );

        let swapped_guard = IsolatedCodeScopeDir::materialize(&root, &globs).expect("swapped");
        let swapped_path = swapped_guard.path().to_path_buf();
        let moved_orig = base.join("moved-orig");
        let decoy_dir = base.join("decoy-dir");
        std::fs::create_dir_all(&decoy_dir).expect("decoy dir");
        std::fs::write(decoy_dir.join("keep.txt"), "KEEP").expect("keep");
        std::fs::rename(&swapped_path, &moved_orig).expect("move orig");
        symlink(&decoy_dir, &swapped_path).expect("swap symlink");
        assert_eq!(
            swapped_guard
                .verify_live_identity()
                .err()
                .expect("swapped symlink must fail live identity verification")
                .code,
            MIXED_SCOPE_UNENFORCEABLE_CODE
        );
        drop(swapped_guard);
        assert!(decoy_dir.join("keep.txt").is_file());
        assert!(
            std::fs::symlink_metadata(&swapped_path)
                .expect("symlink remains")
                .file_type()
                .is_symlink()
        );
        let _ = std::fs::remove_file(&swapped_path);
        let _ = std::fs::remove_dir_all(&moved_orig);
        let _ = std::fs::remove_dir_all(&decoy_dir);

        let replaced_guard = IsolatedCodeScopeDir::materialize(&root, &globs).expect("replaced");
        let replaced_path = replaced_guard.path().to_path_buf();
        let moved_replaced_orig = base.join("moved-replaced-orig");
        std::fs::rename(&replaced_path, &moved_replaced_orig).expect("move replaced orig");
        std::fs::create_dir_all(&replaced_path).expect("new dir at path");
        std::fs::write(replaced_path.join("keep.txt"), "KEEP").expect("keep replaced");
        assert_eq!(
            replaced_guard
                .verify_live_identity()
                .err()
                .expect("replaced dir must fail live identity verification")
                .code,
            MIXED_SCOPE_UNENFORCEABLE_CODE
        );
        drop(replaced_guard);
        assert!(replaced_path.join("keep.txt").is_file());
        let _ = std::fs::remove_dir_all(&replaced_path);
        let _ = std::fs::remove_dir_all(&moved_replaced_orig);

        drop(isolated);
        assert!(!iso_path.exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn isolated_code_scope_dir_enforces_limits_and_cleans_up_on_error() {
        let base = std::env::temp_dir().join(format!("af-imp-iso-lim-{}", uuid::Uuid::new_v4()));
        let root = base.join("proj");
        let iso_parent = base.join("iso-parent");
        std::fs::create_dir_all(root.join("src")).expect("src");
        std::fs::create_dir_all(&iso_parent).expect("iso-parent");
        std::fs::write(root.join("src/a.rs"), "12345").expect("a.rs");
        std::fs::write(root.join("src/b.rs"), "67890").expect("b.rs");

        let assert_no_leftover_scope_dirs = || {
            let leftover: Vec<_> = std::fs::read_dir(&iso_parent)
                .expect("read iso_parent")
                .filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|name| name.starts_with("af-mixed-scope-"))
                .collect();
            assert!(
                leftover.is_empty(),
                "expected no leftover isolated scope dirs, found: {leftover:?}"
            );
        };

        let globs = vec!["src/**".to_string()];
        let file_cap_err = IsolatedCodeScopeDir::materialize_with_parent_and_limits(
            &root,
            &iso_parent,
            &globs,
            IsolatedCodeScopeLimits {
                max_files: 1,
                ..IsolatedCodeScopeLimits::default_limits()
            },
        )
        .err()
        .expect("max_files must fail");
        assert_eq!(file_cap_err.code, MIXED_SCOPE_TOO_LARGE_CODE);
        assert_no_leftover_scope_dirs();

        let single_byte_err = IsolatedCodeScopeDir::materialize_with_parent_and_limits(
            &root,
            &iso_parent,
            &globs,
            IsolatedCodeScopeLimits {
                max_file_bytes: 4,
                ..IsolatedCodeScopeLimits::default_limits()
            },
        )
        .err()
        .expect("max_file_bytes must fail");
        assert_eq!(single_byte_err.code, MIXED_SCOPE_TOO_LARGE_CODE);
        assert_no_leftover_scope_dirs();

        let total_byte_err = IsolatedCodeScopeDir::materialize_with_parent_and_limits(
            &root,
            &iso_parent,
            &globs,
            IsolatedCodeScopeLimits {
                max_total_bytes: 8,
                ..IsolatedCodeScopeLimits::default_limits()
            },
        )
        .err()
        .expect("max_total_bytes must fail");
        assert_eq!(total_byte_err.code, MIXED_SCOPE_TOO_LARGE_CODE);
        assert_no_leftover_scope_dirs();

        let dir_entry_err = IsolatedCodeScopeDir::materialize_with_parent_and_limits(
            &root,
            &iso_parent,
            &globs,
            IsolatedCodeScopeLimits {
                max_dir_entries: 1,
                ..IsolatedCodeScopeLimits::default_limits()
            },
        )
        .err()
        .expect("max_dir_entries truncation must fail");
        assert_eq!(dir_entry_err.code, MIXED_SCOPE_TOO_LARGE_CODE);
        assert_no_leftover_scope_dirs();

        assert!(glob_can_match_descendant("src/**", &["src".to_string()]));
        assert!(glob_can_match_descendant(
            "src/**/mod.rs",
            &["src".to_string(), "a".to_string()]
        ));
        assert!(glob_can_match_descendant("*/file.rs", &["src".to_string()]));
        assert!(glob_can_match_descendant(
            "*/file.rs",
            &["*dir".to_string()]
        ));
        assert!(glob_can_match_descendant(
            "*abc/file.rs",
            &["fooabc".to_string()]
        ));
        assert!(glob_can_match_descendant(
            "*abc/file.rs",
            &["*xabc".to_string()]
        ));
        assert!(!glob_can_match_descendant("src/**", &["docs".to_string()]));
        assert!(!glob_can_match_descendant(
            "src/*.rs",
            &["src".to_string(), "sub".to_string()]
        ));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn coding_and_legacy_v1_keep_compatibility_while_general_blocks_legacy_v1() {
        let dir = std::env::temp_dir().join(format!("af-imp-coding-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let coding = sample_project("p-code", &dir, ProjectMode::Coding, true, None);
        let legacy_coding = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&coding),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: true,
        });
        assert_eq!(legacy_coding.scope, ImprovementScope::Coding);
        let code = legacy_coding.code_phase().expect("code phase");
        assert!(!code.strip_ci_env);
        assert!(code.allow_legacy_v1_skill);
        assert!(code.allow_git_paths);
        assert_eq!(code.tool_profile, ToolProfile::ReadOnlyExplorer);
        assert!(code.allows_readonly_mcp());

        let coding_notools = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&coding),
            base_tool_profile: ToolProfile::NoTools,
            is_legacy_v1_pin: false,
        });
        assert!(
            !coding_notools
                .code_phase()
                .expect("code phase")
                .allows_readonly_mcp()
        );

        let coding_no_git = sample_project("p-code-nogit", &dir, ProjectMode::Coding, false, None);
        let skipped = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&coding_no_git),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: true,
        });
        assert!(skipped.code_phase().is_none());
        assert_eq!(skipped.skip_reason, Some(GIT_UNAVAILABLE_CODE));
        assert_eq!(skipped.notice, Some(GIT_UNAVAILABLE_SKIP_NOTICE));

        let general = sample_project("p-gen", &dir, ProjectMode::General, false, None);
        let legacy_general = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&general),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: true,
        });
        let doc = legacy_general.active_phase(Some(ImprovementPhase::Code));
        assert_eq!(doc.phase, ImprovementPhase::Doc);
        assert!(!doc.allow_legacy_v1_skill);
        assert_eq!(doc.tool_profile, ToolProfile::NoTools);
        assert!(doc.strip_ci_env);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn projectless_plan_returns_safe_notice_without_coding_tools() {
        let plan = resolve_improvement_plan(ImprovementPlanInput {
            project: None,
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: false,
        });
        assert_eq!(plan.scope, ImprovementScope::Projectless);
        assert!(plan.code_phase().is_none());
        assert_eq!(plan.notice, Some(PROJECTLESS_SELECT_NOTICE));
        let phase = plan.active_phase(Some(ImprovementPhase::Code));
        assert_eq!(phase.phase, ImprovementPhase::ProjectlessNotice);
        assert_eq!(phase.tool_profile, ToolProfile::NoTools);
        assert_eq!(phase.write_mode, BotWriteMode::ReadOnly);
        assert!(phase.strip_ci_env);
        assert!(!phase.allow_git_paths);
        assert!(!phase.allow_legacy_v1_skill);
        assert!(!phase.allows_readonly_mcp());
    }

    #[cfg(unix)]
    #[test]
    fn doc_phase_blocks_symlink_resolving_to_dot_git() {
        let dir = std::env::temp_dir().join(format!("af-imp-git-sym-{}", uuid::Uuid::new_v4()));
        let git_dir = dir.join(".git");
        let docs_dir = dir.join("docs");
        let link_path = dir.join("sneaky-link");
        std::fs::create_dir_all(&git_dir).expect("git dir");
        std::fs::create_dir_all(&docs_dir).expect("docs dir");
        std::os::unix::fs::symlink(&git_dir, &link_path).expect("symlink to .git");

        let doc_phase = doc_phase_plan(Some("general_project"));
        let filtered = doc_phase.filter_readable_dirs_for_project(
            &dir,
            vec![docs_dir.clone(), link_path.clone(), git_dir.clone()],
        );
        assert_eq!(filtered, vec![docs_dir]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn filter_non_git_dirs_drops_dot_git_entries() {
        let filtered = filter_non_git_dirs(vec![
            PathBuf::from("/tmp/proj/.git"),
            PathBuf::from("/tmp/proj/.git/objects"),
            PathBuf::from("/tmp/proj/docs"),
        ]);
        assert_eq!(filtered, vec![PathBuf::from("/tmp/proj/docs")]);
    }

    #[test]
    fn case_insensitive_and_strict_gardener_matching() {
        assert!(is_codebase_gardener_bot("CODEBASE-GARDENER-Weekly", None));
        assert!(is_codebase_gardener_bot(
            "custom-slug",
            Some("CODEBASE_GARDENER")
        ));
        assert!(is_strict_codebase_gardener_bot("Codebase_Gardener", None));
        assert!(is_strict_codebase_gardener_bot(
            "custom-name",
            Some("Codebase-Gardener")
        ));
        assert!(!is_strict_codebase_gardener_bot(
            "codebase-gardener-helper",
            None
        ));
        assert!(!is_strict_codebase_gardener_bot(
            "codebase-gardener",
            Some("writing-editor")
        ));
        assert!(is_codebase_gardener_skill_id("CODEBASE-GARDENER"));
        assert!(is_codebase_gardener_skill_label("Codebase-Gardener@2.0.0"));
        assert!(is_codebase_gardener_legacy_v1_label(
            "CODEBASE-GARDENER@1.0.0"
        ));
        assert!(!is_codebase_gardener_legacy_v1_label(
            "codebase-gardener@2.0.0"
        ));
    }

    #[test]
    fn multi_pin_version_evaluation_is_order_independent_and_fails_closed() {
        let v1_first = vec![
            "codebase-gardener@1.0.0".to_string(),
            "codebase-gardener@2.0.0".to_string(),
        ];
        let v2_first = vec![
            "CODEBASE-GARDENER@2.0.0".to_string(),
            "codebase-gardener@1.0.0".to_string(),
        ];
        let conflicting_non_v1 = vec![
            "codebase-gardener@2.0.0".to_string(),
            "codebase-gardener@2.1.0".to_string(),
        ];
        let dup_v2 = vec![
            "CODEBASE-GARDENER@2.0.0".to_string(),
            "codebase-gardener@2.0.0".to_string(),
        ];
        let r1 = evaluate_explicit_gardener_pins(&v1_first);
        let r2 = evaluate_explicit_gardener_pins(&v2_first);
        assert_eq!(r1, r2);
        assert!(r1.has_explicit_version);
        assert!(r1.saw_legacy_v1);
        assert!(r1.versions.len() > 1);
        let r_non_v1 = evaluate_explicit_gardener_pins(&conflicting_non_v1);
        assert!(!r_non_v1.saw_legacy_v1);
        assert!(r_non_v1.versions.len() > 1);
        assert_eq!(evaluate_explicit_gardener_pins(&dup_v2).versions.len(), 1);

        let installed_v2_v1 = vec![
            serde_json::json!({ "skillId": "codebase-gardener", "version": "2.0.0" }),
            serde_json::json!({ "skillId": "CODEBASE-GARDENER", "version": "1.0.0" }),
        ];
        let installed_v1_v2 = vec![
            serde_json::json!({ "skillId": "codebase-gardener", "version": "1.0.0" }),
            serde_json::json!({ "skillId": "codebase-gardener", "version": "2.0.0" }),
        ];
        let i1 = evaluate_installed_gardener_pins(&installed_v2_v1);
        let i2 = evaluate_installed_gardener_pins(&installed_v1_v2);
        assert!(i1.saw_legacy_v1);
        assert!(i1.versions.len() > 1);
        assert_eq!(i1, i2);
        let installed_v2_only =
            vec![serde_json::json!({ "skillId": "codebase-gardener", "version": "2.0.0" })];
        let i_v2 = evaluate_installed_gardener_pins(&installed_v2_only);
        assert!(!i_v2.saw_legacy_v1);
        assert_eq!(i_v2.versions.len(), 1);

        let dir = std::env::temp_dir().join(format!("af-imp-conflict-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let coding = sample_project("p-code", &dir, ProjectMode::Coding, true, None);
        let mut plan = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&coding),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: true,
        });
        assert!(
            plan.blocked_error(true, Some(ImprovementPhase::Code))
                .is_none()
        );
        plan.has_conflicting_skill_pins = true;
        let err = plan
            .blocked_error(true, Some(ImprovementPhase::Code))
            .expect("conflicting pins must fail closed in coding mode");
        assert_eq!(err.0, StatusCode::CONFLICT);
        assert_eq!(err.1, "conflicting_skill_pins");
        assert_eq!(err.1, CONFLICTING_SKILL_PINS_CODE);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn should_attach_readonly_mcp_blocks_notools_execution_even_for_readonly_code_phase() {
        let dir = std::env::temp_dir().join(format!("af-imp-ro-mcp-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let coding = sample_project("p-code", &dir, ProjectMode::Coding, true, None);
        let plan = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&coding),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: false,
        });
        let code_phase = plan.code_phase().expect("code phase");
        assert!(code_phase.allows_readonly_mcp());
        assert!(!should_attach_readonly_mcp(
            Some(code_phase),
            ToolProfile::NoTools
        ));
        assert!(should_attach_readonly_mcp(
            Some(code_phase),
            ToolProfile::ReadOnlyExplorer
        ));

        let notools_plan = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&coding),
            base_tool_profile: ToolProfile::NoTools,
            is_legacy_v1_pin: false,
        });
        let notools_code_phase = notools_plan.code_phase().expect("code phase");
        assert!(!notools_code_phase.allows_readonly_mcp());
        assert!(!should_attach_readonly_mcp(
            Some(notools_code_phase),
            ToolProfile::ReadOnlyExplorer
        ));

        let doc_phase = doc_phase_plan(Some("general_project"));
        assert!(!should_attach_readonly_mcp(
            Some(&doc_phase),
            ToolProfile::NoTools
        ));
        assert!(should_attach_readonly_mcp(None, ToolProfile::NoTools));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
