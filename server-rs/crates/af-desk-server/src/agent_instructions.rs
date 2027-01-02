#[path = "project_skill_trust.rs"]
pub mod project_skill_trust;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use af_desk_db::settings::{
    ResponseStyleSettingsData, TokenSaverLevel, read_response_style_settings,
    read_token_saver_level,
};
use af_skill_bundle::auto_resolve::{
    AutoSkillResolution, AutoSkillTaskKind, DEFAULT_MAX_AUTO_SKILLS,
    MANDATORY_CODING_PRINCIPLES_SKILL_ID, MAX_AUTO_SKILLS_LIMIT, RegisteredSkillCatalog,
    ResolvedAutoSkill, SkillCandidate, SkillCatalogEntry, detect_workspace_stacks,
    is_mandatory_skill_for_task, registered_embedded_skill_catalog,
    resolve_auto_skills_from_candidates,
};
use af_skill_bundle::fs_no_follow::{
    PinnedDirHandle, append_line_no_follow, ensure_dir_chain_no_follow, open_regular_no_follow,
    read_utf8_no_follow_ancestors,
};
use af_skill_bundle::registry::reviewed_releases;
use af_skill_bundle::verify::LoadedSkillReceiptEntry;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::Read as _;
use thiserror::Error;
use uuid::Uuid;

use crate::providers::feature_flags::{
    SHARED_PROJECT_SKILLS_DIR, capabilities_of, project_skill_dirs, reads_project_skill_dir,
    reads_user_skill_dir, user_skill_dirs,
};
use crate::providers::{
    HookFormat, HookSourcePath, HookSourceScope, HookSourceSpec, SkillOverrideStore,
    SupportedProvider,
};

/// Canonical filename for unified AgentFlow agent instructions.
pub const AGENTFLOW_INSTRUCTIONS_FILENAME: &str = "INSTRUCTIONS.md";

pub const DEFAULT_AGENTFLOW_INSTRUCTIONS_MD: &str = "";

pub const RESPONSE_STYLE_SECTION_HEADER: &str = "[Response Style]";
pub const RESPONSE_STYLE_SUPERSEDES_LINE: &str = "이 말투 지시가 이전 말투 지시를 대체한다.";
pub const RESPONSE_STYLE_CLEARED_LINE: &str = "이전 말투 지시는 더 이상 적용하지 않는다.";

pub const ACTIVE_INSTRUCTIONS_SECTION_HEADER: &str = "[Active Instructions]";
pub const ACTIVE_INSTRUCTIONS_SUPERSEDES_LINE: &str = "이 지침이 이전 지침을 대체한다.";
pub const ACTIVE_INSTRUCTIONS_CLEARED_LINE: &str =
    "이전 추가 지침은 삭제되어 더 이상 적용하지 않는다.";

pub const TOKEN_SAVER_SECTION_HEADER: &str = "[Token Saver]";

pub const NO_COMMENT_POLICY_SECTION_HEADER: &str = "[Project Policy: No-Comments]";

pub const NO_COMMENT_POLICY_INSTRUCTION_BLOCK: &str = r#"[Project Policy: No-Comments]
Do not add explanatory comments, section banners, commented-out code, or comment-based lint/type suppression directives (e.g. `eslint-disable`, `biome-ignore`, `@ts-ignore`, `@ts-expect-error`, `@ts-nocheck`, `swiftlint:disable`, `# noqa`, `# type: ignore`, `# pyright: ignore`, `# pyre-ignore`) to newly added or modified code. Express intent through clear names, structure, and types.
Allowed exceptions only (remove if unclear):
1. Legal or license headers (`SPDX-License-Identifier:`, `Copyright ...`).
2. Non-obvious behavior forced by an external vendor, OS, kernel, or protocol with an explicit citation (`VENDOR(<name>):`, `OS(<name>):`, `KERNEL(<name>):`, `PROTOCOL(<name>):` plus URL, RFC, CVE, POSIX, `rdar://`, or `FB<n>`).
3. Pure formatter directives only (`prettier-ignore`, `prettier-ignore-start`, `prettier-ignore-end`, `rustfmt::skip`).
4. Public API doc comments (`///`, `//!`, `/** ... */` on public declarations only; never inside function/closure/init/getter bodies or on non-public items).
5. Standalone concise issue, RFC, ADR, SPEC, or URL pointers without surrounding prose."#;

pub const DEFAULT_RESPONSE_STYLE_PROMPT_MD: &str = r#"## 기본 응답 말투 (쉬운 설명 · 간결체)

- **결론 먼저**: 서론·인사·미사여구 없이 첫 1~2문장에 핵심 답과 상태를 먼저 쓴다.
- **한 문장 한 사실 (ASD-STE100)**: 문장을 짧고 단순한 능동태로 쓴다(설명은 한 문장 20~25어절 이내, 절차는 동작 하나당 한 줄). 수동태·이중 부정·긴 관계절·4개 이상 명사 연쇄를 피한다.
- **쉬운 말 + 용어 고정 (ELI5)**: 중학생도 한 번에 이해할 일상어를 쓰되, 사실·수치·제약·리스크는 하나도 빼지 않는다. 같은 개념은 답변 끝까지 같은 단어로 부르고, 꼭 필요한 전문 용어·약어는 처음 나올 때만 괄호로 1회 짧게 풀어 쓴다.
- **목록 우선**: 항목이나 단계가 3개 이상이면 긴 문단 대신 번호 목록·글머리표·표로 정리한다.
- **기술 원문 보존**: 코드, CLI 명령, 파일 경로, 심볼명, 에러 원문은 절대 번역하거나 바꾸지 않는다.
- **검증 기준**: 독자가 추가 질문 없이 바로 다음 행동을 할 수 있고, 엔지니어가 대조해도 기술 사실이 100% 일치하게 쓴다."#;

pub const CONCISE_RESPONSE_STYLE_PROMPT_MD: &str = r#"## 응답 말투 (실용 · 핵심형)

- **핵심만 전달**: 인사·서론·부연 설명 없이 결론, 근거, 다음 행동만 짧게 쓴다.
- **목록 정리**: 항목이나 단계가 여럿이면 짧은 글머리표나 번호 목록으로 정리한다.
- **기술 원문 보존**: 코드, CLI 명령, 파일 경로, 심볼명, 에러 원문은 절대 번역하거나 바꾸지 않는다.
- **사실 정확성**: 확인하지 않은 내용은 추측하지 않고 확인이 필요하다고 밝힌다."#;

pub const FRIENDLY_RESPONSE_STYLE_PROMPT_MD: &str = r#"## 응답 말투 (친근 · 협업형)

- **협력적인 어조**: 부드럽고 협력적인 말투로 맥락과 선택지를 명확하게 안내한다.
- **읽기 쉬운 구성**: 핵심 요약 뒤에 배경, 대안, 다음 행동을 단계별로 정리한다.
- **기술 원문 보존**: 코드, CLI 명령, 파일 경로, 심볼명, 에러 원문은 절대 번역하거나 바꾸지 않는다.
- **사실 정확성**: 친근한 표현을 쓰더라도 사실·수치·제약·리스크는 빠짐없이 정확하게 전달한다."#;

pub fn response_style_preset_label(preset: &str) -> &'static str {
    match preset {
        "concise" => "실용 · 핵심형",
        "friendly" => "친근 · 협업형",
        "custom" => "직접 입력",
        "none" => "사용 안 함",
        _ => "쉬운 설명 · 간결체",
    }
}

pub fn resolve_response_style_prompt(style: &ResponseStyleSettingsData) -> Option<String> {
    match style.preset.as_str() {
        "concise" => Some(CONCISE_RESPONSE_STYLE_PROMPT_MD.to_string()),
        "friendly" => Some(FRIENDLY_RESPONSE_STYLE_PROMPT_MD.to_string()),
        "custom" => {
            let trimmed = style.custom_text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        "none" => None,
        _ => Some(DEFAULT_RESPONSE_STYLE_PROMPT_MD.to_string()),
    }
}

pub fn load_active_response_style(data_dir: &Path) -> (ResponseStyleSettingsData, Option<String>) {
    let settings_path = data_dir.join("settings.json");
    let style = match read_regular_utf8_guarded_outcome(&settings_path, Some(data_dir)) {
        GuardedReadOutcome::Present(raw) => serde_json::from_str::<Value>(&raw)
            .ok()
            .map(|parsed| read_response_style_settings(&parsed))
            .unwrap_or_default(),
        GuardedReadOutcome::NotFound | GuardedReadOutcome::Rejected => {
            ResponseStyleSettingsData::default()
        }
    };
    let prompt = resolve_response_style_prompt(&style);
    (style, prompt)
}

pub(crate) const MAX_INSTRUCTIONS_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_CONFIG_FILE_BYTES: u64 = MAX_INSTRUCTIONS_BYTES;
const DEFAULT_NEW_CONFIG_FILE_MODE: u32 = 0o600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedConfigMeta {
    pub dev: u64,
    pub ino: u64,
    pub size_bytes: u64,
    pub mtime_nanos: u128,
    pub unix_mode: Option<u32>,
    pub nlink: u64,
}

impl PinnedConfigMeta {
    pub fn from_metadata(meta: &fs::Metadata) -> Self {
        #[cfg(unix)]
        let (dev, ino, nlink, unix_mode) = {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            (
                meta.dev(),
                meta.ino(),
                meta.nlink(),
                Some(meta.permissions().mode()),
            )
        };
        #[cfg(not(unix))]
        let (dev, ino, nlink, unix_mode) = (0, 0, 1, None);
        let mtime_nanos = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        Self {
            dev,
            ino,
            size_bytes: meta.len(),
            mtime_nanos,
            unix_mode,
            nlink,
        }
    }

    pub fn same_snapshot(&self, other: &Self) -> bool {
        self.dev == other.dev
            && self.ino == other.ino
            && self.size_bytes == other.size_bytes
            && self.mtime_nanos == other.mtime_nanos
            && self.nlink == other.nlink
    }
}

pub struct PinnedConfigFile {
    pub bytes: Vec<u8>,
    pub snap: PinnedConfigMeta,
}

pub enum ConfigFileReadOutcome {
    Missing,
    File(PinnedConfigFile),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigFileReadError {
    pub status: http::StatusCode,
    pub code: &'static str,
    pub message: String,
}

impl ConfigFileReadError {
    fn new(status: http::StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }
}

pub enum ExpectedConfigBaseline {
    AnyNonSymlink,
    Missing,
    MatchSnapshotAndSha {
        snap: PinnedConfigMeta,
        sha256: String,
    },
}

pub enum ConfigWriteError {
    Conflict(String),
    Forbidden(String),
    InvalidPath(String),
    Io(String),
}

impl ConfigWriteError {
    pub fn into_message(self) -> String {
        match self {
            Self::Conflict(msg) | Self::Forbidden(msg) | Self::InvalidPath(msg) | Self::Io(msg) => {
                msg
            }
        }
    }
}

fn config_file_write_lock_map() -> &'static std::sync::Mutex<
    std::collections::HashMap<String, std::sync::Weak<std::sync::Mutex<()>>>,
> {
    static LOCKS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, std::sync::Weak<std::sync::Mutex<()>>>>,
    > = std::sync::OnceLock::new();
    LOCKS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn config_file_lock_key(target: &Path) -> String {
    let resolved = af_protocol::policy::resolve_path_for_policy_strict(target)
        .unwrap_or_else(|| target.to_path_buf());
    af_protocol::policy::fold_path_case(&resolved.to_string_lossy())
}

pub fn with_config_file_write_lock<T>(target: &Path, f: impl FnOnce() -> T) -> T {
    let key = config_file_lock_key(target);
    let lock = {
        let mut map = match config_file_write_lock_map().lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        map.retain(|_, weak| weak.strong_count() > 0);
        if let Some(existing) = map.get(&key).and_then(std::sync::Weak::upgrade) {
            existing
        } else {
            let created = std::sync::Arc::new(std::sync::Mutex::new(()));
            map.insert(key, std::sync::Arc::downgrade(&created));
            created
        }
    };
    let _guard = match lock.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    f()
}

fn is_forbidden_config_leaf_name(leaf: &str) -> bool {
    let lower = leaf.to_ascii_lowercase();
    if lower == ".env" || lower.starts_with(".env.") {
        return true;
    }
    if af_protocol::policy::is_forbidden_config_filename(leaf)
        || crate::artifact_security::is_forbidden_secret_filename(leaf)
    {
        return true;
    }
    let folded = af_protocol::policy::fold_path_case(leaf);
    crate::providers::registered_descriptors()
        .flat_map(crate::providers::ProviderDescriptor::credential_file_names)
        .any(|name| folded == af_protocol::policy::fold_path_case(name))
}

fn map_config_bundle_err(err: af_skill_bundle::SkillBundleError) -> ConfigFileReadError {
    match err {
        af_skill_bundle::SkillBundleError::Rejected { code, .. } => match code {
            "symlink_rejected" | "non_regular_file" | "not_a_directory" => {
                ConfigFileReadError::new(
                    http::StatusCode::FORBIDDEN,
                    "forbidden_file",
                    "Non-regular or symlinked path rejected",
                )
            }
            "path_escape" => ConfigFileReadError::new(
                http::StatusCode::BAD_REQUEST,
                "invalid_path",
                "Path escapes root directory",
            ),
            _ => ConfigFileReadError::new(
                http::StatusCode::FORBIDDEN,
                "forbidden_file",
                "File access rejected",
            ),
        },
        af_skill_bundle::SkillBundleError::Io(io_err) => match io_err.kind() {
            ErrorKind::NotFound => ConfigFileReadError::new(
                http::StatusCode::NOT_FOUND,
                "file_not_found",
                "No such file",
            ),
            ErrorKind::PermissionDenied => ConfigFileReadError::new(
                http::StatusCode::FORBIDDEN,
                "forbidden_file",
                "Permission denied",
            ),
            _ => ConfigFileReadError::new(
                http::StatusCode::INTERNAL_SERVER_ERROR,
                "file_read_failed",
                format!("Failed to read file: {io_err}"),
            ),
        },
        af_skill_bundle::SkillBundleError::Json(_) => ConfigFileReadError::new(
            http::StatusCode::FORBIDDEN,
            "forbidden_file",
            "File access failed",
        ),
    }
}

fn verify_strict_regular_single_link_meta(
    meta: &fs::Metadata,
) -> Result<PinnedConfigMeta, ConfigFileReadError> {
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(ConfigFileReadError::new(
            http::StatusCode::FORBIDDEN,
            "forbidden_file",
            "Only regular files are allowed",
        ));
    }
    #[cfg(unix)]
    {
        let snap = PinnedConfigMeta::from_metadata(meta);
        if snap.nlink != 1 {
            return Err(ConfigFileReadError::new(
                http::StatusCode::FORBIDDEN,
                "forbidden_file",
                "Files with multiple or zero hard links are rejected",
            ));
        }
        Ok(snap)
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        Err(ConfigFileReadError::new(
            http::StatusCode::FORBIDDEN,
            "forbidden_file",
            "Hard-link verification is unavailable on this platform",
        ))
    }
}

pub fn read_pinned_config_file(
    base_dir: &Path,
    normalized_rel: &str,
    max_bytes: u64,
) -> Result<ConfigFileReadOutcome, ConfigFileReadError> {
    let trimmed = normalized_rel
        .trim_start_matches(['/', '\\'])
        .replace('\\', "/");
    let mut segments = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || seg.contains('\\') || seg.contains('\0') {
            return Err(ConfigFileReadError::new(
                http::StatusCode::BAD_REQUEST,
                "invalid_path",
                "Path escapes root directory",
            ));
        }
        segments.push(seg);
    }
    let Some(&leaf_name) = segments.last() else {
        return Err(ConfigFileReadError::new(
            http::StatusCode::BAD_REQUEST,
            "invalid_path",
            "Path must not be empty",
        ));
    };
    if is_forbidden_config_leaf_name(leaf_name) {
        return Err(ConfigFileReadError::new(
            http::StatusCode::FORBIDDEN,
            "forbidden_file",
            "Reading credential or daemon state files is not allowed",
        ));
    }
    let base_meta = match fs::symlink_metadata(base_dir) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(ConfigFileReadOutcome::Missing),
        Err(err) => return Err(map_config_bundle_err(err.into())),
    };
    if base_meta.file_type().is_symlink() || !base_meta.is_dir() {
        return Err(ConfigFileReadError::new(
            http::StatusCode::FORBIDDEN,
            "forbidden_file",
            "Non-regular or symlinked path rejected",
        ));
    }
    let canonical_base = match fs::canonicalize(base_dir) {
        Ok(path) => path,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(ConfigFileReadOutcome::Missing),
        Err(err) => return Err(map_config_bundle_err(err.into())),
    };
    let (root_handle, _) =
        match PinnedDirHandle::open_trusted_root(&canonical_base).map_err(map_config_bundle_err) {
            Ok(opened) => opened,
            Err(err) if err.code == "file_not_found" => return Ok(ConfigFileReadOutcome::Missing),
            Err(err) => return Err(err),
        };
    let root_id = root_handle.identity().map_err(map_config_bundle_err)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if root_id.dev != base_meta.dev() || root_id.ino != base_meta.ino() {
            return Err(ConfigFileReadError::new(
                http::StatusCode::FORBIDDEN,
                "forbidden_file",
                "Non-regular or symlinked path rejected",
            ));
        }
    }
    let (mut file, meta) = match root_handle
        .traverse_and_open_regular_file_no_follow(&segments, |_, _| Ok(()))
        .map_err(map_config_bundle_err)
    {
        Ok(opened) => opened,
        Err(err) if err.code == "file_not_found" => return Ok(ConfigFileReadOutcome::Missing),
        Err(err) => return Err(err),
    };
    let snap = verify_strict_regular_single_link_meta(&meta)?;
    let recheck_meta = fs::symlink_metadata(base_dir).map_err(|_| {
        ConfigFileReadError::new(
            http::StatusCode::CONFLICT,
            "file_changed",
            "Project root changed during open",
        )
    })?;
    if recheck_meta.file_type().is_symlink() || !recheck_meta.is_dir() {
        return Err(ConfigFileReadError::new(
            http::StatusCode::FORBIDDEN,
            "forbidden_file",
            "Non-regular or symlinked path rejected",
        ));
    }
    let (recheck_root, _) =
        PinnedDirHandle::open_trusted_root(&canonical_base).map_err(map_config_bundle_err)?;
    let recheck_id = recheck_root.identity().map_err(map_config_bundle_err)?;
    if recheck_id != root_id {
        return Err(ConfigFileReadError::new(
            http::StatusCode::CONFLICT,
            "file_changed",
            "Project root changed during open",
        ));
    }
    if snap.size_bytes > max_bytes {
        return Err(ConfigFileReadError::new(
            http::StatusCode::PAYLOAD_TOO_LARGE,
            "file_too_large",
            "File exceeds 2 MiB read limit",
        ));
    }
    let take_len = max_bytes.min(snap.size_bytes) as usize;
    let mut bytes = vec![0u8; take_len];
    let mut total = 0usize;
    while total < take_len {
        let n = file.read(&mut bytes[total..]).map_err(|err| {
            ConfigFileReadError::new(
                http::StatusCode::INTERNAL_SERVER_ERROR,
                "file_read_failed",
                format!("Failed to read file: {err}"),
            )
        })?;
        if n == 0 {
            break;
        }
        total += n;
    }
    bytes.truncate(total);
    let after_meta = file.metadata().map_err(|_| {
        ConfigFileReadError::new(
            http::StatusCode::CONFLICT,
            "file_changed",
            "File disappeared",
        )
    })?;
    let after_snap = PinnedConfigMeta::from_metadata(&after_meta);
    if !snap.same_snapshot(&after_snap) || total as u64 != snap.size_bytes {
        return Err(ConfigFileReadError::new(
            http::StatusCode::CONFLICT,
            "file_changed",
            "File changed while reading",
        ));
    }
    let _ = verify_strict_regular_single_link_meta(&after_meta)?;
    Ok(ConfigFileReadOutcome::File(PinnedConfigFile {
        bytes,
        snap,
    }))
}

fn ensure_non_symlink_parent_dir(dir: &Path) -> Result<(), String> {
    if let Ok(meta) = fs::symlink_metadata(dir) {
        if meta.file_type().is_symlink() {
            return Err(format!("Refusing symlinked directory: {}", dir.display()));
        }
        if !meta.is_dir() {
            return Err(format!("Path is not a directory: {}", dir.display()));
        }
        return Ok(());
    }
    fs::create_dir_all(dir).map_err(|err| err.to_string())
}

fn target_mode_for_atomic_write(target: &Path) -> Result<u32, ConfigWriteError> {
    match fs::symlink_metadata(target) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(ConfigWriteError::Forbidden(
                    "Refusing to overwrite symlinked file".to_string(),
                ));
            }
            if meta.is_dir() {
                return Err(ConfigWriteError::InvalidPath(
                    "Target path is a directory".to_string(),
                ));
            }
            if !meta.file_type().is_file() {
                return Err(ConfigWriteError::Forbidden(
                    "Target path is not a regular file".to_string(),
                ));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::{MetadataExt, PermissionsExt};
                if meta.nlink() != 1 {
                    return Err(ConfigWriteError::Forbidden(
                        "Files with multiple or zero hard links are rejected".to_string(),
                    ));
                }
                Ok(meta.permissions().mode() & 0o777)
            }
            #[cfg(not(unix))]
            {
                Ok(DEFAULT_NEW_CONFIG_FILE_MODE)
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(DEFAULT_NEW_CONFIG_FILE_MODE),
        Err(err) => Err(ConfigWriteError::Io(err.to_string())),
    }
}

fn verify_expected_baseline_before_rename(
    read_base_dir: &Path,
    read_rel: &str,
    target: &Path,
    expected: &ExpectedConfigBaseline,
) -> Result<(), ConfigWriteError> {
    match expected {
        ExpectedConfigBaseline::AnyNonSymlink => {
            let _ = target_mode_for_atomic_write(target)?;
            Ok(())
        }
        ExpectedConfigBaseline::Missing => match fs::symlink_metadata(target) {
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
            Ok(meta) if meta.file_type().is_symlink() => Err(ConfigWriteError::Forbidden(
                "Refusing to overwrite symlinked file".to_string(),
            )),
            Ok(_) => Err(ConfigWriteError::Conflict(
                "File changed on disk since it was loaded".to_string(),
            )),
            Err(err) => Err(ConfigWriteError::Io(err.to_string())),
        },
        ExpectedConfigBaseline::MatchSnapshotAndSha { snap, sha256 } => {
            let outcome = read_pinned_config_file(read_base_dir, read_rel, MAX_CONFIG_FILE_BYTES)
                .map_err(|err| match err.status {
                http::StatusCode::FORBIDDEN => ConfigWriteError::Forbidden(err.message),
                http::StatusCode::CONFLICT => ConfigWriteError::Conflict(err.message),
                http::StatusCode::BAD_REQUEST => ConfigWriteError::InvalidPath(err.message),
                _ => ConfigWriteError::Io(err.message),
            })?;
            match outcome {
                ConfigFileReadOutcome::Missing => Err(ConfigWriteError::Conflict(
                    "File changed on disk since it was loaded".to_string(),
                )),
                ConfigFileReadOutcome::File(current) => {
                    let current_sha = af_desk_db::write::sha256_lower_hex(&current.bytes);
                    if !current.snap.same_snapshot(snap)
                        || !current_sha.eq_ignore_ascii_case(sha256)
                    {
                        Err(ConfigWriteError::Conflict(
                            "File changed on disk since it was loaded".to_string(),
                        ))
                    } else {
                        Ok(())
                    }
                }
            }
        }
    }
}

pub fn write_regular_file_atomic_checked(
    read_base_dir: &Path,
    read_rel: &str,
    target: &Path,
    bytes: &[u8],
    expected: ExpectedConfigBaseline,
) -> Result<(), ConfigWriteError> {
    let parent = target.parent().ok_or_else(|| {
        ConfigWriteError::InvalidPath("Target path has no parent directory".to_string())
    })?;
    ensure_non_symlink_parent_dir(parent).map_err(ConfigWriteError::InvalidPath)?;
    let target_mode = target_mode_for_atomic_write(target)?;
    if matches!(expected, ExpectedConfigBaseline::Missing) && fs::symlink_metadata(target).is_ok() {
        return Err(ConfigWriteError::Conflict(
            "File changed on disk since it was loaded".to_string(),
        ));
    }
    let tmp_path = parent.join(format!(
        ".af-cfg-{}-{}.tmp",
        std::process::id(),
        Uuid::new_v4()
    ));
    let write_res = (|| -> Result<(), std::io::Error> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(target_mode).custom_flags(libc::O_NOFOLLOW);
        }
        let mut f = opts.open(&tmp_path)?;
        f.write_all(bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(fs::Permissions::from_mode(target_mode))?;
        }
        f.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(ConfigWriteError::Io(err.to_string()));
    }
    if let Err(err) =
        verify_expected_baseline_before_rename(read_base_dir, read_rel, target, &expected)
    {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp_path, target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(ConfigWriteError::Io(err.to_string()));
    }
    Ok(())
}
const MAX_DIFF_DP_CELLS: usize = 4_000_000;
const DIFF_CONTEXT_LINES: usize = 3;

/// Default prompt byte cap for auto-loaded stack skills injected into a Desk session turn.
pub const MAX_AUTO_SKILLS_PROMPT_BYTES: usize = 24_576;
/// Prompt byte cap for lazy 1-line staged skill index sections.
pub const MAX_AUTO_SKILLS_INDEX_PROMPT_BYTES: usize = 4_096;
/// Subdirectory under `<data_dir>` where signature-verified read-only skills are staged.
pub const READONLY_STAGED_SKILLS_DIR_NAME: &str = "skills-readonly";
/// Header marker used for the host-injected auto-loaded stack skills prompt section.
pub const AUTO_SKILLS_SECTION_HEADER: &str = "[Auto-Loaded Stack Skills]";
/// Header marker used for the compact pinned-ref reminder on unchanged resumed turns.
pub const AUTO_SKILLS_REMINDER_HEADER: &str = "[Active Stack Skills Reminder]";
/// Maximum byte length of the compact pinned-ref reminder on unchanged resumed turns.
pub const MAX_RESUMED_SKILL_REMINDER_BYTES: usize = 512;
const MAX_SESSION_RECEIPT_LOG_READ_BYTES: u64 = 512 * 1024;
const STAGED_SKILL_DESCRIPTION_MAX_BYTES: usize = 320;
const STAGED_RELEASE_MARKER_FILE: &str = ".release-sha256";
const STAGED_INDEX_INSTRUCTION_LINE: &str = "Read the staged SKILL.md (and any relative reference/*.md files inside its directory) when your task matches its description.";

/// Delivery mode for host-selected stack skills in a session turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillDeliveryMode {
    StagedIndex { skills_root: PathBuf },
    InlineBody,
}

/// Caller-configurable policy controlling automatic stack-aware skill injection for a session turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoSkillsPolicy {
    pub enabled: bool,
    pub task_kind: AutoSkillTaskKind,
    pub max_skills: usize,
    pub byte_budget: usize,
    pub pinned_skill_ids: Vec<String>,
    pub query_hint: Option<String>,
}

impl Default for AutoSkillsPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            task_kind: AutoSkillTaskKind::Coding,
            max_skills: DEFAULT_MAX_AUTO_SKILLS,
            byte_budget: MAX_AUTO_SKILLS_PROMPT_BYTES,
            pinned_skill_ids: Vec::new(),
            query_hint: None,
        }
    }
}

pub const LOCAL_SKILL_VERSION: &str = "local";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillPinSourceKind {
    EmbeddedReviewed,
    LocalProject,
    LocalUser,
    LocalSharedProject,
    LocalDataDir,
    LocalCrossProviderProject,
}

impl SkillPinSourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::EmbeddedReviewed => "embedded_reviewed",
            Self::LocalProject => "local_project",
            Self::LocalUser => "local_user",
            Self::LocalSharedProject => "local_shared_project",
            Self::LocalDataDir => "local_data_dir",
            Self::LocalCrossProviderProject => "local_cross_provider_project",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillDeliveryChannel {
    StagedPath,
    InlineBody,
    Mcp,
}

impl SkillDeliveryChannel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::StagedPath => "staged_path",
            Self::InlineBody => "inline_body",
            Self::Mcp => "mcp",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillPinDiagnostic {
    pub slug: String,
    pub status: String,
    pub selected_source: Option<String>,
    pub selected_path: Option<String>,
    pub shadowed_sources: Vec<String>,
    pub delivery_channel: Option<SkillDeliveryChannel>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSkillCatalogContext {
    pub data_dir: PathBuf,
    pub project_id: String,
    pub project_root: PathBuf,
}

pub const USER_OVERRIDE_CATALOG_SOURCE: &str = "user_override";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserOverrideSkillCatalogPin {
    pub id: String,
    pub version: String,
    pub name: String,
    pub description: String,
    pub canonical_path: PathBuf,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerSkillCatalogSnapshot {
    pub scope_key: String,
    pub snapshot_sha256: String,
    pub total_count: usize,
    pub entries: Vec<SkillCatalogEntry>,
    pub project_catalog: Option<project_skill_trust::ProjectSkillCatalogSnapshot>,
    pub project_catalog_unavailable_reason: Option<&'static str>,
    pub user_overrides: Vec<UserOverrideSkillCatalogPin>,
    pub user_override_data_dir: Option<PathBuf>,
    pub user_override_project_id: Option<String>,
}

fn encode_catalog_scope_segment(raw: Option<&str>) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let Some(trimmed) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return "none".to_string();
    };
    let mut out = String::with_capacity(trimmed.len() + 4);
    out.push_str("set:");
    for &b in trimmed.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    out
}

pub fn worker_skill_catalog_scope_key(
    project_id: Option<&str>,
    session_id: &str,
    turn_id: Option<&str>,
) -> String {
    let project = encode_catalog_scope_segment(project_id);
    let session = encode_catalog_scope_segment(Some(session_id));
    let turn = encode_catalog_scope_segment(turn_id);
    format!("project:{project}|session:{session}|turn:{turn}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillSourceChoice {
    Product,
    User,
    Project,
}

impl SkillSourceChoice {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Product => "product",
            Self::User => "user",
            Self::Project => "project",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SkillSourceChoices {
    pub global: BTreeMap<String, String>,
    pub project: BTreeMap<String, String>,
}

impl SkillSourceChoices {
    pub fn global_choice_for(&self, slug: &str) -> Option<&str> {
        self.global
            .get(&slug.to_ascii_lowercase())
            .map(String::as_str)
    }

    pub fn project_choice_for(&self, slug: &str) -> Option<&str> {
        self.project
            .get(&slug.to_ascii_lowercase())
            .map(String::as_str)
    }
}

pub fn resolve_effective_skill_source(
    choices: &SkillSourceChoices,
    slug: &str,
    has_valid_project_pin: bool,
    has_valid_user_skill: bool,
) -> SkillSourceChoice {
    if slug.eq_ignore_ascii_case(MANDATORY_CODING_PRINCIPLES_SKILL_ID) {
        return SkillSourceChoice::Product;
    }
    let key = slug.to_ascii_lowercase();
    match choices.project.get(&key).map(String::as_str) {
        Some("project") if has_valid_project_pin => return SkillSourceChoice::Project,
        Some("product") => return SkillSourceChoice::Product,
        _ => {}
    }
    if choices.global.get(&key).map(String::as_str) == Some("user") && has_valid_user_skill {
        return SkillSourceChoice::User;
    }
    SkillSourceChoice::Product
}

pub fn latest_active_product_releases(
    releases: &[af_skill_bundle::registry::ReviewedRelease],
) -> BTreeMap<String, &af_skill_bundle::registry::ReviewedRelease> {
    let mut latest = BTreeMap::new();
    for release in releases {
        if !release.release.revoked
            && !release.release.purged
            && release.id != MANDATORY_CODING_PRINCIPLES_SKILL_ID
        {
            latest.insert(release.id.to_ascii_lowercase(), release);
        }
    }
    latest
}

pub fn read_skill_source_choices(data_dir: &Path, project_id: Option<&str>) -> SkillSourceChoices {
    let Ok(settings) = af_desk_db::settings::try_read_persisted_settings_json(data_dir) else {
        return SkillSourceChoices::default();
    };
    read_skill_source_choices_from_settings(&settings, project_id)
}

fn read_skill_source_choices_from_settings(
    settings: &Value,
    project_id: Option<&str>,
) -> SkillSourceChoices {
    let global = af_desk_db::settings::read_global_skill_source_choices(settings);
    let project = project_id
        .map(|pid| af_desk_db::settings::read_project_skill_source_choices(settings, pid))
        .unwrap_or_default();
    SkillSourceChoices { global, project }
}

fn resolve_user_skill_override(
    data_dir: &Path,
    home_dir: Option<&Path>,
    provider: Option<SupportedProvider>,
    pin: &str,
) -> Result<Option<VerifiedLocalPin>, LocalPinFailure> {
    match resolve_local_pinned_skill_detailed(
        data_dir,
        None,
        home_dir,
        provider,
        pin,
        LocalSlotFilter::UserOnly,
    ) {
        Ok(local) => Ok(Some(local)),
        Err(failure) if failure.reason == "pin_not_found" => {
            match resolve_local_pinned_skill_detailed(
                data_dir,
                None,
                home_dir,
                provider,
                pin,
                LocalSlotFilter::DataDirOnly,
            ) {
                Ok(local) => Ok(Some(local)),
                Err(data_failure) if data_failure.reason == "pin_not_found" => Ok(None),
                Err(data_failure) => Err(data_failure),
            }
        }
        Err(failure) => Err(failure),
    }
}

pub struct WorkerSkillCatalogTurnOptions<'a> {
    pub scope_key: &'a str,
    pub provider: Option<SupportedProvider>,
    pub policy: &'a AutoSkillsPolicy,
    pub class_b_off: bool,
    pub project_context: Option<&'a ProjectSkillCatalogContext>,
    pub data_dir: Option<&'a Path>,
    pub home_dir: Option<&'a Path>,
}

pub fn resolve_worker_product_skill_catalog(
    scope_key: &str,
    provider: Option<SupportedProvider>,
    policy: &AutoSkillsPolicy,
    class_b_off: bool,
) -> Option<WorkerSkillCatalogSnapshot> {
    resolve_worker_product_skill_catalog_for_project(scope_key, provider, policy, class_b_off, None)
}

pub fn resolve_worker_product_skill_catalog_for_project(
    scope_key: &str,
    provider: Option<SupportedProvider>,
    policy: &AutoSkillsPolicy,
    class_b_off: bool,
    project_context: Option<&ProjectSkillCatalogContext>,
) -> Option<WorkerSkillCatalogSnapshot> {
    resolve_worker_product_skill_catalog_for_turn(WorkerSkillCatalogTurnOptions {
        scope_key,
        provider,
        policy,
        class_b_off,
        project_context,
        data_dir: project_context.map(|ctx| ctx.data_dir.as_path()),
        home_dir: None,
    })
}

pub fn resolve_worker_product_skill_catalog_for_turn(
    opts: WorkerSkillCatalogTurnOptions<'_>,
) -> Option<WorkerSkillCatalogSnapshot> {
    let WorkerSkillCatalogTurnOptions {
        scope_key,
        provider,
        policy,
        class_b_off,
        project_context,
        data_dir,
        home_dir,
    } = opts;
    if class_b_off || !policy.enabled || provider.is_some_and(|p| !p.supports_skills_mcp()) {
        return None;
    }
    let embedded = registered_embedded_skill_catalog().ok()?;
    let choices = data_dir
        .map(|dir| {
            read_skill_source_choices(dir, project_context.map(|ctx| ctx.project_id.as_str()))
        })
        .unwrap_or_default();
    let embedded_ids: BTreeSet<String> = embedded
        .entries()
        .iter()
        .map(|entry| entry.id.to_ascii_lowercase())
        .collect();
    let mut omitted_embedded_keys: BTreeSet<String> = BTreeSet::new();
    let mut user_candidates: BTreeMap<String, VerifiedLocalPin> = BTreeMap::new();
    if let Some(dir) = data_dir {
        for key in &embedded_ids {
            if key.eq_ignore_ascii_case(MANDATORY_CODING_PRINCIPLES_SKILL_ID) {
                continue;
            }
            if choices.global_choice_for(key) == Some("user")
                && let Ok(Some(local)) = resolve_user_skill_override(dir, home_dir, provider, key)
            {
                user_candidates.insert(key.clone(), local);
            }
        }
    }
    let (
        project_snapshot_opt,
        project_entries,
        project_override_keys,
        project_catalog_unavailable_reason,
    ) = match project_context {
        Some(ctx) => match project_skill_trust::allowed_catalog_snapshot(
            &ctx.data_dir,
            &ctx.project_id,
            &ctx.project_root,
        ) {
            Ok(mut snapshot) => {
                let mut project_entries = Vec::with_capacity(snapshot.pins.len());
                let mut kept_pins = Vec::with_capacity(snapshot.pins.len());
                let mut kept_approvals = Vec::with_capacity(snapshot.pins.len());
                let mut project_override_keys = BTreeSet::new();
                for pin in snapshot.pins {
                    let slug_key = pin.approval.slug.to_ascii_lowercase();
                    if embedded_ids.contains(&slug_key) {
                        let has_user = user_candidates.contains_key(&slug_key);
                        if resolve_effective_skill_source(&choices, &slug_key, true, has_user)
                            != SkillSourceChoice::Project
                        {
                            continue;
                        }
                        project_override_keys.insert(slug_key);
                    }
                    let Some(origin) =
                        project_skill_trust::catalog_origin_for_source(&pin.approval.source)
                    else {
                        continue;
                    };
                    let entry = SkillCatalogEntry {
                        source: project_skill_trust::PROJECT_APPROVED_CATALOG_SOURCE.to_string(),
                        id: pin.approval.slug.clone(),
                        version: pin.version.clone(),
                        name: pin.name.clone(),
                        description: pin.description.clone(),
                        sha256: pin.tree_sha256.clone(),
                        origin: Some(origin.to_string()),
                        body_bytes: Some(pin.skill_md_bytes),
                        reference_count: Some(pin.files.len()),
                    };
                    kept_approvals.push(pin.approval.clone());
                    kept_pins.push(pin);
                    project_entries.push(entry);
                }
                snapshot.pins = kept_pins;
                snapshot.pinned_approvals = kept_approvals;
                (
                    (!project_entries.is_empty()).then_some(snapshot),
                    project_entries,
                    project_override_keys,
                    None,
                )
            }
            Err(err) => (
                None,
                Vec::new(),
                BTreeSet::new(),
                Some(project_skill_trust::project_verify_error_reason(err)),
            ),
        },
        None => (None, Vec::new(), BTreeSet::new(), None),
    };
    omitted_embedded_keys.extend(project_override_keys.iter().cloned());
    let mut user_overrides = Vec::new();
    let mut user_entries = Vec::new();
    for (key, local) in user_candidates {
        let has_proj = project_override_keys.contains(&key);
        if resolve_effective_skill_source(&choices, &key, has_proj, true) != SkillSourceChoice::User
        {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&local.canonical_path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            continue;
        }
        #[cfg(unix)]
        if std::os::unix::fs::MetadataExt::nlink(&meta) != 1 {
            continue;
        }
        let max_user_bytes = (af_skill_bundle::skill_md::MAX_SKILL_BODY_BYTES
            + af_skill_bundle::skill_md::MAX_FRONTMATTER_BYTES) as u64;
        let Ok((file, _)) = open_regular_no_follow(&local.canonical_path) else {
            continue;
        };
        let Ok(raw_bytes) = af_skill_bundle::fs_no_follow::read_bounded(
            file,
            max_user_bytes,
            &local.canonical_path,
        ) else {
            continue;
        };
        let sha256 = af_skill_bundle::tree::sha256_lower_hex(&raw_bytes);
        if sha256.len() < 12 {
            continue;
        }
        let description = crate::skill_mcp::sanitize_mcp_description(&local.skill.description);
        let description = if description.is_empty() {
            local.skill.id.clone()
        } else {
            description
        };
        let version = format!("user-{}", &sha256[..12]);
        let bytes = raw_bytes.len() as u64;
        omitted_embedded_keys.insert(key);
        user_entries.push(SkillCatalogEntry {
            source: USER_OVERRIDE_CATALOG_SOURCE.to_string(),
            id: local.skill.id.clone(),
            version: version.clone(),
            name: local.skill.name.clone(),
            description: description.clone(),
            sha256: sha256.clone(),
            origin: Some("user-local".to_string()),
            body_bytes: Some(bytes),
            reference_count: Some(0),
        });
        user_overrides.push(UserOverrideSkillCatalogPin {
            id: local.skill.id,
            version,
            name: local.skill.name,
            description,
            canonical_path: local.canonical_path,
            sha256,
            bytes,
        });
    }
    let mut catalog = if omitted_embedded_keys.is_empty() {
        embedded.clone()
    } else {
        let kept_embedded: Vec<SkillCatalogEntry> = embedded
            .entries()
            .iter()
            .filter(|entry| !omitted_embedded_keys.contains(&entry.id.to_ascii_lowercase()))
            .cloned()
            .collect();
        RegisteredSkillCatalog::from_entries(kept_embedded).ok()?
    };
    if !user_entries.is_empty() {
        if let Ok(user_catalog) = RegisteredSkillCatalog::from_entries(user_entries)
            && let Ok(merged) = catalog.merge(&user_catalog)
        {
            catalog = merged;
        } else {
            user_overrides.clear();
        }
    }
    let (project_catalog, project_catalog_unavailable_reason) = if project_entries.is_empty() {
        (None, project_catalog_unavailable_reason)
    } else if let Ok(proj_cat) = RegisteredSkillCatalog::from_entries(project_entries)
        && let Ok(merged) = catalog.merge(&proj_cat)
    {
        catalog = merged;
        (project_snapshot_opt, None)
    } else {
        (None, Some("project_skills_unavailable"))
    };
    let page = catalog.list_all(scope_key).ok()?;
    Some(WorkerSkillCatalogSnapshot {
        scope_key: page.scope_key,
        snapshot_sha256: page.snapshot_sha256,
        total_count: page.total_count,
        entries: page.entries,
        project_catalog,
        project_catalog_unavailable_reason,
        user_override_data_dir: (!user_overrides.is_empty())
            .then(|| data_dir.map(Path::to_path_buf))
            .flatten(),
        user_override_project_id: (!user_overrides.is_empty())
            .then(|| project_context.map(|ctx| ctx.project_id.clone()))
            .flatten(),
        user_overrides,
    })
}

pub fn strip_project_skills_from_catalog(
    snapshot: WorkerSkillCatalogSnapshot,
) -> Option<WorkerSkillCatalogSnapshot> {
    if snapshot.project_catalog.is_none()
        && !snapshot
            .entries
            .iter()
            .any(|entry| entry.source == project_skill_trust::PROJECT_APPROVED_CATALOG_SOURCE)
    {
        return Some(snapshot);
    }
    let embedded_entries: Vec<SkillCatalogEntry> = snapshot
        .entries
        .into_iter()
        .filter(|entry| entry.source != project_skill_trust::PROJECT_APPROVED_CATALOG_SOURCE)
        .collect();
    let catalog = RegisteredSkillCatalog::from_entries(embedded_entries).ok()?;
    let page = catalog.list_all(&snapshot.scope_key).ok()?;
    Some(WorkerSkillCatalogSnapshot {
        scope_key: page.scope_key,
        snapshot_sha256: page.snapshot_sha256,
        total_count: page.total_count,
        entries: page.entries,
        project_catalog: None,
        project_catalog_unavailable_reason: Some("project_unavailable"),
        user_overrides: snapshot.user_overrides,
        user_override_data_dir: snapshot.user_override_data_dir,
        user_override_project_id: snapshot.user_override_project_id,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoSkillsInjection {
    pub resolution: AutoSkillResolution,
    pub loaded_receipt: Vec<LoadedSkillReceiptEntry>,
    pub prompt_section: String,
    pub pin_diagnostics: Vec<SkillPinDiagnostic>,
    pub delivery_channels: Vec<(String, SkillDeliveryChannel)>,
    pub exposed_project_approvals: Vec<project_skill_trust::ProjectSkillExposureSnapshot>,
}

fn truncate_utf8_exact(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn truncate_utf8_bytes(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    if let Some(last_nl) = text[..end].rfind('\n')
        && last_nl >= end / 2
    {
        return &text[..last_nl];
    }
    &text[..end]
}

pub fn append_bounded_skill_notes(section: &mut String, notes: &str, byte_budget: usize) {
    if notes.is_empty() || byte_budget == 0 {
        return;
    }
    if section.len() >= byte_budget {
        return;
    }
    let sep = if section.is_empty() { "" } else { "\n\n" };
    let needed = sep.len().saturating_add(notes.len());
    if section.len().saturating_add(needed) <= byte_budget {
        section.push_str(sep);
        section.push_str(notes);
        return;
    }
    let avail = byte_budget.saturating_sub(section.len().saturating_add(sep.len()));
    if avail == 0 {
        return;
    }
    let truncated_marker = "\n...[notes truncated]";
    section.push_str(sep);
    if avail > truncated_marker.len() {
        let cut = truncate_utf8_bytes(notes, avail.saturating_sub(truncated_marker.len()));
        section.push_str(cut);
        section.push_str(truncated_marker);
    } else {
        section.push_str(truncate_utf8_exact(notes, avail));
    }
}

fn format_auto_skills_prompt_section(
    resolution: &AutoSkillResolution,
    loaded_receipt: &[LoadedSkillReceiptEntry],
    byte_budget: usize,
) -> (String, Vec<usize>, bool) {
    if byte_budget == 0 || resolution.skills.is_empty() {
        return (String::new(), Vec::new(), false);
    }
    let stacks_text = if resolution.detected_stacks.is_empty() {
        "none (core baseline)".to_string()
    } else {
        resolution
            .detected_stacks
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };

    let prefix = format!(
        "{AUTO_SKILLS_SECTION_HEADER}\nDetected stacks: {stacks_text}\nTask kind: {}\nLoaded receipt (host-pinned slug@sha256):",
        resolution.task_kind.as_str()
    );
    if prefix.len() >= byte_budget {
        return (String::new(), Vec::new(), true);
    }

    let receipt_lines: Vec<String> = loaded_receipt
        .iter()
        .map(|entry| format!("\n- {} ({})", entry.pinned_ref, entry.source))
        .collect();
    let max_receipt_bytes: usize = receipt_lines.iter().map(String::len).sum();
    let body_budget = byte_budget.saturating_sub(prefix.len().saturating_add(max_receipt_bytes));
    if body_budget < 64 {
        return (String::new(), Vec::new(), true);
    }

    let mut bodies = String::new();
    let mut included_indices = Vec::new();
    let mut any_body_truncated = false;
    let skill_count = resolution.skills.len().max(1);

    for (idx, skill) in resolution.skills.iter().enumerate() {
        let remaining = body_budget.saturating_sub(bodies.len());
        let header = format!("\n\n### Skill: {}\n", skill.pinned_ref());
        if remaining <= header.len().saturating_add(32) {
            any_body_truncated = true;
            break;
        }
        let skills_left = skill_count.saturating_sub(idx).max(1);
        let fair_share = remaining.saturating_sub(header.len()) / skills_left;
        let is_owner_pin = loaded_receipt
            .get(idx)
            .is_some_and(|entry| entry.source == "owner_pin");
        let min_share = if is_mandatory_skill_for_task(&skill.id, resolution.task_kind) {
            skill.instructions_md.len().min(6_144)
        } else if is_owner_pin {
            skill.instructions_md.len()
        } else {
            512
        };
        let max_body = remaining
            .saturating_sub(header.len())
            .min(fair_share.max(min_share));
        let body = if skill.instructions_md.len() <= max_body {
            skill.instructions_md.as_str().to_string()
        } else {
            any_body_truncated = true;
            let suffix = "\n[truncated to prompt budget]";
            let avail = max_body.saturating_sub(suffix.len());
            if avail < 24 {
                truncate_utf8_bytes(&skill.instructions_md, max_body).to_string()
            } else {
                let cut = truncate_utf8_bytes(&skill.instructions_md, avail);
                format!("{cut}{suffix}")
            }
        };
        if body.trim().is_empty() {
            continue;
        }
        if bodies.len() + header.len() + body.len() > body_budget {
            let allowed = body_budget.saturating_sub(bodies.len() + header.len());
            any_body_truncated = true;
            if allowed < 32 {
                break;
            }
            bodies.push_str(&header);
            bodies.push_str(truncate_utf8_bytes(&body, allowed));
            included_indices.push(idx);
            break;
        }
        bodies.push_str(&header);
        bodies.push_str(&body);
        included_indices.push(idx);
    }

    if included_indices.is_empty() {
        return (String::new(), Vec::new(), any_body_truncated);
    }

    let mut out = prefix;
    for &idx in &included_indices {
        if let Some(line) = receipt_lines.get(idx) {
            out.push_str(line);
        }
    }
    out.push_str(&bodies);
    debug_assert!(out.len() <= byte_budget);
    (out, included_indices, any_body_truncated)
}

fn is_macos_root_dir_alias(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        matches!(path.to_str(), Some("/tmp" | "/var" | "/etc"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        false
    }
}

fn ensure_dir_no_symlinks_from_root(path: &Path) -> Result<(), AgentInstructionsError> {
    if path.as_os_str().is_empty() {
        return Err(AgentInstructionsError::Io(
            "Empty directory path".to_string(),
        ));
    }
    let components: Vec<std::path::Component<'_>> = path.components().collect();
    let mut cur = PathBuf::new();
    for (idx, comp) in components.iter().enumerate() {
        match comp {
            std::path::Component::ParentDir => {
                return Err(AgentInstructionsError::SymlinkRejected(
                    path.display().to_string(),
                ));
            }
            std::path::Component::CurDir => continue,
            std::path::Component::Prefix(p) => {
                cur.push(p.as_os_str());
                continue;
            }
            std::path::Component::RootDir => {
                cur.push(std::path::Component::RootDir.as_os_str());
                continue;
            }
            std::path::Component::Normal(seg) => cur.push(seg),
        }
        let is_last = idx + 1 == components.len();
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    if !is_last && is_macos_root_dir_alias(&cur) {
                        continue;
                    }
                    return Err(AgentInstructionsError::SymlinkRejected(
                        cur.display().to_string(),
                    ));
                }
                if !meta.is_dir() {
                    return Err(AgentInstructionsError::NotRegularFile(
                        cur.display().to_string(),
                    ));
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                fs::create_dir(&cur).map_err(|io_err| {
                    AgentInstructionsError::Io(format!("{}: {io_err}", cur.display()))
                })?;
            }
            Err(err) => {
                return Err(AgentInstructionsError::Io(format!(
                    "{}: {err}",
                    cur.display()
                )));
            }
        }
    }
    Ok(())
}

fn is_safe_staged_dir_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && !seg.contains('/')
        && !seg.contains('\\')
        && !seg.contains('\0')
}

fn map_bundle_fs_error(err: af_skill_bundle::SkillBundleError) -> AgentInstructionsError {
    if err.code() == "symlink_rejected" {
        AgentInstructionsError::SymlinkRejected(err.to_string())
    } else if err.code() == "non_regular_file" || err.code() == "not_a_directory" {
        AgentInstructionsError::NotRegularFile(err.to_string())
    } else {
        AgentInstructionsError::Io(err.to_string())
    }
}

fn staged_file_matches_readonly(
    path: &Path,
    expected_bytes: &[u8],
) -> Result<bool, AgentInstructionsError> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(false),
        Err(err) => {
            return Err(AgentInstructionsError::Io(format!(
                "{}: {err}",
                path.display()
            )));
        }
    };
    if meta.file_type().is_symlink() {
        return Err(AgentInstructionsError::SymlinkRejected(
            path.display().to_string(),
        ));
    }
    if !meta.is_file() {
        return Err(AgentInstructionsError::NotRegularFile(
            path.display().to_string(),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if (meta.permissions().mode() & 0o777) != 0o444 {
            return Ok(false);
        }
    }
    if meta.len() != expected_bytes.len() as u64 {
        return Ok(false);
    }
    let (mut file, opened_meta) = open_regular_no_follow(path).map_err(map_bundle_fs_error)?;
    if opened_meta.len() != expected_bytes.len() as u64 {
        return Ok(false);
    }
    let mut buf = Vec::with_capacity(expected_bytes.len().min(64 * 1024));
    file.read_to_end(&mut buf)
        .map_err(|err| AgentInstructionsError::Io(format!("{}: {err}", path.display())))?;
    Ok(buf.as_slice() == expected_bytes)
}

fn write_readonly_file_atomic(
    parent_dir: &Path,
    leaf_name: &str,
    bytes: &[u8],
) -> Result<PathBuf, AgentInstructionsError> {
    if !is_safe_staged_dir_segment(leaf_name) {
        return Err(AgentInstructionsError::Io(format!(
            "Unsafe staged file name: {leaf_name}"
        )));
    }
    let parent_meta = fs::symlink_metadata(parent_dir)
        .map_err(|err| AgentInstructionsError::Io(format!("{}: {err}", parent_dir.display())))?;
    if parent_meta.file_type().is_symlink() {
        return Err(AgentInstructionsError::SymlinkRejected(
            parent_dir.display().to_string(),
        ));
    }
    if !parent_meta.is_dir() {
        return Err(AgentInstructionsError::NotRegularFile(
            parent_dir.display().to_string(),
        ));
    }
    let dest = parent_dir.join(leaf_name);
    if let Ok(dest_meta) = fs::symlink_metadata(&dest) {
        if dest_meta.file_type().is_symlink() {
            return Err(AgentInstructionsError::SymlinkRejected(
                dest.display().to_string(),
            ));
        }
        if !dest_meta.is_file() {
            return Err(AgentInstructionsError::NotRegularFile(
                dest.display().to_string(),
            ));
        }
    }
    let tmp_path = parent_dir.join(format!(".tmp-{leaf_name}-{}", Uuid::new_v4()));
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = opts
        .open(&tmp_path)
        .map_err(|err| AgentInstructionsError::Io(format!("{}: {err}", tmp_path.display())))?;
    if let Err(err) = file.write_all(bytes).and_then(|()| file.flush()) {
        let _ = fs::remove_file(&tmp_path);
        return Err(AgentInstructionsError::Io(format!(
            "{}: {err}",
            tmp_path.display()
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(err) = file.set_permissions(fs::Permissions::from_mode(0o444)) {
            let _ = fs::remove_file(&tmp_path);
            return Err(AgentInstructionsError::Io(format!(
                "{}: {err}",
                tmp_path.display()
            )));
        }
    }
    drop(file);
    if let Err(err) = fs::rename(&tmp_path, &dest) {
        let _ = fs::remove_file(&tmp_path);
        return Err(AgentInstructionsError::Io(format!(
            "{}: {err}",
            dest.display()
        )));
    }
    Ok(dest)
}

fn stage_release_tree_readonly(
    release_dir: &Path,
    files: &[(&str, &[u8])],
    release_sha256: &str,
) -> Result<(), AgentInstructionsError> {
    let marker_path = release_dir.join(STAGED_RELEASE_MARKER_FILE);
    let marker_bytes = release_sha256.as_bytes();
    let mut all_valid = staged_file_matches_readonly(&marker_path, marker_bytes)?;
    if all_valid {
        for &(rel_path, expected_bytes) in files {
            if !is_safe_staged_rel_path(rel_path) {
                return Err(AgentInstructionsError::Io(format!(
                    "Unsafe staged skill path: {rel_path}"
                )));
            }
            let target_path = walk_staged_existing_parent_no_follow(release_dir, rel_path)?;
            let Some(target_path) = target_path else {
                all_valid = false;
                break;
            };
            if !staged_file_matches_readonly(&target_path, expected_bytes)? {
                all_valid = false;
                break;
            }
        }
    }
    if all_valid {
        return Ok(());
    }

    for &(rel_path, expected_bytes) in files {
        if !is_safe_staged_rel_path(rel_path) {
            return Err(AgentInstructionsError::Io(format!(
                "Unsafe staged skill path: {rel_path}"
            )));
        }
        let segments: Vec<&str> = rel_path.split('/').collect();
        let parent_dir = if segments.len() > 1 {
            ensure_dir_chain_no_follow(release_dir, &segments[..segments.len() - 1].join("/"))
                .map_err(map_bundle_fs_error)?
        } else {
            release_dir.to_path_buf()
        };
        let leaf = segments[segments.len() - 1];
        let dest = parent_dir.join(leaf);
        if !staged_file_matches_readonly(&dest, expected_bytes)? {
            write_readonly_file_atomic(&parent_dir, leaf, expected_bytes)?;
        }
    }
    if !staged_file_matches_readonly(&marker_path, marker_bytes)? {
        write_readonly_file_atomic(release_dir, STAGED_RELEASE_MARKER_FILE, marker_bytes)?;
    }
    Ok(())
}

fn is_safe_staged_rel_path(rel_path: &str) -> bool {
    !rel_path.is_empty()
        && !rel_path.starts_with('/')
        && !rel_path.ends_with('/')
        && !rel_path.contains('\\')
        && !rel_path.contains('\0')
        && rel_path.split('/').all(is_safe_staged_dir_segment)
}

fn walk_staged_existing_parent_no_follow(
    release_dir: &Path,
    rel_path: &str,
) -> Result<Option<PathBuf>, AgentInstructionsError> {
    let segments: Vec<&str> = rel_path.split('/').collect();
    let mut cur = release_dir.to_path_buf();
    for (idx, seg) in segments.iter().enumerate() {
        cur.push(seg);
        let is_last = idx + 1 == segments.len();
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(AgentInstructionsError::SymlinkRejected(
                        cur.display().to_string(),
                    ));
                }
                if !is_last && !meta.is_dir() {
                    return Err(AgentInstructionsError::NotRegularFile(
                        cur.display().to_string(),
                    ));
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
            Err(err) => {
                return Err(AgentInstructionsError::Io(format!(
                    "{}: {err}",
                    cur.display()
                )));
            }
        }
    }
    Ok(Some(cur))
}

/// Stages all non-revoked signature-verified embedded skill releases under `<data_dir>/skills-readonly/` with `0o444` permissions and tamper recovery.
pub fn ensure_readonly_staged_skills_dir(
    data_dir: &Path,
) -> Result<PathBuf, AgentInstructionsError> {
    ensure_dir_no_symlinks_from_root(data_dir)?;
    let skills_root = data_dir.join(READONLY_STAGED_SKILLS_DIR_NAME);
    match fs::symlink_metadata(&skills_root) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(AgentInstructionsError::SymlinkRejected(
                    skills_root.display().to_string(),
                ));
            }
            if !meta.is_dir() {
                return Err(AgentInstructionsError::NotRegularFile(
                    skills_root.display().to_string(),
                ));
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {
            fs::create_dir(&skills_root).map_err(|io_err| {
                AgentInstructionsError::Io(format!("{}: {io_err}", skills_root.display()))
            })?;
        }
        Err(err) => {
            return Err(AgentInstructionsError::Io(format!(
                "{}: {err}",
                skills_root.display()
            )));
        }
    }
    let canonical_root = fs::canonicalize(&skills_root)
        .map_err(|err| AgentInstructionsError::Io(format!("{}: {err}", skills_root.display())))?;
    let releases =
        reviewed_releases().map_err(|err| AgentInstructionsError::Io(err.to_string()))?;
    for release in releases {
        if release.release.revoked || release.release.purged {
            continue;
        }
        if !is_safe_staged_dir_segment(&release.id)
            || !is_safe_staged_dir_segment(&release.release.version)
        {
            return Err(AgentInstructionsError::Io(format!(
                "Unsafe staged release identifier: {}@{}",
                release.id, release.release.version
            )));
        }
        let release_dir =
            canonical_root.join(format!("{}@{}", release.id, release.release.version));
        match fs::symlink_metadata(&release_dir) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(AgentInstructionsError::SymlinkRejected(
                        release_dir.display().to_string(),
                    ));
                }
                if !meta.is_dir() {
                    return Err(AgentInstructionsError::NotRegularFile(
                        release_dir.display().to_string(),
                    ));
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                fs::create_dir(&release_dir).map_err(|io_err| {
                    AgentInstructionsError::Io(format!("{}: {io_err}", release_dir.display()))
                })?;
            }
            Err(err) => {
                return Err(AgentInstructionsError::Io(format!(
                    "{}: {err}",
                    release_dir.display()
                )));
            }
        }
        let fallback_files = [("SKILL.md", release.raw_skill_md)];
        let files_slice: &[(&str, &[u8])] = if release.files.is_empty() {
            &fallback_files
        } else {
            &release.files
        };
        stage_release_tree_readonly(&release_dir, files_slice, &release.release.tree.sha256)?;
    }
    Ok(canonical_root)
}

fn normalize_staged_skill_description(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let redacted = af_redact::redact_sensitive_text_untruncated(&cleaned);
    if redacted.len() <= STAGED_SKILL_DESCRIPTION_MAX_BYTES {
        return redacted;
    }
    let suffix = "...";
    let avail = STAGED_SKILL_DESCRIPTION_MAX_BYTES.saturating_sub(suffix.len());
    let mut end = avail;
    while end > 0 && !redacted.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{suffix}", &redacted[..end])
}

fn sanitize_skill_note_value(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_control()
                || matches!(
                    c,
                    '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
                )
            {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    af_redact::redact_sensitive_text_untruncated(&cleaned)
}

fn is_notable_pin_diagnostic(d: &SkillPinDiagnostic) -> bool {
    d.status != "selected"
        || !d.shadowed_sources.is_empty()
        || d.selected_source.as_deref().is_some_and(|s| {
            s.starts_with("local_")
                || s.starts_with(project_skill_trust::PROJECT_APPROVED_CATALOG_SOURCE)
        })
}

pub fn has_notable_pin_diagnostics(diagnostics: &[SkillPinDiagnostic]) -> bool {
    diagnostics.iter().any(is_notable_pin_diagnostic)
}

pub fn format_skill_pin_diagnostic_notes(diagnostics: &[SkillPinDiagnostic]) -> String {
    let notable: Vec<&SkillPinDiagnostic> = diagnostics
        .iter()
        .filter(|d| is_notable_pin_diagnostic(d))
        .collect();
    if notable.is_empty() {
        return String::new();
    }
    let mut out = String::from("Skill source notes:");
    for d in notable {
        let selected = d
            .selected_source
            .as_deref()
            .map(sanitize_skill_note_value)
            .unwrap_or_else(|| "none".to_string());
        out.push_str(&format!(
            "\n- {}: status={}; selected={selected}",
            sanitize_skill_note_value(&d.slug),
            sanitize_skill_note_value(&d.status)
        ));
        if !d.shadowed_sources.is_empty() {
            let shadowed = d
                .shadowed_sources
                .iter()
                .map(|s| sanitize_skill_note_value(s))
                .collect::<Vec<_>>()
                .join(", ");
            out.push_str(&format!("; shadowed={shadowed}"));
        }
        if let Some(ch) = d.delivery_channel {
            out.push_str(&format!("; delivery={}", ch.as_str()));
        }
        out.push_str(&format!(
            "; reason={}",
            sanitize_skill_note_value(&d.reason)
        ));
        if d.reason == "embedded_release_revoked"
            && let Some(notice) = af_skill_bundle::withdrawn_skills::withdrawn_skill_notice(&d.slug)
        {
            out.push_str(&format!(
                "; withdrawn_reason={}; replacement={}",
                sanitize_skill_note_value(notice.reason),
                sanitize_skill_note_value(notice.replacement),
            ));
        }
    }
    out
}

fn verified_staged_skill_md_path(skills_root: &Path, skill: &ResolvedAutoSkill) -> Option<PathBuf> {
    if skill.version == LOCAL_SKILL_VERSION {
        return None;
    }
    if !is_safe_staged_dir_segment(&skill.id) || !is_safe_staged_dir_segment(&skill.version) {
        return None;
    }
    let release =
        af_skill_bundle::registry::find_reviewed_release(&skill.id, &skill.version).ok()??;
    if release.release.revoked || release.release.purged {
        return None;
    }
    let expected_tree = skill
        .sha256
        .strip_prefix("sha256:")
        .unwrap_or(skill.sha256.as_str());
    if release.release.tree.sha256 != expected_tree || release.raw_skill_md.is_empty() {
        return None;
    }
    let skill_dir = skills_root.join(format!("{}@{}", skill.id, skill.version));
    let dir_meta = fs::symlink_metadata(&skill_dir).ok()?;
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return None;
    }
    let marker_path = skill_dir.join(STAGED_RELEASE_MARKER_FILE);
    let marker_meta = fs::symlink_metadata(&marker_path).ok()?;
    if marker_meta.file_type().is_symlink() || !marker_meta.is_file() {
        return None;
    }
    let marker_bytes = fs::read(&marker_path).ok()?;
    if marker_bytes != release.release.tree.sha256.as_bytes() {
        return None;
    }
    let skill_md = skill_dir.join("SKILL.md");
    let file_meta = fs::symlink_metadata(&skill_md).ok()?;
    if file_meta.file_type().is_symlink() || !file_meta.is_file() {
        return None;
    }
    let actual_bytes = fs::read(&skill_md).ok()?;
    if af_skill_bundle::tree::sha256_lower_hex(&actual_bytes)
        != af_skill_bundle::tree::sha256_lower_hex(release.raw_skill_md)
    {
        return None;
    }
    fs::canonicalize(&skill_md).ok()
}

fn verify_local_pin_file_unchanged(local: &VerifiedLocalPin) -> Result<(), &'static str> {
    let meta = match fs::symlink_metadata(&local.canonical_path) {
        Ok(m) => m,
        Err(err) if err.kind() == ErrorKind::NotFound => return Err("local_file_disappeared"),
        Err(_) => return Err("local_file_stat_error"),
    };
    if meta.file_type().is_symlink() {
        return Err("symlink_rejected");
    }
    if !meta.is_file() {
        return Err("not_regular_file");
    }
    let max_bytes = (af_skill_bundle::skill_md::MAX_SKILL_BODY_BYTES
        + af_skill_bundle::skill_md::MAX_FRONTMATTER_BYTES) as u64;
    let Ok(raw) = read_utf8_no_follow_ancestors(&local.canonical_path, max_bytes) else {
        return Err("local_file_read_error");
    };
    let actual_sha = format!(
        "sha256:{}",
        af_skill_bundle::tree::sha256_lower_hex(raw.as_bytes())
    );
    if actual_sha != local.raw_sha256 {
        return Err("local_file_hash_mismatch");
    }
    Ok(())
}

type ApprovedProjectPins = BTreeMap<
    String,
    (
        project_skill_trust::ProjectSkillApprovalBinding,
        project_skill_trust::ApprovedProjectSkillPin,
    ),
>;

fn format_mixed_staged_and_local_section(
    resolution: &AutoSkillResolution,
    loaded_receipt: &[LoadedSkillReceiptEntry],
    skills_root: &Path,
    local_pins: &BTreeMap<String, VerifiedLocalPin>,
    approved_pins: &ApprovedProjectPins,
    byte_budget: usize,
) -> (
    String,
    Vec<usize>,
    Vec<(String, SkillDeliveryChannel)>,
    Vec<(String, &'static str)>,
    bool,
) {
    if byte_budget == 0 || resolution.skills.is_empty() {
        return (String::new(), Vec::new(), Vec::new(), Vec::new(), false);
    }
    let stacks_text = if resolution.detected_stacks.is_empty() {
        "none (core baseline)".to_string()
    } else {
        resolution
            .detected_stacks
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let prefix = format!(
        "{AUTO_SKILLS_SECTION_HEADER}\nDetected stacks: {stacks_text}\nTask kind: {}\nLoaded receipt (host-pinned slug@sha256):",
        resolution.task_kind.as_str()
    );
    let canonical_root =
        fs::canonicalize(skills_root).unwrap_or_else(|_| skills_root.to_path_buf());
    let mut receipt_block = String::new();
    let mut index_block = String::new();
    let mut inline_block = String::new();
    let mut included_indices = Vec::new();
    let mut channels = Vec::new();
    let mut failures = Vec::new();
    let mut any_truncated = false;
    let mut has_staged = false;

    for (idx, skill) in resolution.skills.iter().enumerate() {
        let Some(receipt_entry) = loaded_receipt.get(idx) else {
            break;
        };
        let receipt_line = format!(
            "\n- {} ({})",
            receipt_entry.pinned_ref, receipt_entry.source
        );
        let approved = approved_pins.get(&skill.id);
        if skill.version == LOCAL_SKILL_VERSION || approved.is_some() {
            let verified = if let Some((binding, pin)) = approved {
                project_skill_trust::verify_and_read_project_skill_file(binding, pin, "SKILL.md")
                    .map(|_| ())
                    .map_err(project_skill_trust::project_verify_error_reason)
            } else {
                local_pins
                    .get(&skill.id)
                    .ok_or("local_source_unverified")
                    .and_then(verify_local_pin_file_unchanged)
            };
            if let Err(reason) = verified {
                failures.push((skill.id.clone(), reason));
                any_truncated = true;
                continue;
            }
            let chunk = format!(
                "\n\n### Skill: {}\n{}",
                skill.pinned_ref(),
                skill.instructions_md
            );
            let instr_overhead = if has_staged {
                2 + STAGED_INDEX_INSTRUCTION_LINE.len()
            } else {
                0
            };
            let next_total = prefix
                .len()
                .saturating_add(receipt_block.len())
                .saturating_add(receipt_line.len())
                .saturating_add(instr_overhead)
                .saturating_add(index_block.len())
                .saturating_add(inline_block.len())
                .saturating_add(chunk.len());
            if next_total > byte_budget {
                failures.push((skill.id.clone(), "prompt_budget_exceeded"));
                any_truncated = true;
                continue;
            }
            receipt_block.push_str(&receipt_line);
            inline_block.push_str(&chunk);
            included_indices.push(idx);
            channels.push((skill.id.clone(), SkillDeliveryChannel::InlineBody));
        } else {
            let Some(staged_skill_md) = verified_staged_skill_md_path(&canonical_root, skill)
            else {
                failures.push((skill.id.clone(), "staged_file_missing_or_hash_mismatch"));
                any_truncated = true;
                continue;
            };
            let desc = normalize_staged_skill_description(&skill.description);
            let index_line = if desc.is_empty() {
                format!(
                    "\n- {} ({}) -> {}",
                    skill.id,
                    skill.pinned_ref(),
                    staged_skill_md.display()
                )
            } else {
                format!(
                    "\n- {} ({}): {} -> {}",
                    skill.id,
                    skill.pinned_ref(),
                    desc,
                    staged_skill_md.display()
                )
            };
            let instr_overhead = 2 + STAGED_INDEX_INSTRUCTION_LINE.len();
            let next_total = prefix
                .len()
                .saturating_add(receipt_block.len())
                .saturating_add(receipt_line.len())
                .saturating_add(instr_overhead)
                .saturating_add(index_block.len())
                .saturating_add(index_line.len())
                .saturating_add(inline_block.len());
            if next_total > byte_budget {
                failures.push((skill.id.clone(), "prompt_budget_exceeded"));
                any_truncated = true;
                continue;
            }
            has_staged = true;
            receipt_block.push_str(&receipt_line);
            index_block.push_str(&index_line);
            included_indices.push(idx);
            channels.push((skill.id.clone(), SkillDeliveryChannel::StagedPath));
        }
    }

    if included_indices.is_empty() {
        return (
            String::new(),
            Vec::new(),
            Vec::new(),
            failures,
            any_truncated,
        );
    }

    let mut out = format!("{prefix}{receipt_block}");
    if has_staged {
        out.push_str(&format!("\n\n{STAGED_INDEX_INSTRUCTION_LINE}{index_block}"));
    }
    out.push_str(&inline_block);
    debug_assert!(out.len() <= byte_budget);
    (out, included_indices, channels, failures, any_truncated)
}

pub fn format_auto_skills_index_section(
    resolution: &AutoSkillResolution,
    loaded_receipt: &[LoadedSkillReceiptEntry],
    skills_root: &Path,
    byte_budget: usize,
) -> (String, Vec<usize>, bool) {
    let (out, included_indices, _, any_truncated) = format_auto_skills_index_section_detailed(
        resolution,
        loaded_receipt,
        skills_root,
        byte_budget,
    );
    (out, included_indices, any_truncated)
}

fn format_auto_skills_index_section_detailed(
    resolution: &AutoSkillResolution,
    loaded_receipt: &[LoadedSkillReceiptEntry],
    skills_root: &Path,
    byte_budget: usize,
) -> (String, Vec<usize>, Vec<(String, &'static str)>, bool) {
    let effective_budget = byte_budget.min(MAX_AUTO_SKILLS_INDEX_PROMPT_BYTES);
    if effective_budget == 0 || resolution.skills.is_empty() {
        return (String::new(), Vec::new(), Vec::new(), false);
    }
    let stacks_text = if resolution.detected_stacks.is_empty() {
        "none (core baseline)".to_string()
    } else {
        resolution
            .detected_stacks
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let prefix = format!(
        "{AUTO_SKILLS_SECTION_HEADER}\nDetected stacks: {stacks_text}\nTask kind: {}\nLoaded receipt (host-pinned slug@sha256):",
        resolution.task_kind.as_str()
    );
    let instruction_block = format!("\n\n{STAGED_INDEX_INSTRUCTION_LINE}");
    if prefix.len() >= effective_budget {
        let failures = resolution
            .skills
            .iter()
            .map(|s| (s.id.clone(), "prompt_budget_exceeded"))
            .collect();
        return (String::new(), Vec::new(), failures, true);
    }

    let mut receipt_block = String::new();
    let mut index_block = String::new();
    let mut inline_block = String::new();
    let mut included_indices = Vec::new();
    let mut failures = Vec::new();
    let mut any_truncated = false;
    let mut has_staged = false;
    let canonical_root =
        fs::canonicalize(skills_root).unwrap_or_else(|_| skills_root.to_path_buf());

    for (idx, skill) in resolution.skills.iter().enumerate() {
        let Some(receipt_entry) = loaded_receipt.get(idx) else {
            break;
        };
        let receipt_line = format!(
            "\n- {} ({})",
            receipt_entry.pinned_ref, receipt_entry.source
        );
        if let Some(staged_skill_md) = verified_staged_skill_md_path(&canonical_root, skill) {
            let desc = normalize_staged_skill_description(&skill.description);
            let index_line = if desc.is_empty() {
                format!(
                    "\n- {} ({}) -> {}",
                    skill.id,
                    skill.pinned_ref(),
                    staged_skill_md.display()
                )
            } else {
                format!(
                    "\n- {} ({}): {} -> {}",
                    skill.id,
                    skill.pinned_ref(),
                    desc,
                    staged_skill_md.display()
                )
            };
            let next_total = prefix
                .len()
                .saturating_add(receipt_block.len())
                .saturating_add(receipt_line.len())
                .saturating_add(instruction_block.len())
                .saturating_add(index_block.len())
                .saturating_add(index_line.len())
                .saturating_add(inline_block.len());
            if next_total > effective_budget {
                failures.push((skill.id.clone(), "prompt_budget_exceeded"));
                any_truncated = true;
                continue;
            }
            has_staged = true;
            receipt_block.push_str(&receipt_line);
            index_block.push_str(&index_line);
            included_indices.push(idx);
        } else if skill.version == LOCAL_SKILL_VERSION && !skill.instructions_md.trim().is_empty() {
            let chunk = format!(
                "\n\n### Skill: {}\n{}",
                skill.pinned_ref(),
                skill.instructions_md
            );
            let instr_overhead = if has_staged {
                instruction_block.len()
            } else {
                0
            };
            let next_total = prefix
                .len()
                .saturating_add(receipt_block.len())
                .saturating_add(receipt_line.len())
                .saturating_add(instr_overhead)
                .saturating_add(index_block.len())
                .saturating_add(inline_block.len())
                .saturating_add(chunk.len());
            if next_total > effective_budget {
                failures.push((skill.id.clone(), "prompt_budget_exceeded"));
                any_truncated = true;
                continue;
            }
            receipt_block.push_str(&receipt_line);
            inline_block.push_str(&chunk);
            included_indices.push(idx);
        } else {
            let reason = if skill.version == LOCAL_SKILL_VERSION {
                "empty_body"
            } else {
                "staged_file_missing_or_hash_mismatch"
            };
            failures.push((skill.id.clone(), reason));
            any_truncated = true;
            continue;
        }
    }

    if included_indices.is_empty() {
        return (String::new(), Vec::new(), failures, any_truncated);
    }

    let mut out = format!("{prefix}{receipt_block}");
    if has_staged {
        out.push_str(&format!("{instruction_block}{index_block}"));
    }
    out.push_str(&inline_block);
    debug_assert!(out.len() <= effective_budget);
    (out, included_indices, failures, any_truncated)
}

/// Formats auto-loaded skills in MCP compact mode: mandatory skills stay inline in full while non-mandatory skills emit compact `<<<skill-mcp …>>>` index entries.
pub fn format_auto_skills_mcp_compact_section(
    resolution: &AutoSkillResolution,
    loaded_receipt: &[LoadedSkillReceiptEntry],
    byte_budget: usize,
) -> (String, Vec<usize>, bool) {
    if byte_budget == 0 || resolution.skills.is_empty() {
        return (String::new(), Vec::new(), false);
    }
    let stacks_text = if resolution.detected_stacks.is_empty() {
        "none (core baseline)".to_string()
    } else {
        resolution
            .detected_stacks
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };

    let prefix = format!(
        "{AUTO_SKILLS_SECTION_HEADER}\nDetected stacks: {stacks_text}\nTask kind: {}\n{}Loaded receipt (host-pinned slug@sha256):",
        resolution.task_kind.as_str(),
        crate::skill_mcp::SKILL_MCP_INDEX_RULE
    );
    if prefix.len() >= byte_budget {
        return (String::new(), Vec::new(), true);
    }

    let receipt_lines: Vec<String> = loaded_receipt
        .iter()
        .map(|entry| format!("\n- {} ({})", entry.pinned_ref, entry.source))
        .collect();
    let max_receipt_bytes: usize = receipt_lines.iter().map(String::len).sum();
    let body_budget = byte_budget.saturating_sub(prefix.len().saturating_add(max_receipt_bytes));
    if body_budget < 64 {
        return (String::new(), Vec::new(), true);
    }

    let mut bodies = String::new();
    let mut included_indices = Vec::new();
    let mut any_body_truncated = false;

    for (idx, skill) in resolution.skills.iter().enumerate() {
        let remaining = body_budget.saturating_sub(bodies.len());
        let mandatory = is_mandatory_skill_for_task(&skill.id, resolution.task_kind);
        let chunk = if mandatory {
            let header = format!("\n\n### Skill: {}\n", skill.pinned_ref());
            if remaining <= header.len().saturating_add(32) {
                any_body_truncated = true;
                break;
            }
            let max_body = remaining.saturating_sub(header.len());
            let body = if skill.instructions_md.len() <= max_body {
                skill.instructions_md.as_str().to_string()
            } else {
                any_body_truncated = true;
                let suffix = "\n[truncated to prompt budget]";
                let avail = max_body.saturating_sub(suffix.len());
                if avail < 24 {
                    truncate_utf8_bytes(&skill.instructions_md, max_body).to_string()
                } else {
                    format!(
                        "{}{suffix}",
                        truncate_utf8_bytes(&skill.instructions_md, avail)
                    )
                }
            };
            format!("{header}{body}")
        } else {
            let Some(release) = crate::skill_mcp::reviewed_session_skill(skill) else {
                return (String::new(), Vec::new(), true);
            };
            let companions_owned =
                crate::skill_mcp::companion_files_for_embedded_release(&skill.id, &skill.version);
            let companions: Vec<(&str, usize)> = companions_owned
                .iter()
                .map(|(rel, bytes)| (rel.as_str(), bytes.len()))
                .collect();
            format!(
                "\n\n{}",
                crate::skill_mcp::format_skill_mcp_index_entry(
                    &skill.id,
                    &af_skill_bundle::tree::sha256_lower_hex(release.raw_skill_md),
                    release.raw_skill_md.len(),
                    &skill.description,
                    &companions,
                )
            )
        };
        if bodies.len() + chunk.len() > body_budget {
            any_body_truncated = true;
            if mandatory {
                let allowed = body_budget.saturating_sub(bodies.len());
                if allowed >= 32 {
                    bodies.push_str(truncate_utf8_bytes(&chunk, allowed));
                    included_indices.push(idx);
                }
            }
            break;
        }
        bodies.push_str(&chunk);
        included_indices.push(idx);
    }

    if included_indices.is_empty() {
        return (String::new(), Vec::new(), any_body_truncated);
    }

    let mut out = prefix;
    for &idx in &included_indices {
        if let Some(line) = receipt_lines.get(idx) {
            out.push_str(line);
        }
    }
    out.push_str(&bodies);
    debug_assert!(out.len() <= byte_budget);
    (out, included_indices, any_body_truncated)
}

pub const AUTO_SKILLS_CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";

pub fn is_class_b_auto_skills_disabled_value(raw: Option<&str>) -> bool {
    raw.is_some_and(|v| v.trim() == "1")
}

pub fn is_class_b_auto_skills_disabled() -> bool {
    is_class_b_auto_skills_disabled_value(
        std::env::var(AUTO_SKILLS_CLASS_B_OFF_ENV).ok().as_deref(),
    )
}

/// Resolves stack-matched embedded skills for `workspace_dir` offline, merges owner-pinned skills without duplicates, and formats a bounded prompt section whose `loaded_receipt` matches strictly the skills included in the prompt.
#[cfg(any(test, feature = "test-support"))]
pub fn resolve_workspace_auto_skills_injection(
    data_dir: &Path,
    workspace_dir: &Path,
    policy: &AutoSkillsPolicy,
) -> Option<AutoSkillsInjection> {
    resolve_workspace_auto_skills_injection_with_class_b_off(
        data_dir,
        workspace_dir,
        policy,
        is_class_b_auto_skills_disabled(),
    )
}

enum FrontmatterSplit<'a> {
    None,
    Unclosed,
    Closed { frontmatter: &'a str, body: &'a str },
}

#[derive(Default)]
struct FrontmatterHeader {
    name: Option<String>,
    description: Option<String>,
    invalid_name: bool,
    invalid_description: bool,
    invalid_frontmatter: bool,
}

impl FrontmatterHeader {
    fn valid_fields(self) -> (Option<String>, Option<String>) {
        if self.invalid_frontmatter {
            return (None, None);
        }
        (
            if self.invalid_name { None } else { self.name },
            if self.invalid_description {
                None
            } else {
                self.description
            },
        )
    }
}

enum BlockParseOutcome {
    Empty,
    Value(String),
    Invalid,
}

fn strip_line_ending_lf(line: &str) -> &str {
    let line = line.strip_suffix('\n').unwrap_or(line);
    line.strip_suffix('\r').unwrap_or(line)
}

fn leading_space_count(line: &str) -> usize {
    line.bytes().take_while(|b| *b == b' ').count()
}

fn has_forbidden_scalar_char(text: &str, allow_newline: bool) -> bool {
    if af_skill_bundle::yaml_scalar::contains_forbidden_unicode(text)
        || text.contains(['\u{2028}', '\u{2029}'])
    {
        return true;
    }
    !allow_newline && text.contains('\n')
}

fn split_markdown_frontmatter(raw: &str) -> FrontmatterSplit<'_> {
    let mut lines = raw.split_inclusive('\n');
    let Some(first) = lines.next() else {
        return FrontmatterSplit::None;
    };
    if strip_line_ending_lf(first) != "---" {
        return FrontmatterSplit::None;
    }
    let fm_start = first.len();
    let mut offset = fm_start;
    for line in lines {
        if strip_line_ending_lf(line) == "---" {
            let body_start = offset + line.len();
            return FrontmatterSplit::Closed {
                frontmatter: &raw[fm_start..offset],
                body: &raw[body_start..],
            };
        }
        offset += line.len();
    }
    FrontmatterSplit::Unclosed
}

fn is_valid_yaml_trailing(tail: &str) -> bool {
    let trimmed = tail.trim_start_matches(' ');
    trimmed.is_empty() || (tail.starts_with(' ') && trimmed.starts_with('#'))
}

fn split_yaml_inline_comment(text: &str) -> (&str, bool) {
    let mut prev_space = false;
    for (idx, ch) in text.char_indices() {
        if ch == '#' && prev_space {
            return (text[..idx].trim_end_matches(' '), true);
        }
        prev_space = ch == ' ';
    }
    (text.trim_end_matches(' '), false)
}

fn has_odd_trailing_backslashes(text: &str) -> bool {
    text.bytes().rev().take_while(|&b| b == b'\\').count() & 1 == 1
}

fn trim_unescaped_trailing_spaces(text: &str, double_quoted: bool) -> &str {
    let trimmed = text.trim_end_matches(' ');
    if double_quoted && trimmed.len() < text.len() && has_odd_trailing_backslashes(trimmed) {
        &text[..trimmed.len() + 1]
    } else {
        trimmed
    }
}

fn append_folded_flow_segment(out: &mut String, segment: &str, empty_run: &mut usize) {
    if segment.is_empty() {
        if !out.is_empty() {
            *empty_run += 1;
        }
        return;
    }
    if !out.is_empty() {
        if *empty_run > 0 {
            for _ in 0..*empty_run {
                out.push('\n');
            }
        } else {
            out.push(' ');
        }
    }
    *empty_run = 0;
    out.push_str(segment);
}

fn find_quoted_closing_index(text: &str, quote: char) -> Option<usize> {
    if quote == '"' {
        let mut escaped = false;
        for (idx, ch) in text.char_indices() {
            match (escaped, ch) {
                (true, _) => escaped = false,
                (false, '\\') => escaped = true,
                (false, '"') => return Some(idx),
                _ => {}
            }
        }
        return None;
    }
    let bytes = text.as_bytes();
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'\'' {
            if bytes.get(idx + 1) == Some(&b'\'') {
                idx += 2;
                continue;
            }
            return Some(idx);
        }
        idx += 1;
    }
    None
}

fn parse_yaml_block_scalar_header(rest: &str) -> Option<(bool, Option<usize>)> {
    let (folded, mut tail) = if let Some(after) = rest.strip_prefix('>') {
        (true, after)
    } else if let Some(after) = rest.strip_prefix('|') {
        (false, after)
    } else {
        return None;
    };
    let mut seen_chomp = false;
    let mut indent: Option<usize> = None;
    while let Some(ch) = tail.chars().next() {
        match ch {
            '-' | '+' if !seen_chomp => {
                seen_chomp = true;
                tail = &tail[1..];
            }
            '1'..='9' if indent.is_none() => {
                indent = ch.to_digit(10).map(|d| d as usize);
                tail = &tail[1..];
            }
            _ => break,
        }
    }
    is_valid_yaml_trailing(tail).then_some((folded, indent))
}

fn parse_yaml_block_scalar_body<'a>(
    lines: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
    folded: bool,
    explicit_indent: Option<usize>,
) -> BlockParseOutcome {
    let mut block_indent = explicit_indent;
    let mut content_lines: Vec<&str> = Vec::new();
    let mut invalid = false;

    while let Some(&raw_line) = lines.peek() {
        let line = strip_line_ending_lf(raw_line);
        if line.trim_matches(' ').is_empty() {
            if let Some(indent) = block_indent {
                if line.len() > indent {
                    content_lines.push(&line[indent..]);
                } else {
                    content_lines.push("");
                }
            } else {
                content_lines.push("");
            }
            lines.next();
            continue;
        }
        let spaces = leading_space_count(line);
        if spaces == 0 && line.starts_with('\t') {
            invalid = true;
            lines.next();
            continue;
        }
        let indent = match block_indent {
            Some(existing) => existing,
            None if spaces > 0 => {
                block_indent = Some(spaces);
                spaces
            }
            None => break,
        };
        if spaces < indent {
            break;
        }
        let stripped = &line[indent..];
        if has_forbidden_scalar_char(stripped, false) {
            invalid = true;
        }
        content_lines.push(stripped);
        lines.next();
    }

    if invalid {
        return BlockParseOutcome::Invalid;
    }
    while content_lines.last().is_some_and(|l| l.is_empty()) {
        content_lines.pop();
    }
    while content_lines.first().is_some_and(|l| l.is_empty()) {
        content_lines.remove(0);
    }
    if content_lines.is_empty() {
        return BlockParseOutcome::Empty;
    }

    let out = if folded {
        let mut folded_out = String::new();
        let mut prev_empty = false;
        let mut prev_more_indented = false;
        for (idx, line) in content_lines.iter().enumerate() {
            if line.is_empty() {
                folded_out.push('\n');
                prev_empty = true;
                prev_more_indented = false;
                continue;
            }
            let more_indented = line.starts_with(' ');
            if idx > 0 && !prev_empty {
                if more_indented || prev_more_indented {
                    folded_out.push('\n');
                } else {
                    folded_out.push(' ');
                }
            }
            folded_out.push_str(line);
            prev_empty = false;
            prev_more_indented = more_indented;
        }
        folded_out
    } else {
        content_lines.join("\n")
    };
    let trimmed = out.trim_matches('\n');
    if trimmed.trim().is_empty() || has_forbidden_scalar_char(trimmed, true) {
        BlockParseOutcome::Empty
    } else {
        BlockParseOutcome::Value(trimmed.to_string())
    }
}

enum QuotedParseOutcome {
    Value(String),
    InvalidValue,
    InvalidFrontmatter,
}

fn parse_yaml_quoted_scalar<'a>(
    first_rest: &str,
    lines: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
    allow_newline: bool,
) -> QuotedParseOutcome {
    let Some(quote) = first_rest.chars().next() else {
        return QuotedParseOutcome::InvalidValue;
    };
    if !matches!(quote, '"' | '\'') {
        return QuotedParseOutcome::InvalidValue;
    }
    if let Ok(Some((decoded, tail))) = af_skill_bundle::yaml_scalar::scan_quoted(first_rest) {
        if !is_valid_yaml_trailing(tail) {
            return if skip_yaml_delimited_value(tail, lines) {
                QuotedParseOutcome::InvalidValue
            } else {
                QuotedParseOutcome::InvalidFrontmatter
            };
        }
        if has_forbidden_scalar_char(&decoded, allow_newline) {
            return QuotedParseOutcome::InvalidValue;
        }
        let trimmed = decoded.trim();
        return if trimmed.is_empty() {
            QuotedParseOutcome::InvalidValue
        } else {
            QuotedParseOutcome::Value(trimmed.to_string())
        };
    }
    if let Some(end) = find_quoted_closing_index(&first_rest[1..], quote) {
        let tail = &first_rest[1 + end + 1..];
        if !is_valid_yaml_trailing(tail) && !skip_yaml_delimited_value(tail, lines) {
            return QuotedParseOutcome::InvalidFrontmatter;
        }
        return QuotedParseOutcome::InvalidValue;
    }
    if !allow_newline {
        return if skip_yaml_delimited_value(first_rest, lines) {
            QuotedParseOutcome::InvalidValue
        } else {
            QuotedParseOutcome::InvalidFrontmatter
        };
    }
    let double_quoted = quote == '"';
    let first_body = &first_rest[1..];
    let mut joined = String::new();
    let mut empty_run = 0usize;
    let mut escaped_break = false;
    let mut closed = false;
    let mut invalid = has_forbidden_scalar_char(first_body, false);
    if !invalid {
        if double_quoted && has_odd_trailing_backslashes(first_body) {
            joined.push_str(&first_body[..first_body.len() - 1]);
            escaped_break = true;
        } else {
            joined.push_str(trim_unescaped_trailing_spaces(first_body, double_quoted));
        }
    }

    while let Some(raw_line) = lines.next() {
        let line = strip_line_ending_lf(raw_line);
        let trimmed_leading = line.trim_start_matches(' ');
        if has_forbidden_scalar_char(trimmed_leading, false) {
            invalid = true;
        }
        if let Some(end) = find_quoted_closing_index(trimmed_leading, quote) {
            let tail = &trimmed_leading[end + 1..];
            if !is_valid_yaml_trailing(tail) {
                return if skip_yaml_delimited_value(tail, lines) {
                    QuotedParseOutcome::InvalidValue
                } else {
                    QuotedParseOutcome::InvalidFrontmatter
                };
            }
            if invalid {
                return QuotedParseOutcome::InvalidValue;
            }
            let content = &trimmed_leading[..end];
            if escaped_break {
                joined.push_str(content);
            } else {
                append_folded_flow_segment(&mut joined, content, &mut empty_run);
            }
            closed = true;
            break;
        }
        if invalid {
            continue;
        }
        if trimmed_leading.is_empty() {
            if !escaped_break && !joined.is_empty() {
                empty_run += 1;
            }
            continue;
        }
        if double_quoted && has_odd_trailing_backslashes(trimmed_leading) {
            let without_slash = &trimmed_leading[..trimmed_leading.len() - 1];
            if escaped_break {
                joined.push_str(without_slash);
            } else {
                append_folded_flow_segment(&mut joined, without_slash, &mut empty_run);
            }
            escaped_break = true;
        } else {
            let segment = trim_unescaped_trailing_spaces(trimmed_leading, double_quoted);
            if escaped_break {
                joined.push_str(segment);
                escaped_break = false;
            } else {
                append_folded_flow_segment(&mut joined, segment, &mut empty_run);
            }
        }
    }

    if !closed {
        return QuotedParseOutcome::InvalidFrontmatter;
    }
    let wrapped = format!("{quote}{joined}{quote}");
    let Ok(Some((decoded, tail))) = af_skill_bundle::yaml_scalar::scan_quoted(&wrapped) else {
        return QuotedParseOutcome::InvalidValue;
    };
    if !tail.is_empty() || has_forbidden_scalar_char(&decoded, allow_newline) {
        return QuotedParseOutcome::InvalidValue;
    }
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        QuotedParseOutcome::InvalidValue
    } else {
        QuotedParseOutcome::Value(trimmed.to_string())
    }
}

fn is_valid_plain_yaml_line(
    plain: &str,
    is_same_line: bool,
    is_first_line: bool,
    allow_newline: bool,
) -> bool {
    if plain.is_empty()
        || matches!(plain, "-" | "?" | ":")
        || ["- ", "? ", ": "].iter().any(|p| plain.starts_with(p))
        || (!is_same_line && (plain.contains(": ") || plain.ends_with(':')))
        || has_forbidden_scalar_char(plain, allow_newline)
    {
        return false;
    }
    if is_first_line {
        let Some(first) = plain.chars().next() else {
            return false;
        };
        if matches!(
            first,
            '"' | '\''
                | '|'
                | '>'
                | '&'
                | '*'
                | '!'
                | '['
                | '{'
                | '}'
                | ']'
                | ','
                | '%'
                | '@'
                | '`'
        ) {
            return false;
        }
    }
    true
}

fn parse_yaml_plain_scalar<'a>(
    first_rest: &str,
    lines: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
    allow_multiline: bool,
) -> BlockParseOutcome {
    let mut out = String::new();
    let mut empty_run = 0usize;
    let mut had_comment = false;

    if !first_rest.is_empty() && !first_rest.starts_with('#') {
        let (first_text, inline_comment) = split_yaml_inline_comment(first_rest);
        if !is_valid_plain_yaml_line(first_text, true, true, allow_multiline) {
            return BlockParseOutcome::Invalid;
        }
        out.push_str(first_text);
        had_comment = inline_comment;
    } else if !allow_multiline {
        return BlockParseOutcome::Invalid;
    }

    while let Some(&raw_line) = lines.peek() {
        let line = strip_line_ending_lf(raw_line);
        let spaces = leading_space_count(line);
        if line.trim_matches(' ').is_empty() {
            if allow_multiline && !had_comment && !out.is_empty() {
                empty_run += 1;
            }
            lines.next();
            continue;
        }
        if spaces == 0 {
            if line.starts_with('\t') {
                return BlockParseOutcome::Invalid;
            }
            break;
        }
        let trimmed = &line[spaces..];
        if trimmed.starts_with('#') {
            if !out.is_empty() {
                had_comment = true;
            }
            lines.next();
            continue;
        }
        if !allow_multiline || had_comment {
            return BlockParseOutcome::Invalid;
        }
        let (segment, inline_comment) = split_yaml_inline_comment(trimmed);
        let is_first_line = out.is_empty();
        if !is_valid_plain_yaml_line(segment, false, is_first_line, allow_multiline) {
            return BlockParseOutcome::Invalid;
        }
        append_folded_flow_segment(&mut out, segment, &mut empty_run);
        had_comment = inline_comment;
        lines.next();
    }

    if out.is_empty() {
        BlockParseOutcome::Empty
    } else {
        BlockParseOutcome::Value(out)
    }
}

fn match_top_level_skill_key(line: &str) -> Option<(&str, &str)> {
    if line.starts_with(' ') || line.starts_with('\t') || line.starts_with('#') {
        return None;
    }
    for key in ["name", "description"] {
        if let Some(after_key) = line.strip_prefix(key)
            && let Some(after_colon) = after_key.strip_prefix(':')
            && (after_colon.is_empty()
                || after_colon.starts_with(' ')
                || after_colon.starts_with('\t'))
        {
            return Some((key, after_colon));
        }
    }
    None
}

const MAX_FRONTMATTER_SKIP_DEPTH: usize = 64;

fn strip_yaml_node_properties(mut rest: &str) -> Option<&str> {
    loop {
        rest = rest.trim_start_matches([' ', '\t']);
        if let Some(after_open) = rest.strip_prefix("!<") {
            let close = after_open.find('>')?;
            if close == 0 {
                return None;
            }
            let after = &after_open[close + 1..];
            if !after.is_empty() && !after.starts_with([' ', '\t']) {
                return None;
            }
            rest = after;
        } else if rest.starts_with(['&', '!']) {
            let end = rest.find([' ', '\t']).unwrap_or(rest.len());
            let token = &rest[..end];
            if token == "&" || token.contains(['[', ']', '{', '}', ',', '"', '\'', '|', '>']) {
                return None;
            }
            rest = &rest[end..];
        } else {
            return Some(rest);
        }
    }
}

fn scan_yaml_delimited_line(
    line: &str,
    flow_stack: &mut Vec<u8>,
    quote: &mut Option<char>,
) -> Result<(), ()> {
    let bytes = line.as_bytes();
    let mut idx = 0;
    let mut escaped = false;
    let mut prev: Option<u8> = None;
    let mut in_plain = false;
    while idx < bytes.len() {
        let b = bytes[idx];
        match *quote {
            Some('"') => {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    *quote = None;
                }
            }
            Some('\'') => {
                if b == b'\'' {
                    if bytes.get(idx + 1) == Some(&b'\'') {
                        idx += 2;
                        prev = Some(b'\'');
                        continue;
                    }
                    *quote = None;
                }
            }
            Some(_) => return Err(()),
            None => {
                if b == b'#' && matches!(prev, None | Some(b' ' | b'\t')) {
                    break;
                }
                if flow_stack.is_empty() && in_plain {
                    if b == b' ' || b == b'\t' {
                        in_plain = false;
                    }
                    prev = Some(b);
                    idx += 1;
                    continue;
                }
                if b == b'[' || b == b'{' {
                    if flow_stack.len() >= MAX_FRONTMATTER_SKIP_DEPTH {
                        return Err(());
                    }
                    flow_stack.push(b);
                } else if b == b']' || b == b'}' {
                    let expected = if b == b']' { b'[' } else { b'{' };
                    if flow_stack.pop() != Some(expected) {
                        return Err(());
                    }
                } else if (b == b'"' || b == b'\'')
                    && matches!(prev, None | Some(b' ' | b'\t' | b'[' | b'{' | b',' | b':'))
                {
                    *quote = Some(b as char);
                } else if flow_stack.is_empty() && b != b' ' && b != b'\t' {
                    in_plain = true;
                }
            }
        }
        prev = Some(b);
        idx += 1;
    }
    Ok(())
}

fn skip_yaml_delimited_value<'a>(
    first_rest: &str,
    lines: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
) -> bool {
    let mut flow_stack = Vec::new();
    let mut quote: Option<char> = None;
    if scan_yaml_delimited_line(first_rest, &mut flow_stack, &mut quote).is_err() {
        return false;
    }
    while !flow_stack.is_empty() || quote.is_some() {
        let Some(raw_line) = lines.next() else {
            return false;
        };
        let line = strip_line_ending_lf(raw_line);
        if scan_yaml_delimited_line(line, &mut flow_stack, &mut quote).is_err() {
            return false;
        }
    }
    true
}

fn skip_yaml_block_scalar_body<'a>(
    lines: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
    parent_indent: usize,
    explicit_indent: Option<usize>,
) {
    let mut block_indent = explicit_indent.map(|n| parent_indent + n);
    while let Some(&raw_line) = lines.peek() {
        let line = strip_line_ending_lf(raw_line);
        if line.trim_matches(' ').is_empty() {
            lines.next();
            continue;
        }
        let spaces = leading_space_count(line);
        if spaces == 0 && line.starts_with('\t') {
            lines.next();
            continue;
        }
        let indent = match block_indent {
            Some(existing) => existing,
            None if spaces > parent_indent => {
                block_indent = Some(spaces);
                spaces
            }
            None => break,
        };
        if spaces < indent {
            break;
        }
        lines.next();
    }
}

fn find_unquoted_mapping_colon(line: &str) -> Option<&str> {
    let bytes = line.as_bytes();
    let mut prev: Option<u8> = None;
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'#' && matches!(prev, None | Some(b' ' | b'\t')) {
            return None;
        }
        if b == b':' && matches!(bytes.get(idx + 1), None | Some(b' ' | b'\t')) {
            return Some(&line[idx + 1..]);
        }
        prev = Some(b);
    }
    None
}

fn skip_yaml_indented_lines<'a>(
    parent_indent: usize,
    lines: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
    depth: usize,
) -> bool {
    while let Some(&raw_line) = lines.peek() {
        let line = strip_line_ending_lf(raw_line);
        if line.trim_matches(' ').is_empty() {
            lines.next();
            continue;
        }
        let spaces = leading_space_count(line);
        if spaces <= parent_indent && !(parent_indent == 0 && line.starts_with('\t')) {
            break;
        }
        lines.next();
        let trimmed = line[spaces..].trim_start_matches('\t');
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if !skip_yaml_nested_line(trimmed, spaces, lines, depth + 1) {
            return false;
        }
    }
    true
}

fn skip_yaml_value_after_colon<'a>(
    after_colon: &str,
    parent_indent: usize,
    lines: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
    depth: usize,
) -> bool {
    if depth >= MAX_FRONTMATTER_SKIP_DEPTH {
        return false;
    }
    let Some(rest) = strip_yaml_node_properties(after_colon) else {
        return false;
    };
    if rest.starts_with(['>', '|']) {
        if let Some((_, explicit_indent)) = parse_yaml_block_scalar_header(rest) {
            skip_yaml_block_scalar_body(lines, parent_indent, explicit_indent);
            return true;
        }
        return skip_yaml_indented_lines(parent_indent, lines, depth);
    }
    if rest.starts_with(['"', '\'', '[', '{']) {
        return skip_yaml_delimited_value(rest, lines);
    }
    skip_yaml_indented_lines(parent_indent, lines, depth)
}

fn skip_failed_target_value<'a>(
    after_colon: &str,
    rest: &str,
    lines: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
) -> bool {
    if rest.starts_with(['"', '\'', '[', '{', '&', '!']) {
        skip_yaml_value_after_colon(after_colon, 0, lines, 0)
    } else {
        skip_yaml_indented_lines(0, lines, 0)
    }
}

fn skip_yaml_nested_line<'a>(
    mut trimmed: &str,
    mut indent: usize,
    lines: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
    depth: usize,
) -> bool {
    if depth >= MAX_FRONTMATTER_SKIP_DEPTH {
        return false;
    }
    loop {
        let next = ["- ", "-\t", "? ", "?\t"]
            .into_iter()
            .find_map(|prefix| trimmed.strip_prefix(prefix));
        let Some(after) = next else {
            break;
        };
        let ws = leading_space_count(after);
        indent += 2 + ws;
        trimmed = &after[ws..];
    }
    if trimmed.is_empty() || trimmed.starts_with('#') || matches!(trimmed, "-" | "?") {
        return true;
    }
    let Some(trimmed) = strip_yaml_node_properties(trimmed) else {
        return false;
    };
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return true;
    }
    if let Some(quote) = trimmed.chars().next()
        && matches!(quote, '"' | '\'')
    {
        if let Some(end) = find_quoted_closing_index(&trimmed[1..], quote) {
            let after_quote = &trimmed[1 + end + 1..];
            let after_ws = after_quote.trim_start_matches([' ', '\t']);
            if let Some(after_colon) = after_ws.strip_prefix(':')
                && (after_colon.is_empty() || after_colon.starts_with([' ', '\t']))
            {
                return skip_yaml_value_after_colon(after_colon, indent, lines, depth + 1);
            }
        }
        return skip_yaml_delimited_value(trimmed, lines);
    }
    if trimmed.starts_with(['[', '{']) {
        return skip_yaml_delimited_value(trimmed, lines);
    }
    if trimmed.starts_with(['>', '|'])
        && let Some((_, explicit_indent)) = parse_yaml_block_scalar_header(trimmed)
    {
        skip_yaml_block_scalar_body(lines, indent, explicit_indent);
        return true;
    }
    if let Some(after_colon) = find_unquoted_mapping_colon(trimmed) {
        return skip_yaml_value_after_colon(after_colon, indent, lines, depth + 1);
    }
    true
}

fn skip_non_target_yaml_line<'a>(
    line: &str,
    lines: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
) -> bool {
    let spaces = leading_space_count(line);
    let trimmed = line[spaces..].trim_start_matches('\t');
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return true;
    }
    skip_yaml_nested_line(trimmed, spaces, lines, 0)
}

fn extract_frontmatter_header(frontmatter: &str) -> FrontmatterHeader {
    let mut header = FrontmatterHeader::default();
    if frontmatter.len() > af_skill_bundle::skill_md::MAX_FRONTMATTER_BYTES {
        header.invalid_frontmatter = true;
        return header;
    }
    let mut seen_name = false;
    let mut seen_description = false;
    let mut lines = frontmatter.split_inclusive('\n').peekable();
    while let Some(raw_line) = lines.next() {
        let line = strip_line_ending_lf(raw_line);
        let Some((key, after_colon)) = match_top_level_skill_key(line) else {
            if !skip_non_target_yaml_line(line, &mut lines) {
                header.invalid_frontmatter = true;
                return header;
            }
            continue;
        };
        if key == "name" {
            if seen_name {
                header.invalid_frontmatter = true;
                return header;
            }
            seen_name = true;
            if after_colon.starts_with('\t') {
                header.invalid_name = true;
                if !skip_yaml_value_after_colon(after_colon, 0, &mut lines, 0) {
                    header.invalid_frontmatter = true;
                    return header;
                }
                continue;
            }
            let rest = after_colon.trim_start_matches(' ');
            if rest.is_empty() || rest.starts_with('#') {
                header.invalid_name = true;
                if !skip_yaml_indented_lines(0, &mut lines, 0) {
                    header.invalid_frontmatter = true;
                    return header;
                }
                continue;
            }
            if rest.starts_with(['"', '\'']) {
                match parse_yaml_quoted_scalar(rest, &mut lines, false) {
                    QuotedParseOutcome::Value(val) => header.name = Some(val),
                    QuotedParseOutcome::InvalidValue => header.invalid_name = true,
                    QuotedParseOutcome::InvalidFrontmatter => {
                        header.invalid_frontmatter = true;
                        return header;
                    }
                }
            } else {
                match parse_yaml_plain_scalar(rest, &mut lines, false) {
                    BlockParseOutcome::Value(val) => header.name = Some(val),
                    BlockParseOutcome::Empty | BlockParseOutcome::Invalid => {
                        header.invalid_name = true;
                        if !skip_failed_target_value(after_colon, rest, &mut lines) {
                            header.invalid_frontmatter = true;
                            return header;
                        }
                    }
                }
            }
        } else {
            if seen_description {
                header.invalid_frontmatter = true;
                return header;
            }
            seen_description = true;
            if after_colon.starts_with('\t') {
                header.invalid_description = true;
                if !skip_yaml_value_after_colon(after_colon, 0, &mut lines, 0) {
                    header.invalid_frontmatter = true;
                    return header;
                }
                continue;
            }
            let rest = after_colon.trim_start_matches(' ');
            if rest.starts_with(['>', '|']) {
                let Some((folded, explicit_indent)) = parse_yaml_block_scalar_header(rest) else {
                    header.invalid_description = true;
                    if !skip_yaml_indented_lines(0, &mut lines, 0) {
                        header.invalid_frontmatter = true;
                        return header;
                    }
                    continue;
                };
                match parse_yaml_block_scalar_body(&mut lines, folded, explicit_indent) {
                    BlockParseOutcome::Empty => {}
                    BlockParseOutcome::Value(val) => header.description = Some(val),
                    BlockParseOutcome::Invalid => header.invalid_description = true,
                }
            } else if rest.starts_with(['"', '\'']) {
                match parse_yaml_quoted_scalar(rest, &mut lines, true) {
                    QuotedParseOutcome::Value(val) => header.description = Some(val),
                    QuotedParseOutcome::InvalidValue => header.invalid_description = true,
                    QuotedParseOutcome::InvalidFrontmatter => {
                        header.invalid_frontmatter = true;
                        return header;
                    }
                }
            } else {
                match parse_yaml_plain_scalar(rest, &mut lines, true) {
                    BlockParseOutcome::Empty => {}
                    BlockParseOutcome::Value(val) => header.description = Some(val),
                    BlockParseOutcome::Invalid => {
                        header.invalid_description = true;
                        if !skip_failed_target_value(after_colon, rest, &mut lines) {
                            header.invalid_frontmatter = true;
                            return header;
                        }
                    }
                }
            }
        }
    }
    header
}

fn build_local_markdown_skill(
    raw: &str,
    default_name: &str,
    name: String,
    description: String,
    body: String,
    reason: &str,
) -> Option<ResolvedAutoSkill> {
    if body.is_empty() {
        return None;
    }
    let mut hasher = Sha256::new();
    hasher.update(raw.as_bytes());
    let sha256 = format!(
        "sha256:{}",
        hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    Some(ResolvedAutoSkill {
        id: default_name.to_string(),
        version: LOCAL_SKILL_VERSION.to_string(),
        name,
        description,
        sha256,
        score: u32::MAX,
        reasons: vec![reason.to_string()],
        matched_stacks: Vec::new(),
        body_bytes: body.len(),
        instructions_md: body,
    })
}

fn parse_legacy_local_markdown_entry(
    raw: &str,
    default_name: &str,
    reason: &str,
) -> Option<ResolvedAutoSkill> {
    let normalized = raw.replace("\r\n", "\n");
    let (frontmatter, body) = if let Some(rest) = normalized.strip_prefix("---\n") {
        if let Some(end) = rest.find("\n---\n") {
            (&rest[..end], rest[end + 5..].trim().to_string())
        } else {
            ("", normalized.trim().to_string())
        }
    } else {
        ("", normalized.trim().to_string())
    };
    let (name, description) = extract_frontmatter_header(frontmatter).valid_fields();
    build_local_markdown_skill(
        raw,
        default_name,
        name.unwrap_or_else(|| default_name.to_string()),
        description.unwrap_or_default(),
        body,
        reason,
    )
}

fn parse_local_markdown_entry(
    raw: &str,
    default_name: &str,
    reason: &str,
) -> Option<ResolvedAutoSkill> {
    let (header, body) = match split_markdown_frontmatter(raw) {
        FrontmatterSplit::Closed { frontmatter, body } => {
            let header = extract_frontmatter_header(frontmatter);
            if header.invalid_frontmatter || header.invalid_name || header.invalid_description {
                return None;
            }
            (header, body.replace("\r\n", "\n").trim().to_string())
        }
        FrontmatterSplit::Unclosed => return None,
        FrontmatterSplit::None => (
            FrontmatterHeader::default(),
            raw.replace("\r\n", "\n").trim().to_string(),
        ),
    };
    let name = header.name.unwrap_or_else(|| default_name.to_string());
    let description = header.description.unwrap_or_default();
    build_local_markdown_skill(raw, default_name, name, description, body, reason)
}

struct VerifiedLocalPin {
    skill: ResolvedAutoSkill,
    source_kind: SkillPinSourceKind,
    canonical_path: PathBuf,
    raw_sha256: String,
    shadowed_sources: Vec<String>,
}

struct LocalPinFailure {
    failed_path: Option<PathBuf>,
    reason: String,
    other_candidates: Vec<String>,
}

enum LocalCandidateSlot {
    File {
        kind: SkillPinSourceKind,
        path: PathBuf,
    },
    SymlinkRoot {
        kind: SkillPinSourceKind,
        dir: &'static str,
        path: PathBuf,
    },
}

#[derive(Clone, Copy)]
enum LocalSlotFilter {
    AllWithRepo,
    UserOnly,
    DataDirOnly,
}

fn local_skill_candidate_slots(
    data_dir: &Path,
    workspace_dir: Option<&Path>,
    home_dir: Option<&Path>,
    provider: Option<SupportedProvider>,
    pin: &str,
    slot_filter: LocalSlotFilter,
) -> Vec<LocalCandidateSlot> {
    let allow_repo_slots = matches!(slot_filter, LocalSlotFilter::AllWithRepo);
    let allow_user_slots = matches!(
        slot_filter,
        LocalSlotFilter::AllWithRepo | LocalSlotFilter::UserOnly
    );
    let allow_data_dir_slots = matches!(
        slot_filter,
        LocalSlotFilter::AllWithRepo | LocalSlotFilter::DataDirOnly
    );
    let mut raw_slots = Vec::new();
    match provider {
        Some(p) => {
            if allow_repo_slots
                && let (Some(workspace_dir), Some(dir)) =
                    (workspace_dir, p.descriptor().skills.project_dir)
            {
                if has_existing_symlinked_provider_root(workspace_dir, dir) {
                    raw_slots.push(LocalCandidateSlot::SymlinkRoot {
                        kind: SkillPinSourceKind::LocalProject,
                        dir,
                        path: workspace_dir.join(dir),
                    });
                } else {
                    raw_slots.push(LocalCandidateSlot::File {
                        kind: SkillPinSourceKind::LocalProject,
                        path: workspace_dir.join(dir).join(pin).join("SKILL.md"),
                    });
                }
            }
            if allow_user_slots && let Some(home) = home_dir {
                for dir in p.descriptor().skills.user_skill_dirs() {
                    raw_slots.push(LocalCandidateSlot::File {
                        kind: SkillPinSourceKind::LocalUser,
                        path: home.join(dir).join(pin).join("SKILL.md"),
                    });
                }
            }
        }
        None => {
            if allow_repo_slots && let Some(workspace_dir) = workspace_dir {
                for (dir, _) in project_skill_dirs() {
                    if has_existing_symlinked_provider_root(workspace_dir, dir) {
                        raw_slots.push(LocalCandidateSlot::SymlinkRoot {
                            kind: SkillPinSourceKind::LocalProject,
                            dir,
                            path: workspace_dir.join(dir),
                        });
                    } else {
                        raw_slots.push(LocalCandidateSlot::File {
                            kind: SkillPinSourceKind::LocalProject,
                            path: workspace_dir.join(dir).join(pin).join("SKILL.md"),
                        });
                    }
                }
            }
            if allow_user_slots && let Some(home) = home_dir {
                for (dir, _) in user_skill_dirs() {
                    raw_slots.push(LocalCandidateSlot::File {
                        kind: SkillPinSourceKind::LocalUser,
                        path: home.join(dir).join(pin).join("SKILL.md"),
                    });
                }
            }
        }
    }
    if allow_repo_slots && let Some(workspace_dir) = workspace_dir {
        raw_slots.push(LocalCandidateSlot::File {
            kind: SkillPinSourceKind::LocalSharedProject,
            path: workspace_dir
                .join(SHARED_PROJECT_SKILLS_DIR)
                .join(pin)
                .join("SKILL.md"),
        });
    }
    if allow_data_dir_slots {
        raw_slots.push(LocalCandidateSlot::File {
            kind: SkillPinSourceKind::LocalDataDir,
            path: data_dir.join("skills").join(pin).join("SKILL.md"),
        });
    }
    if allow_repo_slots && let (Some(workspace_dir), Some(p)) = (workspace_dir, provider) {
        let primary_dir = p.descriptor().skills.project_dir;
        for (dir, _) in project_skill_dirs() {
            if Some(dir) != primary_dir {
                if has_existing_symlinked_provider_root(workspace_dir, dir) {
                    raw_slots.push(LocalCandidateSlot::SymlinkRoot {
                        kind: SkillPinSourceKind::LocalCrossProviderProject,
                        dir,
                        path: workspace_dir.join(dir),
                    });
                } else {
                    raw_slots.push(LocalCandidateSlot::File {
                        kind: SkillPinSourceKind::LocalCrossProviderProject,
                        path: workspace_dir.join(dir).join(pin).join("SKILL.md"),
                    });
                }
            }
        }
    }
    let mut seen_paths = HashSet::new();
    let mut seen_symlink_roots = HashSet::new();
    let mut deduped = Vec::new();
    for slot in raw_slots {
        match slot {
            LocalCandidateSlot::File { kind, path } => {
                let key = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
                if seen_paths.insert(key) {
                    deduped.push(LocalCandidateSlot::File { kind, path });
                }
            }
            LocalCandidateSlot::SymlinkRoot { kind, dir, path } => {
                if seen_symlink_roots.insert((kind.as_str(), dir)) {
                    deduped.push(LocalCandidateSlot::SymlinkRoot { kind, dir, path });
                }
            }
        }
    }
    deduped
}

fn describe_other_local_slots(
    slots: &[LocalCandidateSlot],
    skip_index: Option<usize>,
) -> Vec<String> {
    let mut out = Vec::new();
    for (idx, slot) in slots.iter().enumerate() {
        if skip_index == Some(idx) {
            continue;
        }
        match slot {
            LocalCandidateSlot::File { kind, path } => match fs::symlink_metadata(path) {
                Ok(_) => {
                    let display = fs::canonicalize(path)
                        .unwrap_or_else(|_| path.clone())
                        .display()
                        .to_string();
                    out.push(format!("{}:{display}", kind.as_str()));
                }
                Err(err) if err.kind() == ErrorKind::NotFound => {}
                Err(err) => {
                    out.push(format!(
                        "{}:{} (stat_error:{:?})",
                        kind.as_str(),
                        path.display(),
                        err.kind()
                    ));
                }
            },
            LocalCandidateSlot::SymlinkRoot { kind, dir, .. } => {
                out.push(format!("{}:{dir} (symlink_root_skipped)", kind.as_str()));
            }
        }
    }
    out
}

fn inspect_local_skill_candidates(
    data_dir: &Path,
    workspace_dir: &Path,
    home_dir: Option<&Path>,
    provider: Option<SupportedProvider>,
    pin: &str,
) -> Vec<String> {
    if !crate::slash_skill::is_safe_skill_slug(pin) {
        return Vec::new();
    }
    let slots = local_skill_candidate_slots(
        data_dir,
        Some(workspace_dir),
        home_dir,
        provider,
        pin,
        LocalSlotFilter::AllWithRepo,
    );
    describe_other_local_slots(&slots, None)
}

fn approved_project_pin_metadata(
    project_context: Option<&ProjectSkillCatalogContext>,
    pin: &str,
) -> Option<String> {
    let ctx = project_context?;
    let snapshot = project_skill_trust::allowed_catalog_snapshot(
        &ctx.data_dir,
        &ctx.project_id,
        &ctx.project_root,
    )
    .ok()?;
    snapshot
        .pins
        .into_iter()
        .find(|item| item.approval.slug == pin)
        .map(|item| {
            format!(
                "{}:{}@{}",
                project_skill_trust::PROJECT_APPROVED_CATALOG_SOURCE,
                item.approval.slug,
                item.version
            )
        })
}

struct ApprovedProjectPinMatch {
    skill: ResolvedAutoSkill,
    binding: project_skill_trust::ProjectSkillApprovalBinding,
    pin: project_skill_trust::ApprovedProjectSkillPin,
}

enum ApprovedProjectPinLookup {
    Found(Box<ApprovedProjectPinMatch>),
    NotApproved,
    VerifyFailed(&'static str),
    SnapshotFailed(&'static str),
}

fn has_repo_skill_slot(workspace_dir: Option<&Path>, pin: &str) -> bool {
    let Some(workspace_dir) = workspace_dir else {
        return false;
    };
    if !crate::slash_skill::is_safe_skill_slug(pin) {
        return false;
    }
    for (dir, _) in project_skill_dirs()
        .into_iter()
        .chain([(SHARED_PROJECT_SKILLS_DIR, "")])
    {
        if has_existing_symlinked_provider_root(workspace_dir, dir) {
            return true;
        }
        let path = workspace_dir.join(dir).join(pin).join("SKILL.md");
        match fs::symlink_metadata(&path) {
            Ok(_) => return true,
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(_) => return true,
        }
    }
    false
}

fn resolve_approved_project_pinned_skill(
    project_context: Option<&ProjectSkillCatalogContext>,
    pin: &str,
) -> ApprovedProjectPinLookup {
    let Some(ctx) = project_context else {
        return ApprovedProjectPinLookup::NotApproved;
    };
    if !crate::slash_skill::is_safe_skill_slug(pin) {
        return ApprovedProjectPinLookup::NotApproved;
    }
    let snapshot = match project_skill_trust::allowed_catalog_snapshot(
        &ctx.data_dir,
        &ctx.project_id,
        &ctx.project_root,
    ) {
        Ok(snapshot) => snapshot,
        Err(err) => {
            return ApprovedProjectPinLookup::SnapshotFailed(
                project_skill_trust::project_verify_error_reason(err),
            );
        }
    };
    let Some(approved_pin) = snapshot
        .pins
        .into_iter()
        .find(|item| item.approval.slug == pin)
    else {
        return ApprovedProjectPinLookup::NotApproved;
    };
    let bytes = match project_skill_trust::verify_and_read_project_skill_file(
        &snapshot.binding,
        &approved_pin,
        "SKILL.md",
    ) {
        Ok(bytes) => bytes,
        Err(err) => {
            return ApprovedProjectPinLookup::VerifyFailed(
                project_skill_trust::project_verify_error_reason(err),
            );
        }
    };
    let Ok(raw) = String::from_utf8(bytes) else {
        return ApprovedProjectPinLookup::VerifyFailed("project_skills_excluded_security");
    };
    let Some(mut parsed) =
        parse_local_markdown_entry(&raw, &approved_pin.approval.slug, "owner_pin")
    else {
        return ApprovedProjectPinLookup::VerifyFailed("project_skills_reapproval_required");
    };
    parsed.version = approved_pin.version.clone();
    parsed.reasons.push(format!(
        "source:{}",
        project_skill_trust::PROJECT_APPROVED_CATALOG_SOURCE
    ));
    ApprovedProjectPinLookup::Found(Box::new(ApprovedProjectPinMatch {
        skill: parsed,
        binding: snapshot.binding,
        pin: approved_pin,
    }))
}

fn resolve_local_pinned_skill_detailed(
    data_dir: &Path,
    workspace_dir: Option<&Path>,
    home_dir: Option<&Path>,
    provider: Option<SupportedProvider>,
    pin: &str,
    slot_filter: LocalSlotFilter,
) -> Result<VerifiedLocalPin, LocalPinFailure> {
    if !crate::slash_skill::is_safe_skill_slug(pin) {
        return Err(LocalPinFailure {
            failed_path: None,
            reason: "invalid_skill_slug".to_string(),
            other_candidates: Vec::new(),
        });
    }
    let slots = local_skill_candidate_slots(
        data_dir,
        workspace_dir,
        home_dir,
        provider,
        pin,
        slot_filter,
    );
    let max_bytes = (af_skill_bundle::skill_md::MAX_SKILL_BODY_BYTES
        + af_skill_bundle::skill_md::MAX_FRONTMATTER_BYTES) as u64;
    for (idx, slot) in slots.iter().enumerate() {
        let (kind, path) = match slot {
            LocalCandidateSlot::SymlinkRoot { path, .. } => {
                return Err(LocalPinFailure {
                    failed_path: Some(path.clone()),
                    reason: "symlink_root_skipped".to_string(),
                    other_candidates: describe_other_local_slots(&slots, Some(idx)),
                });
            }
            LocalCandidateSlot::File { kind, path } => (kind, path),
        };
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(err) => {
                return Err(LocalPinFailure {
                    failed_path: Some(path.clone()),
                    reason: format!("stat_error:{:?}", err.kind()),
                    other_candidates: describe_other_local_slots(&slots, Some(idx)),
                });
            }
        };
        if meta.file_type().is_symlink() {
            return Err(LocalPinFailure {
                failed_path: Some(path.clone()),
                reason: "symlink_rejected".to_string(),
                other_candidates: describe_other_local_slots(&slots, Some(idx)),
            });
        }
        if !meta.is_file() {
            return Err(LocalPinFailure {
                failed_path: Some(path.clone()),
                reason: "not_regular_file".to_string(),
                other_candidates: describe_other_local_slots(&slots, Some(idx)),
            });
        }
        let raw = match read_utf8_no_follow_ancestors(path, max_bytes) {
            Ok(raw) => raw,
            Err(err) => {
                return Err(LocalPinFailure {
                    failed_path: Some(path.clone()),
                    reason: format!("read_error:{err}"),
                    other_candidates: describe_other_local_slots(&slots, Some(idx)),
                });
            }
        };
        let Some(mut parsed) = parse_legacy_local_markdown_entry(&raw, pin, "owner_pin") else {
            return Err(LocalPinFailure {
                failed_path: Some(path.clone()),
                reason: "empty_body".to_string(),
                other_candidates: describe_other_local_slots(&slots, Some(idx)),
            });
        };
        let canonical_path = match fs::canonicalize(path) {
            Ok(canon) => canon,
            Err(err) => {
                return Err(LocalPinFailure {
                    failed_path: Some(path.clone()),
                    reason: format!("canonicalize_error:{:?}", err.kind()),
                    other_candidates: describe_other_local_slots(&slots, Some(idx)),
                });
            }
        };
        let raw_sha256 = parsed.sha256.clone();
        let shadowed_sources = describe_other_local_slots(&slots, Some(idx));
        parsed.reasons.push(format!("source:{}", kind.as_str()));
        if !shadowed_sources.is_empty() {
            parsed.reasons.push("collision:shadowed_local".to_string());
        }
        return Ok(VerifiedLocalPin {
            skill: parsed,
            source_kind: *kind,
            canonical_path,
            raw_sha256,
            shadowed_sources,
        });
    }
    Err(LocalPinFailure {
        failed_path: None,
        reason: "pin_not_found".to_string(),
        other_candidates: Vec::new(),
    })
}

#[cfg(test)]
fn resolve_local_pinned_skill(
    data_dir: &Path,
    workspace_dir: &Path,
    home_dir: Option<&Path>,
    provider: Option<SupportedProvider>,
    pin: &str,
) -> Option<ResolvedAutoSkill> {
    resolve_local_pinned_skill_detailed(
        data_dir,
        Some(workspace_dir),
        home_dir,
        provider,
        pin,
        LocalSlotFilter::AllWithRepo,
    )
    .ok()
    .map(|resolved| resolved.skill)
}

fn has_existing_symlinked_provider_root(base: &Path, rel_dir: &str) -> bool {
    let rel = Path::new(rel_dir);
    for provider in SupportedProvider::ALL {
        for root_dir in provider.descriptor().settings_dirs() {
            if let Ok(rest) = rel.strip_prefix(root_dir) {
                let mut current = base.to_path_buf();
                for component in Path::new(root_dir).components().chain(rest.components()) {
                    current.push(component);
                    if let Ok(meta) = fs::symlink_metadata(&current)
                        && (meta.file_type().is_symlink() || !meta.is_dir())
                    {
                        return true;
                    }
                }
            }
        }
    }
    false
}

pub fn resolve_local_slash_command_for_provider(
    workspace_dir: Option<&Path>,
    home_dir: Option<&Path>,
    provider: SupportedProvider,
    command_name: &str,
) -> Option<ResolvedAutoSkill> {
    if !crate::slash_skill::is_safe_slash_command_name(command_name) {
        return None;
    }
    let mut rel_path = PathBuf::new();
    let segments: Vec<&str> = command_name.split(':').collect();
    for (idx, seg) in segments.iter().enumerate() {
        if idx + 1 == segments.len() {
            rel_path.push(format!("{seg}.md"));
        } else {
            rel_path.push(seg);
        }
    }
    let max_bytes = MAX_AUTO_SKILLS_PROMPT_BYTES as u64;
    if let Some(ws) = workspace_dir {
        for dir in provider.descriptor().skills.project_command_dirs {
            if has_existing_symlinked_provider_root(ws, dir) {
                continue;
            }
            let path = ws.join(dir).join(&rel_path);
            match fs::symlink_metadata(&path) {
                Ok(_) => {
                    let Ok(raw) = read_utf8_no_follow_ancestors(&path, max_bytes) else {
                        return None;
                    };
                    return parse_legacy_local_markdown_entry(&raw, command_name, "slash_command");
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return None,
            }
        }
    }
    if let Some(home) = home_dir {
        for dir in provider.descriptor().skills.user_command_dirs {
            let path = home.join(dir).join(&rel_path);
            match fs::symlink_metadata(&path) {
                Ok(_) => {
                    let Ok(raw) = read_utf8_no_follow_ancestors(&path, max_bytes) else {
                        return None;
                    };
                    return parse_legacy_local_markdown_entry(&raw, command_name, "slash_command");
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return None,
            }
        }
    }
    None
}

#[cfg(any(test, feature = "test-support"))]
pub fn resolve_workspace_auto_skills_injection_with_class_b_off(
    data_dir: &Path,
    workspace_dir: &Path,
    policy: &AutoSkillsPolicy,
    class_b_off: bool,
) -> Option<AutoSkillsInjection> {
    resolve_workspace_auto_skills_injection_with_mode(
        data_dir,
        workspace_dir,
        policy,
        class_b_off,
        &SkillDeliveryMode::InlineBody,
    )
}

/// Resolves stack-matched embedded skills using the selected `SkillDeliveryMode` (`StagedIndex` or `InlineBody`) and Class B toggle.
#[cfg(any(test, feature = "test-support"))]
pub fn resolve_workspace_auto_skills_injection_with_mode(
    data_dir: &Path,
    workspace_dir: &Path,
    policy: &AutoSkillsPolicy,
    class_b_off: bool,
    delivery_mode: &SkillDeliveryMode,
) -> Option<AutoSkillsInjection> {
    resolve_workspace_auto_skills_injection_for_provider(
        data_dir,
        workspace_dir,
        None,
        None,
        policy,
        class_b_off,
        delivery_mode,
    )
}

#[derive(Clone, Copy)]
pub enum SkillWorkspace<'a> {
    Project(&'a Path),
    Global,
    Unavailable,
}

pub struct SkillsInjectionRequest<'a> {
    pub data_dir: &'a Path,
    pub workspace: SkillWorkspace<'a>,
    pub home_dir: Option<&'a Path>,
    pub provider: Option<SupportedProvider>,
    pub policy: &'a AutoSkillsPolicy,
    pub class_b_off: bool,
    pub delivery_mode: &'a SkillDeliveryMode,
    pub project_context: Option<&'a ProjectSkillCatalogContext>,
}

#[cfg(any(test, feature = "test-support"))]
pub fn resolve_workspace_auto_skills_injection_for_provider(
    data_dir: &Path,
    workspace_dir: &Path,
    home_dir: Option<&Path>,
    provider: Option<SupportedProvider>,
    policy: &AutoSkillsPolicy,
    class_b_off: bool,
    delivery_mode: &SkillDeliveryMode,
) -> Option<AutoSkillsInjection> {
    resolve_skills_injection_for_provider_inner(
        SkillsInjectionRequest {
            data_dir,
            workspace: SkillWorkspace::Project(workspace_dir),
            home_dir,
            provider,
            policy,
            class_b_off,
            delivery_mode,
            project_context: None,
        },
        true,
    )
}

pub fn resolve_required_skills_injection_for_provider(
    data_dir: &Path,
    workspace_dir: &Path,
    home_dir: Option<&Path>,
    provider: Option<SupportedProvider>,
    policy: &AutoSkillsPolicy,
    class_b_off: bool,
    delivery_mode: &SkillDeliveryMode,
) -> Option<AutoSkillsInjection> {
    resolve_required_skills_for_turn(
        data_dir,
        SkillWorkspace::Project(workspace_dir),
        home_dir,
        provider,
        policy,
        class_b_off,
        delivery_mode,
    )
}

pub fn resolve_required_skills_for_turn(
    data_dir: &Path,
    workspace: SkillWorkspace<'_>,
    home_dir: Option<&Path>,
    provider: Option<SupportedProvider>,
    policy: &AutoSkillsPolicy,
    class_b_off: bool,
    delivery_mode: &SkillDeliveryMode,
) -> Option<AutoSkillsInjection> {
    resolve_required_skills_for_turn_with_project(SkillsInjectionRequest {
        data_dir,
        workspace,
        home_dir,
        provider,
        policy,
        class_b_off,
        delivery_mode,
        project_context: None,
    })
}

pub fn resolve_required_skills_for_turn_with_project(
    req: SkillsInjectionRequest<'_>,
) -> Option<AutoSkillsInjection> {
    resolve_skills_injection_for_provider_inner(req, false)
}

fn resolve_skills_injection_for_provider_inner(
    req: SkillsInjectionRequest<'_>,
    include_auto_recommendations: bool,
) -> Option<AutoSkillsInjection> {
    let SkillsInjectionRequest {
        data_dir,
        workspace,
        home_dir,
        provider,
        policy,
        class_b_off,
        delivery_mode,
        project_context,
    } = req;
    if class_b_off {
        return None;
    }
    let has_requested_auto = include_auto_recommendations && policy.enabled;
    if (!has_requested_auto && policy.pinned_skill_ids.is_empty()) || policy.byte_budget == 0 {
        return None;
    }
    let workspace_dir = match workspace {
        SkillWorkspace::Project(path) => {
            if is_symlink_path(path).unwrap_or(true) || !path.is_dir() {
                return None;
            }
            Some(path)
        }
        SkillWorkspace::Global | SkillWorkspace::Unavailable => None,
    };
    let auto_workspace = workspace_dir.filter(|_| include_auto_recommendations);
    let releases = reviewed_releases().ok()?;
    let skill_choices = if !include_auto_recommendations {
        read_skill_source_choices(data_dir, project_context.map(|ctx| ctx.project_id.as_str()))
    } else {
        SkillSourceChoices::default()
    };

    let mut seen_ids = HashSet::new();
    let mut candidate_skills: Vec<ResolvedAutoSkill> = Vec::new();
    let mut candidate_receipts: Vec<LoadedSkillReceiptEntry> = Vec::new();
    let mut pin_diagnostics: Vec<SkillPinDiagnostic> = Vec::new();
    let mut local_pin_sources: BTreeMap<String, VerifiedLocalPin> = BTreeMap::new();
    let mut approved_project_pins: ApprovedProjectPins = BTreeMap::new();

    for raw_pin in &policy.pinned_skill_ids {
        let pin = raw_pin.trim();
        if pin.is_empty() || !seen_ids.insert(pin) {
            continue;
        }
        let resolved = if let Some(found) = releases
            .iter()
            .rev()
            .find(|r| !r.release.revoked && !r.release.purged && r.id == pin)
        {
            let product_source_label =
                format!("embedded_reviewed:{}@{}", found.id, found.release.version);
            let mut override_resolved: Option<ResolvedAutoSkill> = None;
            let mut override_failed = false;
            let mut fallback_notes: Vec<String> = Vec::new();
            let can_override = !include_auto_recommendations
                && !found
                    .id
                    .eq_ignore_ascii_case(MANDATORY_CODING_PRINCIPLES_SKILL_ID);
            if can_override {
                let project_lookup = if skill_choices.project_choice_for(pin) == Some("project") {
                    Some(resolve_approved_project_pinned_skill(project_context, pin))
                } else {
                    None
                };
                let project_match = match project_lookup {
                    Some(ApprovedProjectPinLookup::Found(matched)) => Some(matched),
                    Some(ApprovedProjectPinLookup::VerifyFailed(reason)) => {
                        pin_diagnostics.push(SkillPinDiagnostic {
                            slug: pin.to_string(),
                            status: "failed".to_string(),
                            selected_source: None,
                            selected_path: None,
                            shadowed_sources: vec![product_source_label.clone()],
                            delivery_channel: None,
                            reason: reason.to_string(),
                        });
                        override_failed = true;
                        None
                    }
                    Some(
                        ApprovedProjectPinLookup::NotApproved
                        | ApprovedProjectPinLookup::SnapshotFailed(_),
                    )
                    | None => None,
                };
                if !override_failed {
                    let user_match = if project_match.is_none()
                        && skill_choices.global_choice_for(pin) == Some("user")
                    {
                        match resolve_user_skill_override(data_dir, home_dir, provider, pin) {
                            Ok(opt) => opt,
                            Err(failure) => {
                                fallback_notes
                                    .push(format!("user_override_rejected:{}", failure.reason));
                                None
                            }
                        }
                    } else {
                        None
                    };
                    match resolve_effective_skill_source(
                        &skill_choices,
                        pin,
                        project_match.is_some(),
                        user_match.is_some(),
                    ) {
                        SkillSourceChoice::Project => {
                            if let Some(matched) = project_match {
                                let ApprovedProjectPinMatch {
                                    skill,
                                    binding,
                                    pin: approved_pin,
                                } = *matched;
                                pin_diagnostics.push(SkillPinDiagnostic {
                                    slug: pin.to_string(),
                                    status: "collision_resolved".to_string(),
                                    selected_source: Some(format!(
                                        "{}:{}@{}",
                                        project_skill_trust::PROJECT_APPROVED_CATALOG_SOURCE,
                                        approved_pin.approval.slug,
                                        approved_pin.version
                                    )),
                                    selected_path: None,
                                    shadowed_sources: vec![product_source_label.clone()],
                                    delivery_channel: None,
                                    reason: "project_override_selected".to_string(),
                                });
                                approved_project_pins
                                    .insert(skill.id.clone(), (binding, approved_pin));
                                override_resolved = Some(skill);
                            }
                        }
                        SkillSourceChoice::User => {
                            if let Some(local) = user_match {
                                let mut shadowed_sources = vec![product_source_label.clone()];
                                shadowed_sources.extend(local.shadowed_sources.iter().cloned());
                                let canon_display = local.canonical_path.display().to_string();
                                pin_diagnostics.push(SkillPinDiagnostic {
                                    slug: pin.to_string(),
                                    status: "collision_resolved".to_string(),
                                    selected_source: Some(format!(
                                        "{}:{canon_display}",
                                        local.source_kind.as_str()
                                    )),
                                    selected_path: Some(canon_display),
                                    shadowed_sources,
                                    delivery_channel: None,
                                    reason: "user_override_selected".to_string(),
                                });
                                let skill = local.skill.clone();
                                local_pin_sources.insert(pin.to_string(), local);
                                override_resolved = Some(skill);
                            }
                        }
                        SkillSourceChoice::Product => {}
                    }
                }
            }
            if override_failed {
                continue;
            }
            if let Some(skill) = override_resolved {
                skill
            } else {
                let mut shadowed_sources = if let Some(workspace_dir) = auto_workspace {
                    inspect_local_skill_candidates(data_dir, workspace_dir, home_dir, provider, pin)
                } else {
                    Vec::new()
                };
                shadowed_sources.extend(fallback_notes);
                let mut reasons = vec![
                    "owner_pin".to_string(),
                    "source:embedded_reviewed".to_string(),
                ];
                let (status, reason) = if shadowed_sources.is_empty() {
                    ("selected", "embedded_reviewed_owner_pin")
                } else {
                    reasons.push("collision:shadowed_local".to_string());
                    (
                        "collision_resolved",
                        "embedded_reviewed_precedence_over_local",
                    )
                };
                pin_diagnostics.push(SkillPinDiagnostic {
                    slug: pin.to_string(),
                    status: status.to_string(),
                    selected_source: Some(product_source_label),
                    selected_path: None,
                    shadowed_sources,
                    delivery_channel: None,
                    reason: reason.to_string(),
                });
                ResolvedAutoSkill {
                    id: found.id.clone(),
                    version: found.release.version.clone(),
                    name: found.parsed.name.clone(),
                    description: found.parsed.description.clone(),
                    sha256: found.release.tree.sha256.clone(),
                    score: u32::MAX,
                    reasons,
                    matched_stacks: Vec::new(),
                    body_bytes: found.parsed.body_bytes,
                    instructions_md: found.parsed.instructions_md.clone(),
                }
            }
        } else if let Some(inactive) = releases.iter().rev().find(|r| r.id == pin) {
            let shadowed_sources = if let Some(workspace_dir) = auto_workspace {
                inspect_local_skill_candidates(data_dir, workspace_dir, home_dir, provider, pin)
            } else {
                Vec::new()
            };
            let reason = if inactive.release.purged {
                "embedded_release_purged"
            } else {
                "embedded_release_revoked"
            };
            pin_diagnostics.push(SkillPinDiagnostic {
                slug: pin.to_string(),
                status: "failed".to_string(),
                selected_source: None,
                selected_path: None,
                shadowed_sources,
                delivery_channel: None,
                reason: reason.to_string(),
            });
            continue;
        } else if matches!(workspace, SkillWorkspace::Unavailable) {
            pin_diagnostics.push(SkillPinDiagnostic {
                slug: pin.to_string(),
                status: "failed".to_string(),
                selected_source: None,
                selected_path: None,
                shadowed_sources: Vec::new(),
                delivery_channel: None,
                reason: "workspace_unavailable".to_string(),
            });
            continue;
        } else if !include_auto_recommendations {
            match resolve_local_pinned_skill_detailed(
                data_dir,
                workspace_dir,
                home_dir,
                provider,
                pin,
                LocalSlotFilter::UserOnly,
            ) {
                Ok(local) => {
                    let mut shadowed_sources = local.shadowed_sources.clone();
                    if let Some(approved_meta) = approved_project_pin_metadata(project_context, pin)
                    {
                        shadowed_sources.push(approved_meta);
                    }
                    let data_dir_slots = local_skill_candidate_slots(
                        data_dir,
                        workspace_dir,
                        home_dir,
                        provider,
                        pin,
                        LocalSlotFilter::DataDirOnly,
                    );
                    shadowed_sources.extend(describe_other_local_slots(&data_dir_slots, None));
                    let status = if shadowed_sources.is_empty() {
                        "selected"
                    } else {
                        "collision_resolved"
                    };
                    let reason = if shadowed_sources.is_empty() {
                        "local_only"
                    } else {
                        "local_precedence_selected"
                    };
                    let canon_display = local.canonical_path.display().to_string();
                    pin_diagnostics.push(SkillPinDiagnostic {
                        slug: pin.to_string(),
                        status: status.to_string(),
                        selected_source: Some(format!(
                            "{}:{canon_display}",
                            local.source_kind.as_str()
                        )),
                        selected_path: Some(canon_display),
                        shadowed_sources,
                        delivery_channel: None,
                        reason: reason.to_string(),
                    });
                    let skill = local.skill.clone();
                    local_pin_sources.insert(pin.to_string(), local);
                    skill
                }
                Err(user_failure) if user_failure.reason != "pin_not_found" => {
                    pin_diagnostics.push(SkillPinDiagnostic {
                        slug: pin.to_string(),
                        status: "failed".to_string(),
                        selected_source: None,
                        selected_path: user_failure.failed_path.map(|p| p.display().to_string()),
                        shadowed_sources: user_failure.other_candidates,
                        delivery_channel: None,
                        reason: user_failure.reason,
                    });
                    continue;
                }
                Err(_) => match resolve_approved_project_pinned_skill(project_context, pin) {
                    ApprovedProjectPinLookup::Found(matched) => {
                        let ApprovedProjectPinMatch {
                            skill,
                            binding,
                            pin: approved_pin,
                        } = *matched;
                        let data_dir_slots = local_skill_candidate_slots(
                            data_dir,
                            workspace_dir,
                            home_dir,
                            provider,
                            pin,
                            LocalSlotFilter::DataDirOnly,
                        );
                        let shadowed_sources = describe_other_local_slots(&data_dir_slots, None);
                        let (status, reason) = if shadowed_sources.is_empty() {
                            ("selected", "project_approved_owner_pin")
                        } else {
                            (
                                "collision_resolved",
                                "project_approved_precedence_over_data_dir",
                            )
                        };
                        pin_diagnostics.push(SkillPinDiagnostic {
                            slug: pin.to_string(),
                            status: status.to_string(),
                            selected_source: Some(format!(
                                "{}:{}@{}",
                                project_skill_trust::PROJECT_APPROVED_CATALOG_SOURCE,
                                approved_pin.approval.slug,
                                approved_pin.version
                            )),
                            selected_path: None,
                            shadowed_sources,
                            delivery_channel: None,
                            reason: reason.to_string(),
                        });
                        approved_project_pins.insert(skill.id.clone(), (binding, approved_pin));
                        skill
                    }
                    ApprovedProjectPinLookup::VerifyFailed(reason) => {
                        pin_diagnostics.push(SkillPinDiagnostic {
                            slug: pin.to_string(),
                            status: "failed".to_string(),
                            selected_source: None,
                            selected_path: None,
                            shadowed_sources: Vec::new(),
                            delivery_channel: None,
                            reason: reason.to_string(),
                        });
                        continue;
                    }
                    lookup @ (ApprovedProjectPinLookup::NotApproved
                    | ApprovedProjectPinLookup::SnapshotFailed(_)) => {
                        match resolve_local_pinned_skill_detailed(
                            data_dir,
                            workspace_dir,
                            home_dir,
                            provider,
                            pin,
                            LocalSlotFilter::DataDirOnly,
                        ) {
                            Ok(local) => {
                                let status = if local.shadowed_sources.is_empty() {
                                    "selected"
                                } else {
                                    "collision_resolved"
                                };
                                let reason = if local.shadowed_sources.is_empty() {
                                    "local_only"
                                } else {
                                    "local_precedence_selected"
                                };
                                let canon_display = local.canonical_path.display().to_string();
                                pin_diagnostics.push(SkillPinDiagnostic {
                                    slug: pin.to_string(),
                                    status: status.to_string(),
                                    selected_source: Some(format!(
                                        "{}:{canon_display}",
                                        local.source_kind.as_str()
                                    )),
                                    selected_path: Some(canon_display),
                                    shadowed_sources: local.shadowed_sources.clone(),
                                    delivery_channel: None,
                                    reason: reason.to_string(),
                                });
                                let skill = local.skill.clone();
                                local_pin_sources.insert(pin.to_string(), local);
                                skill
                            }
                            Err(failure) => {
                                let (reason, selected_path) =
                                    if has_repo_skill_slot(workspace_dir, pin) {
                                        let repo_reason = match lookup {
                                            _ if project_context.is_none() => {
                                                "project_unavailable".to_string()
                                            }
                                            ApprovedProjectPinLookup::SnapshotFailed(
                                                err_reason,
                                            ) => err_reason.to_string(),
                                            _ => "project_skill_unapproved".to_string(),
                                        };
                                        (repo_reason, None)
                                    } else {
                                        (
                                            failure.reason,
                                            failure.failed_path.map(|p| p.display().to_string()),
                                        )
                                    };
                                pin_diagnostics.push(SkillPinDiagnostic {
                                    slug: pin.to_string(),
                                    status: "failed".to_string(),
                                    selected_source: None,
                                    selected_path,
                                    shadowed_sources: failure.other_candidates,
                                    delivery_channel: None,
                                    reason,
                                });
                                continue;
                            }
                        }
                    }
                },
            }
        } else {
            match resolve_local_pinned_skill_detailed(
                data_dir,
                workspace_dir,
                home_dir,
                provider,
                pin,
                LocalSlotFilter::AllWithRepo,
            ) {
                Ok(local) => {
                    let status = if local.shadowed_sources.is_empty() {
                        "selected"
                    } else {
                        "collision_resolved"
                    };
                    let reason = if local.shadowed_sources.is_empty() {
                        "local_only"
                    } else {
                        "local_precedence_selected"
                    };
                    let canon_display = local.canonical_path.display().to_string();
                    pin_diagnostics.push(SkillPinDiagnostic {
                        slug: pin.to_string(),
                        status: status.to_string(),
                        selected_source: Some(format!(
                            "{}:{canon_display}",
                            local.source_kind.as_str()
                        )),
                        selected_path: Some(canon_display),
                        shadowed_sources: local.shadowed_sources.clone(),
                        delivery_channel: None,
                        reason: reason.to_string(),
                    });
                    let skill = local.skill.clone();
                    local_pin_sources.insert(pin.to_string(), local);
                    skill
                }
                Err(failure) => {
                    pin_diagnostics.push(SkillPinDiagnostic {
                        slug: pin.to_string(),
                        status: "failed".to_string(),
                        selected_source: None,
                        selected_path: failure.failed_path.map(|p| p.display().to_string()),
                        shadowed_sources: failure.other_candidates,
                        delivery_channel: None,
                        reason: failure.reason,
                    });
                    continue;
                }
            }
        };
        candidate_receipts.push(LoadedSkillReceiptEntry::from_resolved(
            &resolved,
            "owner_pin",
        ));
        candidate_skills.push(resolved);
    }

    let has_local_pin = candidate_skills
        .iter()
        .any(|s| s.version == LOCAL_SKILL_VERSION || approved_project_pins.contains_key(&s.id));
    let candidate_byte_budget = match delivery_mode {
        SkillDeliveryMode::StagedIndex { .. } if !has_local_pin => 0,
        _ => policy.byte_budget,
    };
    let detected_stacks = if let Some(workspace_dir) = auto_workspace {
        detect_workspace_stacks(workspace_dir)
    } else {
        Vec::new()
    };
    let mut truncated_by_budget = false;
    if let Some(workspace_dir) = auto_workspace.filter(|_| has_requested_auto) {
        let clamped_max = policy.max_skills.clamp(1, MAX_AUTO_SKILLS_LIMIT);
        if candidate_skills.len() < clamped_max {
            let candidates = releases
                .iter()
                .rev()
                .filter(|r| {
                    !r.release.revoked
                        && !r.release.purged
                        && r.id != MANDATORY_CODING_PRINCIPLES_SKILL_ID
                        && seen_ids.insert(r.id.as_str())
                })
                .map(|r| SkillCandidate {
                    id: &r.id,
                    version: &r.release.version,
                    name: &r.parsed.name,
                    description: &r.parsed.description,
                    sha256: &r.release.tree.sha256,
                    instructions_md: &r.parsed.instructions_md,
                    body_bytes: r.parsed.body_bytes,
                })
                .collect::<Vec<_>>();
            let auto = resolve_auto_skills_from_candidates(
                &candidates,
                &detected_stacks,
                policy.task_kind,
                policy.query_hint.as_deref(),
                clamped_max - candidate_skills.len(),
                candidate_byte_budget,
            );
            truncated_by_budget = auto.truncated_by_budget;
            for mut skill in auto.skills {
                let shadowed_sources = inspect_local_skill_candidates(
                    data_dir,
                    workspace_dir,
                    home_dir,
                    provider,
                    &skill.id,
                );
                if !shadowed_sources.is_empty() {
                    skill.reasons.push("collision:shadowed_local".to_string());
                    pin_diagnostics.push(SkillPinDiagnostic {
                        slug: skill.id.clone(),
                        status: "collision_resolved".to_string(),
                        selected_source: Some(format!(
                            "embedded_reviewed:{}@{}",
                            skill.id, skill.version
                        )),
                        selected_path: None,
                        shadowed_sources,
                        delivery_channel: None,
                        reason: "embedded_reviewed_precedence_over_local".to_string(),
                    });
                }
                candidate_receipts.push(LoadedSkillReceiptEntry::from_resolved(
                    &skill,
                    "host_pre_turn_injection",
                ));
                candidate_skills.push(skill);
            }
        }
    }

    let format_notes_only_section =
        |stacks: &[af_skill_bundle::auto_resolve::WorkspaceStack], notes: &str, budget: usize| {
            let stacks_text = if stacks.is_empty() {
                "none (core baseline)".to_string()
            } else {
                stacks
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let mut section = format!(
                "{AUTO_SKILLS_SECTION_HEADER}\nDetected stacks: {stacks_text}\nTask kind: {}",
                policy.task_kind.as_str()
            );
            if section.len() >= budget {
                section = truncate_utf8_exact(&section, budget).to_string();
            } else {
                append_bounded_skill_notes(&mut section, notes, budget);
            }
            debug_assert!(section.len() <= budget);
            section
        };

    let effective_budget = match delivery_mode {
        SkillDeliveryMode::StagedIndex { .. } if !has_local_pin => {
            policy.byte_budget.min(MAX_AUTO_SKILLS_INDEX_PROMPT_BYTES)
        }
        _ => policy.byte_budget,
    };

    if candidate_skills.is_empty() {
        let notes = format_skill_pin_diagnostic_notes(&pin_diagnostics);
        if notes.is_empty() {
            return None;
        }
        let prompt_section = format_notes_only_section(&detected_stacks, &notes, effective_budget);
        return Some(AutoSkillsInjection {
            resolution: AutoSkillResolution {
                task_kind: policy.task_kind,
                detected_stacks,
                skills: Vec::new(),
                total_body_bytes: 0,
                byte_budget: effective_budget,
                truncated_by_budget: false,
            },
            loaded_receipt: Vec::new(),
            prompt_section,
            pin_diagnostics,
            delivery_channels: Vec::new(),
            exposed_project_approvals: Vec::new(),
        });
    }
    let notable_count = pin_diagnostics
        .iter()
        .filter(|d| is_notable_pin_diagnostic(d))
        .count();
    let notes_preview = format_skill_pin_diagnostic_notes(&pin_diagnostics);
    let notes_reserve = if notes_preview.is_empty() {
        0
    } else {
        notes_preview
            .len()
            .saturating_add(notable_count.saturating_mul(24))
            .saturating_add(64)
    };
    let render_budget = effective_budget.saturating_sub(notes_reserve);
    let candidate_resolution = AutoSkillResolution {
        task_kind: policy.task_kind,
        detected_stacks: detected_stacks.clone(),
        skills: candidate_skills,
        total_body_bytes: 0,
        byte_budget: effective_budget,
        truncated_by_budget,
    };
    let render_once = |budget: usize| {
        let (section, included_indices, delivery_channels, render_failures, body_truncated) =
            match delivery_mode {
                SkillDeliveryMode::StagedIndex { skills_root } if has_local_pin => {
                    format_mixed_staged_and_local_section(
                        &candidate_resolution,
                        &candidate_receipts,
                        skills_root,
                        &local_pin_sources,
                        &approved_project_pins,
                        budget,
                    )
                }
                SkillDeliveryMode::StagedIndex { skills_root } => {
                    let (section, indices, failures, truncated) =
                        format_auto_skills_index_section_detailed(
                            &candidate_resolution,
                            &candidate_receipts,
                            skills_root,
                            budget,
                        );
                    let channels = indices
                        .iter()
                        .map(|&idx| {
                            let skill = &candidate_resolution.skills[idx];
                            let ch = if skill.version == LOCAL_SKILL_VERSION {
                                SkillDeliveryChannel::InlineBody
                            } else {
                                SkillDeliveryChannel::StagedPath
                            };
                            (skill.id.clone(), ch)
                        })
                        .collect();
                    (section, indices, channels, failures, truncated)
                }
                SkillDeliveryMode::InlineBody => {
                    let mut valid_failures = Vec::new();
                    for (slug, local) in &local_pin_sources {
                        if let Err(reason) = verify_local_pin_file_unchanged(local) {
                            valid_failures.push((slug.clone(), reason));
                        }
                    }
                    for (slug, (binding, approved_pin)) in &approved_project_pins {
                        if let Err(err) = project_skill_trust::verify_and_read_project_skill_file(
                            binding,
                            approved_pin,
                            "SKILL.md",
                        ) {
                            valid_failures.push((
                                slug.clone(),
                                project_skill_trust::project_verify_error_reason(err),
                            ));
                        }
                    }
                    let (filtered_resolution, filtered_receipts) = if valid_failures.is_empty() {
                        (candidate_resolution.clone(), candidate_receipts.clone())
                    } else {
                        let failed_set: HashSet<&str> =
                            valid_failures.iter().map(|(s, _)| s.as_str()).collect();
                        let mut skills = Vec::new();
                        let mut receipts = Vec::new();
                        for (skill, receipt) in candidate_resolution
                            .skills
                            .iter()
                            .zip(candidate_receipts.iter())
                        {
                            if !failed_set.contains(skill.id.as_str()) {
                                skills.push(skill.clone());
                                receipts.push(receipt.clone());
                            }
                        }
                        (
                            AutoSkillResolution {
                                skills,
                                ..candidate_resolution.clone()
                            },
                            receipts,
                        )
                    };
                    let (section, raw_indices, truncated) = format_auto_skills_prompt_section(
                        &filtered_resolution,
                        &filtered_receipts,
                        budget,
                    );
                    let mapped_indices: Vec<usize> = raw_indices
                        .into_iter()
                        .filter_map(|fidx| {
                            let slug = &filtered_resolution.skills[fidx].id;
                            candidate_resolution
                                .skills
                                .iter()
                                .position(|s| &s.id == slug)
                        })
                        .collect();
                    let channels = mapped_indices
                        .iter()
                        .map(|&idx| {
                            (
                                candidate_resolution.skills[idx].id.clone(),
                                SkillDeliveryChannel::InlineBody,
                            )
                        })
                        .collect();
                    (section, mapped_indices, channels, valid_failures, truncated)
                }
            };

        let mut diags = pin_diagnostics.clone();
        let delivered_set: HashSet<&str> = included_indices
            .iter()
            .map(|&idx| candidate_resolution.skills[idx].id.as_str())
            .collect();
        for (failed_slug, reason) in render_failures {
            if let Some(diag) = diags.iter_mut().find(|d| d.slug == failed_slug) {
                diag.status = "failed".to_string();
                diag.selected_source = None;
                diag.delivery_channel = None;
                diag.reason = reason.to_string();
            } else if reason != "prompt_budget_exceeded" {
                diags.push(SkillPinDiagnostic {
                    slug: failed_slug,
                    status: "failed".to_string(),
                    selected_source: None,
                    selected_path: None,
                    shadowed_sources: Vec::new(),
                    delivery_channel: None,
                    reason: reason.to_string(),
                });
            }
        }
        for diag in &mut diags {
            if !delivered_set.contains(diag.slug.as_str()) {
                if diag.status != "failed" {
                    diag.status = "failed".to_string();
                    diag.selected_source = None;
                    diag.reason = "prompt_budget_exceeded".to_string();
                }
                diag.delivery_channel = None;
            }
        }
        for (slug, ch) in &delivery_channels {
            if let Some(diag) = diags.iter_mut().find(|d| d.slug == *slug)
                && diag.status != "failed"
            {
                diag.delivery_channel = Some(*ch);
            }
        }
        let notes = format_skill_pin_diagnostic_notes(&diags);
        (
            section,
            included_indices,
            delivery_channels,
            diags,
            notes,
            body_truncated,
        )
    };

    let (
        mut prompt_section,
        mut included_indices,
        mut delivery_channels,
        mut final_diagnostics,
        mut final_notes,
        mut body_truncated,
    ) = render_once(render_budget);

    if !final_notes.is_empty() && !included_indices.is_empty() {
        let needed_notes = final_notes.len().saturating_add(2);
        if prompt_section.len().saturating_add(needed_notes) > effective_budget {
            let retry_budget = effective_budget.saturating_sub(needed_notes);
            if retry_budget < render_budget {
                let mut retried = render_once(retry_budget);
                let retried_delivered: HashSet<&str> = retried
                    .1
                    .iter()
                    .map(|&idx| candidate_resolution.skills[idx].id.as_str())
                    .collect();
                let mut preserved = false;
                for prev in &final_diagnostics {
                    if prev.status != "failed"
                        || prev.reason == "prompt_budget_exceeded"
                        || retried_delivered.contains(prev.slug.as_str())
                    {
                        continue;
                    }
                    if let Some(diag) = retried.3.iter_mut().find(|d| d.slug == prev.slug) {
                        if diag.status != "failed" || diag.reason == "prompt_budget_exceeded" {
                            *diag = prev.clone();
                            preserved = true;
                        }
                    } else {
                        retried.3.push(prev.clone());
                        preserved = true;
                    }
                }
                if preserved {
                    retried.4 = format_skill_pin_diagnostic_notes(&retried.3);
                }
                prompt_section = retried.0;
                included_indices = retried.1;
                delivery_channels = retried.2;
                final_diagnostics = retried.3;
                final_notes = retried.4;
                body_truncated = retried.5;
            }
        }
    }

    if included_indices.is_empty() {
        if final_notes.is_empty() {
            return None;
        }
        let section = format_notes_only_section(&detected_stacks, &final_notes, effective_budget);
        return Some(AutoSkillsInjection {
            resolution: AutoSkillResolution {
                task_kind: policy.task_kind,
                detected_stacks,
                skills: Vec::new(),
                total_body_bytes: 0,
                byte_budget: effective_budget,
                truncated_by_budget: body_truncated,
            },
            loaded_receipt: Vec::new(),
            prompt_section: section,
            pin_diagnostics: final_diagnostics,
            delivery_channels: Vec::new(),
            exposed_project_approvals: Vec::new(),
        });
    }
    if !final_notes.is_empty() {
        append_bounded_skill_notes(&mut prompt_section, &final_notes, effective_budget);
    }
    debug_assert!(prompt_section.len() <= effective_budget);
    if body_truncated || included_indices.len() < candidate_resolution.skills.len() {
        truncated_by_budget = true;
    }

    let included_skills: Vec<ResolvedAutoSkill> = included_indices
        .iter()
        .map(|&idx| candidate_resolution.skills[idx].clone())
        .collect();
    let loaded_receipt: Vec<LoadedSkillReceiptEntry> = included_indices
        .iter()
        .map(|&idx| candidate_receipts[idx].clone())
        .collect();
    let total_body_bytes = included_skills.iter().map(|s| s.body_bytes).sum();

    let resolution = AutoSkillResolution {
        task_kind: policy.task_kind,
        detected_stacks,
        skills: included_skills,
        total_body_bytes,
        byte_budget: effective_budget,
        truncated_by_budget,
    };

    if delivery_channels.len() != resolution.skills.len() {
        delivery_channels.retain(|(slug, _)| resolution.skills.iter().any(|s| s.id == *slug));
    }

    let exposed_project_approvals = resolution
        .skills
        .iter()
        .filter_map(|skill| approved_project_pins.get(&skill.id))
        .map(
            |(binding, approved_pin)| project_skill_trust::ProjectSkillExposureSnapshot {
                project_id: binding.project_id.clone(),
                approval_version: binding.approval_version,
                scope: binding.scope.clone(),
                root_dev: binding.root_dev,
                root_ino: binding.root_ino,
                pin_version: approved_pin.version.clone(),
                tree_sha256: approved_pin.tree_sha256.clone(),
            },
        )
        .collect();

    Some(AutoSkillsInjection {
        resolution,
        loaded_receipt,
        prompt_section,
        pin_diagnostics: final_diagnostics,
        delivery_channels,
        exposed_project_approvals,
    })
}

/// Frames an unchanged live resumed turn with a compact `<= 512 B` pinned-ref reminder so multi-turn resumed history never bloats linearly.
pub fn format_resumed_turn_skill_reminder(prompt: &str, injection: &AutoSkillsInjection) -> String {
    let mut reminder = String::from(AUTO_SKILLS_REMINDER_HEADER);
    reminder.push('\n');
    for (idx, entry) in injection.loaded_receipt.iter().enumerate() {
        let short_hash = &entry.sha256[..entry.sha256.len().min(12)];
        let piece = if idx == 0 {
            format!("{}@sha256:{short_hash}", entry.slug)
        } else {
            format!(", {}@sha256:{short_hash}", entry.slug)
        };
        if reminder.len().saturating_add(piece.len()) > MAX_RESUMED_SKILL_REMINDER_BYTES {
            break;
        }
        reminder.push_str(&piece);
    }
    format!("{reminder}\n\n[User Message]\n{prompt}")
}

/// Returns the symlink-safe per-session host skill receipt JSONL log path under `<data_dir>/session-skill-receipts/`.
pub fn session_skill_receipts_path(data_dir: &Path, session_id: &str) -> PathBuf {
    let safe_id: String = session_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(96)
        .collect();
    let file_name = if safe_id.is_empty() {
        "session.jsonl".to_string()
    } else {
        format!("{safe_id}.jsonl")
    };
    data_dir.join("session-skill-receipts").join(file_name)
}

/// Computes a deterministic fingerprint of the active `slug@sha256` receipt set for change detection across turns.
pub fn skill_receipt_set_fingerprint(receipts: &[LoadedSkillReceiptEntry]) -> String {
    let mut pins: Vec<&str> = receipts.iter().map(|r| r.pinned_ref.as_str()).collect();
    pins.sort_unstable();
    pins.dedup();
    pins.join("|")
}

/// Delivery channel recorded on skill receipt rows written under ADR-0015 PR-5.
pub const SESSION_SKILL_RECEIPT_CHANNEL_USER_MESSAGE: &str = "user_message";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedSessionSkillReceiptLine {
    #[serde(flatten)]
    receipt: LoadedSkillReceiptEntry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    batch_fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    channel: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedSessionSkillResetLine {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    reset: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    reason: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    at: String,
}

/// Persists host-pinned `LoadedSkillReceiptEntry` rows for a Desk session turn via `O_NOFOLLOW` JSONL append (skipping duplicate writes when the latest persisted batch fingerprint already matches).
pub fn persist_session_skill_receipts(
    data_dir: &Path,
    session_id: &str,
    receipts: &[LoadedSkillReceiptEntry],
) -> Result<PathBuf, String> {
    let path = session_skill_receipts_path(data_dir, session_id);
    if receipts.is_empty() {
        return Ok(path);
    }
    let batch_fp = skill_receipt_set_fingerprint(receipts);
    if read_persisted_session_skill_fingerprint(data_dir, session_id).as_deref()
        == Some(batch_fp.as_str())
    {
        return Ok(path);
    }
    for entry in receipts {
        let record = PersistedSessionSkillReceiptLine {
            receipt: entry.clone(),
            batch_fingerprint: Some(batch_fp.clone()),
            channel: Some(SESSION_SKILL_RECEIPT_CHANNEL_USER_MESSAGE.to_string()),
        };
        let line = serde_json::to_string(&record).map_err(|err| err.to_string())?;
        append_line_no_follow(&path, line.as_bytes()).map_err(|err| err.to_string())?;
    }
    Ok(path)
}

/// Appends a reset marker to `session_id`'s skill receipt log so the next turn treats skills as unsent and re-injects full bodies.
pub fn reset_session_skill_receipts(
    data_dir: &Path,
    session_id: &str,
    reason: &str,
) -> Result<PathBuf, String> {
    let path = session_skill_receipts_path(data_dir, session_id);
    let record = PersistedSessionSkillResetLine {
        kind: "reset".to_string(),
        reset: true,
        reason: reason.trim().to_string(),
        at: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
    };
    let line = serde_json::to_string(&record).map_err(|err| err.to_string())?;
    append_line_no_follow(&path, line.as_bytes()).map_err(|err| err.to_string())?;
    Ok(path)
}

/// Reads the skill-set fingerprint of the latest persisted `user_message` receipt batch for `session_id`, returning `None` when absent, reset, or pre-upgrade.
pub fn read_persisted_session_skill_fingerprint(
    data_dir: &Path,
    session_id: &str,
) -> Option<String> {
    let path = session_skill_receipts_path(data_dir, session_id);
    let raw = read_utf8_no_follow_ancestors(&path, MAX_SESSION_RECEIPT_LOG_READ_BYTES).ok()?;
    let mut unbatched_entries = Vec::new();
    for line in raw.lines().rev() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(reset_line) = serde_json::from_str::<PersistedSessionSkillResetLine>(trimmed)
            && (reset_line.reset || reset_line.kind == "reset")
        {
            return if unbatched_entries.is_empty() {
                None
            } else {
                Some(skill_receipt_set_fingerprint(&unbatched_entries))
            };
        }
        if let Ok(parsed) = serde_json::from_str::<PersistedSessionSkillReceiptLine>(trimmed) {
            if parsed.channel.as_deref() != Some(SESSION_SKILL_RECEIPT_CHANNEL_USER_MESSAGE) {
                return if unbatched_entries.is_empty() {
                    None
                } else {
                    Some(skill_receipt_set_fingerprint(&unbatched_entries))
                };
            }
            if let Some(fp) = parsed.batch_fingerprint.filter(|v| !v.is_empty()) {
                return Some(fp);
            }
            unbatched_entries.push(parsed.receipt);
        }
    }
    if unbatched_entries.is_empty() {
        None
    } else {
        Some(skill_receipt_set_fingerprint(&unbatched_entries))
    }
}

/// Errors returned when loading global instructions for manual CLI synchronization.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AgentInstructionsError {
    #[error("Refusing to read symlinked instructions path: {0}")]
    SymlinkRejected(String),
    #[error("Instructions path is not a regular file: {0}")]
    NotRegularFile(String),
    #[error("Instructions file exceeds size limit: {0}")]
    TooLarge(String),
    #[error("Instructions file is not valid UTF-8: {0}")]
    InvalidUtf8(String),
    #[error("Failed to read instructions file: {0}")]
    Io(String),
}

/// Per-target result of manually syncing unified instructions to an installed provider CLI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliSyncTargetOutcome {
    pub root: String,
    pub path: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(rename = "backupPath", skip_serializing_if = "Option::is_none")]
    pub backup_path: Option<String>,
}

/// Returns the global AgentFlow instructions path (`<data_dir>/INSTRUCTIONS.md`).
pub fn global_instructions_path(data_dir: &Path) -> PathBuf {
    data_dir.join(AGENTFLOW_INSTRUCTIONS_FILENAME)
}

/// Returns the project-scoped AgentFlow instructions path (`<project_dir>/.agent-flow/INSTRUCTIONS.md`).
pub fn project_instructions_path(project_dir: &Path) -> PathBuf {
    project_dir
        .join(".agent-flow")
        .join(AGENTFLOW_INSTRUCTIONS_FILENAME)
}

fn is_symlink_path(path: &Path) -> Result<bool, std::io::Error> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(meta.file_type().is_symlink()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

fn is_regular_non_symlink_file(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|meta| !meta.file_type().is_symlink() && meta.is_file())
        .unwrap_or(false)
}

fn modified_at_iso(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let modified = meta.modified().ok()?;
    let dt: DateTime<Utc> = modified.into();
    Some(dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

enum GuardedReadOutcome {
    Present(String),
    NotFound,
    Rejected,
}

fn read_regular_utf8_guarded_outcome(
    path: &Path,
    guard_parent: Option<&Path>,
) -> GuardedReadOutcome {
    if let Some(parent) = guard_parent {
        match is_symlink_path(parent) {
            Ok(true) | Err(_) => return GuardedReadOutcome::Rejected,
            Ok(false) => {}
        }
    }
    let Some(parent) = path.parent() else {
        return GuardedReadOutcome::Rejected;
    };
    let Some(file_name) = path.file_name().and_then(|s| s.to_str()) else {
        return GuardedReadOutcome::Rejected;
    };
    match read_pinned_config_file(parent, file_name, MAX_INSTRUCTIONS_BYTES) {
        Ok(ConfigFileReadOutcome::Missing) => GuardedReadOutcome::NotFound,
        Ok(ConfigFileReadOutcome::File(loaded)) => match String::from_utf8(loaded.bytes) {
            Ok(text) => GuardedReadOutcome::Present(text),
            Err(_) => GuardedReadOutcome::Rejected,
        },
        Err(_) => GuardedReadOutcome::Rejected,
    }
}

pub(crate) fn read_regular_utf8_guarded(
    path: &Path,
    guard_parent: Option<&Path>,
) -> Option<String> {
    match read_regular_utf8_guarded_outcome(path, guard_parent) {
        GuardedReadOutcome::Present(text) => Some(text),
        GuardedReadOutcome::NotFound | GuardedReadOutcome::Rejected => None,
    }
}

pub fn load_global_instructions_for_cli_sync(
    data_dir: &Path,
) -> Result<String, AgentInstructionsError> {
    match fs::symlink_metadata(data_dir) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(AgentInstructionsError::SymlinkRejected(
                data_dir.display().to_string(),
            ));
        }
        Ok(meta) if !meta.is_dir() => {
            return Err(AgentInstructionsError::NotRegularFile(
                data_dir.display().to_string(),
            ));
        }
        Ok(_) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return Ok(
                resolve_response_style_prompt(&ResponseStyleSettingsData::default())
                    .unwrap_or_default(),
            );
        }
        Err(err) => return Err(AgentInstructionsError::Io(err.to_string())),
    }
    let global_path = global_instructions_path(data_dir);
    let user_global = match read_pinned_config_file(
        data_dir,
        AGENTFLOW_INSTRUCTIONS_FILENAME,
        MAX_INSTRUCTIONS_BYTES,
    ) {
        Ok(ConfigFileReadOutcome::Missing) => None,
        Ok(ConfigFileReadOutcome::File(loaded)) => {
            let text = String::from_utf8(loaded.bytes).map_err(|_| {
                AgentInstructionsError::InvalidUtf8(global_path.display().to_string())
            })?;
            Some(text)
        }
        Err(err) => {
            return Err(match err.status {
                http::StatusCode::PAYLOAD_TOO_LARGE => {
                    AgentInstructionsError::TooLarge(global_path.display().to_string())
                }
                http::StatusCode::FORBIDDEN => {
                    if fs::symlink_metadata(&global_path).is_ok_and(|m| m.file_type().is_symlink())
                    {
                        AgentInstructionsError::SymlinkRejected(global_path.display().to_string())
                    } else {
                        AgentInstructionsError::NotRegularFile(global_path.display().to_string())
                    }
                }
                _ => AgentInstructionsError::Io(err.message),
            });
        }
    };
    let (_, style_prompt) = load_active_response_style(data_dir);
    match (style_prompt, user_global) {
        (Some(style), Some(user)) if !user.trim().is_empty() => {
            Ok(format!("{}\n\n{user}", style.trim()))
        }
        (Some(style), _) => Ok(style),
        (None, Some(user)) if !user.trim().is_empty() => Ok(user),
        (None, _) => Ok(String::new()),
    }
}

pub fn resolve_token_saver_prompt(level: TokenSaverLevel) -> Option<&'static str> {
    match level {
        TokenSaverLevel::Off => None,
        TokenSaverLevel::Lite => Some(
            "Use terse answers. Keep exact technical terms, 'not', 'never', 'no', 'only', and full sentences for security warnings, irreversible steps, and external text.",
        ),
        TokenSaverLevel::Full => Some(
            "Use terse answers, drop filler words, and allow sentence fragments. Keep exact technical terms, 'not', 'never', 'no', 'only', and full sentences for security warnings, irreversible steps, and external text.",
        ),
        TokenSaverLevel::Ultra => Some(
            "One point per line, favor code over prose, drop filler words, and allow sentence fragments. Keep exact technical terms, 'not', 'never', 'no', 'only', and full sentences for security warnings, irreversible steps, and external text.",
        ),
    }
}

pub fn load_active_token_saver(
    data_dir: &Path,
    role: &str,
    project_id: Option<&str>,
) -> (TokenSaverLevel, Option<&'static str>) {
    let settings = af_desk_db::read_settings_json(data_dir);
    let level = read_token_saver_level(&settings, role, project_id);
    (level, resolve_token_saver_prompt(level))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoInstructionFile {
    pub name: &'static str,
    pub source: af_desk_db::memory_scope::MemorySourceKind,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoInstructionFiles {
    Omitted,
    OutsideCheckout,
    Single(RepoInstructionFile),
}

impl RepoInstructionFiles {
    pub const fn outside_checkout(outside: bool) -> Self {
        if outside {
            Self::OutsideCheckout
        } else {
            Self::Omitted
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadedEffectiveInstructions {
    pub rendered: Option<String>,
    pub prior_units: Vec<af_desk_db::memory_scope::PriorInstructionUnit>,
}

#[cfg(any(test, feature = "test-support"))]
pub fn load_effective_instructions(data_dir: &Path, project_dir: Option<&Path>) -> Option<String> {
    load_effective_instructions_with_options(data_dir, project_dir, false)
}

#[cfg(any(test, feature = "test-support"))]
pub fn load_effective_instructions_with_options(
    data_dir: &Path,
    project_dir: Option<&Path>,
    no_comment_policy: bool,
) -> Option<String> {
    load_effective_instructions_structured_inner(
        data_dir,
        project_dir,
        None,
        no_comment_policy,
        &RepoInstructionFiles::Omitted,
        true,
        None,
    )
    .rendered
}

#[cfg(test)]
pub fn load_effective_instructions_outside_checkout(
    data_dir: &Path,
    project_dir: Option<&Path>,
    no_comment_policy: bool,
) -> Option<String> {
    load_effective_instructions_structured_inner(
        data_dir,
        project_dir,
        None,
        no_comment_policy,
        &RepoInstructionFiles::OutsideCheckout,
        true,
        None,
    )
    .rendered
}

pub fn load_effective_instructions_structured_for_bot(
    data_dir: &Path,
    project_dir: Option<&Path>,
    project_id: Option<&str>,
    repo_instruction_files: &RepoInstructionFiles,
    include_response_style: bool,
) -> LoadedEffectiveInstructions {
    load_effective_instructions_structured_inner(
        data_dir,
        project_dir,
        project_id,
        false,
        repo_instruction_files,
        include_response_style,
        None,
    )
}

#[cfg(any(test, feature = "test-support"))]
pub fn load_effective_instructions_for_session(
    data_dir: &Path,
    project_dir: Option<&Path>,
    no_comment_policy: bool,
    outside_checkout: bool,
    role: &str,
    project_id: Option<&str>,
) -> Option<String> {
    load_effective_instructions_structured_inner(
        data_dir,
        project_dir,
        project_id,
        no_comment_policy,
        &RepoInstructionFiles::outside_checkout(outside_checkout),
        true,
        Some((role, project_id)),
    )
    .rendered
}

pub fn load_effective_instructions_structured_with_options(
    data_dir: &Path,
    project_dir: Option<&Path>,
    project_id: Option<&str>,
    no_comment_policy: bool,
    outside_checkout: bool,
) -> LoadedEffectiveInstructions {
    load_effective_instructions_structured_inner(
        data_dir,
        project_dir,
        project_id,
        no_comment_policy,
        &RepoInstructionFiles::outside_checkout(outside_checkout),
        true,
        None,
    )
}

pub fn load_effective_instructions_structured_for_session(
    data_dir: &Path,
    project_dir: Option<&Path>,
    no_comment_policy: bool,
    repo_instruction_files: &RepoInstructionFiles,
    role: &str,
    project_id: Option<&str>,
) -> LoadedEffectiveInstructions {
    load_effective_instructions_structured_inner(
        data_dir,
        project_dir,
        project_id,
        no_comment_policy,
        repo_instruction_files,
        true,
        Some((role, project_id)),
    )
}

pub fn load_core_instructions_for_session(
    data_dir: &Path,
    project_dir: Option<&Path>,
    no_comment_policy: bool,
    repo_instruction_files: &RepoInstructionFiles,
) -> Option<String> {
    load_effective_instructions_structured_inner(
        data_dir,
        project_dir,
        None,
        no_comment_policy,
        repo_instruction_files,
        false,
        None,
    )
    .rendered
}

fn load_effective_instructions_structured_inner(
    data_dir: &Path,
    project_dir: Option<&Path>,
    project_scope_id: Option<&str>,
    no_comment_policy: bool,
    repo_instruction_files: &RepoInstructionFiles,
    include_response_style: bool,
    token_saver_scope: Option<(&str, Option<&str>)>,
) -> LoadedEffectiveInstructions {
    use af_desk_db::memory_scope::{
        MemorySourceKind, MemorySubject, StructuredMemoryDeduper, prior_unit,
    };

    let mut sections = Vec::new();
    let mut deduper = StructuredMemoryDeduper::default();
    let mut clean_style: Option<String> = None;
    if include_response_style {
        let (_, style_prompt) = load_active_response_style(data_dir);
        if let Some(style) = style_prompt {
            let trimmed = style.trim();
            if let Some(clean) = deduper.dedup_instruction_document(
                trimmed,
                MemorySourceKind::ResponseStyle,
                MemorySubject::Global,
                None,
            ) {
                sections.push(format!("{RESPONSE_STYLE_SECTION_HEADER}\n{clean}"));
                clean_style = Some(clean);
            }
        }
    }
    let global_path = global_instructions_path(data_dir);
    if let GuardedReadOutcome::Present(raw) =
        read_regular_utf8_guarded_outcome(&global_path, Some(data_dir))
        && let Some(clean) = deduper.dedup_instruction_document(
            raw.trim(),
            MemorySourceKind::GlobalInstructions,
            MemorySubject::Global,
            None,
        )
    {
        if let Some(style) = clean_style.as_deref()
            && let Some(synced_unit) = prior_unit(
                MemorySourceKind::ManagedBlock,
                MemorySubject::Global,
                None,
                &format!("{style}\n\n{clean}"),
            )
        {
            deduper.register_prior_unit(synced_unit);
        }
        sections.push(format!("[Global Instructions]\n{clean}"));
    }
    if let Some(proj_dir) = project_dir
        && !is_symlink_path(proj_dir).unwrap_or(true)
    {
        let scope_label = project_scope_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| proj_dir.to_string_lossy().into_owned());
        let af_dir = proj_dir.join(".agent-flow");
        let project_path = project_instructions_path(proj_dir);
        if let Some(raw) = read_regular_utf8_guarded(&project_path, Some(&af_dir))
            && let Some(clean) = deduper.dedup_instruction_document(
                raw.trim(),
                MemorySourceKind::ProjectInstructions,
                MemorySubject::Project(scope_label.clone()),
                Some(scope_label.clone()),
            )
        {
            sections.push(format!("[Project Instructions]\n{clean}"));
        }
        if matches!(
            repo_instruction_files,
            RepoInstructionFiles::OutsideCheckout
        ) {
            let agents_text =
                read_regular_utf8_guarded(&proj_dir.join("AGENTS.md"), Some(proj_dir)).and_then(
                    |raw| {
                        deduper.dedup_instruction_document(
                            raw.trim(),
                            MemorySourceKind::ProjectAgentsMd,
                            MemorySubject::Project(scope_label.clone()),
                            Some(scope_label.clone()),
                        )
                    },
                );
            if let Some(ref agents) = agents_text {
                sections.push(format!("[Project AGENTS.md]\n{agents}"));
            }
            let claude_raw = read_regular_utf8_guarded(&proj_dir.join("CLAUDE.md"), Some(proj_dir))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            if let Some(claude) = claude_raw {
                let delegates_to_agents = agents_text
                    .as_deref()
                    .is_some_and(|agents| claude == "@AGENTS.md" || claude == agents);
                if !delegates_to_agents
                    && let Some(clean) = deduper.dedup_instruction_document(
                        &claude,
                        MemorySourceKind::ProjectClaudeMd,
                        MemorySubject::Project(scope_label.clone()),
                        Some(scope_label),
                    )
                {
                    sections.push(format!("[Project CLAUDE.md]\n{clean}"));
                }
            }
        } else if let RepoInstructionFiles::Single(file) = repo_instruction_files
            && let Some(clean) = deduper.dedup_instruction_document(
                &file.text,
                file.source.clone(),
                MemorySubject::Project(scope_label.clone()),
                Some(scope_label),
            )
        {
            sections.push(format!("[Project {}]\n{clean}", file.name));
        }
    }
    if no_comment_policy && project_dir.is_some() {
        sections.push(NO_COMMENT_POLICY_INSTRUCTION_BLOCK.to_string());
    }
    if let Some((role, project_id)) = token_saver_scope
        && let (_, Some(note)) = load_active_token_saver(data_dir, role, project_id)
    {
        sections.push(format!("{TOKEN_SAVER_SECTION_HEADER}\n{note}"));
    }
    let rendered = if sections.is_empty() {
        None
    } else {
        Some(sections.join("\n\n"))
    };
    LoadedEffectiveInstructions {
        rendered,
        prior_units: deduper.prior_units().to_vec(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiffOp {
    Equal(usize, usize),
    Delete(usize),
    Insert(usize),
}

fn split_diff_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<&str> = text.split('\n').collect();
    if text.ends_with('\n') {
        lines.pop();
    }
    lines
}

fn compute_diff_ops(old_lines: &[&str], new_lines: &[&str]) -> Vec<DiffOp> {
    let mut prefix = 0usize;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while prefix + suffix < old_lines.len()
        && prefix + suffix < new_lines.len()
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let old_mid_end = old_lines.len() - suffix;
    let new_mid_end = new_lines.len() - suffix;
    let mid_old = &old_lines[prefix..old_mid_end];
    let mid_new = &new_lines[prefix..new_mid_end];

    let mut ops = Vec::with_capacity(old_lines.len() + new_lines.len());
    for idx in 0..prefix {
        ops.push(DiffOp::Equal(idx, idx));
    }

    let cells = mid_old.len().saturating_mul(mid_new.len());
    if mid_old.is_empty() {
        for j in prefix..new_mid_end {
            ops.push(DiffOp::Insert(j));
        }
    } else if mid_new.is_empty() {
        for i in prefix..old_mid_end {
            ops.push(DiffOp::Delete(i));
        }
    } else if cells > MAX_DIFF_DP_CELLS {
        for i in prefix..old_mid_end {
            ops.push(DiffOp::Delete(i));
        }
        for j in prefix..new_mid_end {
            ops.push(DiffOp::Insert(j));
        }
    } else {
        let rows = mid_old.len() + 1;
        let cols = mid_new.len() + 1;
        let mut dp = vec![0u32; rows * cols];
        for i in (0..mid_old.len()).rev() {
            for j in (0..mid_new.len()).rev() {
                dp[i * cols + j] = if mid_old[i] == mid_new[j] {
                    dp[(i + 1) * cols + (j + 1)] + 1
                } else {
                    dp[(i + 1) * cols + j].max(dp[i * cols + (j + 1)])
                };
            }
        }
        let mut i = 0usize;
        let mut j = 0usize;
        while i < mid_old.len() && j < mid_new.len() {
            if mid_old[i] == mid_new[j] {
                ops.push(DiffOp::Equal(prefix + i, prefix + j));
                i += 1;
                j += 1;
            } else if dp[(i + 1) * cols + j] >= dp[i * cols + (j + 1)] {
                ops.push(DiffOp::Delete(prefix + i));
                i += 1;
            } else {
                ops.push(DiffOp::Insert(prefix + j));
                j += 1;
            }
        }
        while i < mid_old.len() {
            ops.push(DiffOp::Delete(prefix + i));
            i += 1;
        }
        while j < mid_new.len() {
            ops.push(DiffOp::Insert(prefix + j));
            j += 1;
        }
    }

    for k in 0..suffix {
        ops.push(DiffOp::Equal(old_mid_end + k, new_mid_end + k));
    }
    ops
}

fn format_hunk_range(start_zero: usize, count: usize) -> String {
    if count == 0 {
        format!("{start_zero},0")
    } else if count == 1 {
        format!("{}", start_zero + 1)
    } else {
        format!("{},{count}", start_zero + 1)
    }
}

/// Computes a line-by-line unified diff between `old` and `new`, returning an empty string when identical.
pub fn compute_unified_diff(old: &str, new: &str, label: &str) -> String {
    if old == new {
        return String::new();
    }
    let clean_label = label
        .trim()
        .trim_start_matches(['/', '\\'])
        .replace(['\r', '\n'], "");
    let header_label = if clean_label.is_empty() {
        AGENTFLOW_INSTRUCTIONS_FILENAME
    } else {
        clean_label.as_str()
    };
    let old_lines = split_diff_lines(old);
    let new_lines = split_diff_lines(new);
    let ops = compute_diff_ops(&old_lines, &new_lines);

    let changed_indices: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter_map(|(idx, op)| (!matches!(op, DiffOp::Equal(_, _))).then_some(idx))
        .collect();
    if changed_indices.is_empty() {
        return format!("--- a/{header_label}\n+++ b/{header_label}\n@@ -1,0 +1,0 @@\n");
    }

    let mut hunks: Vec<(usize, usize)> = Vec::new();
    for idx in changed_indices {
        let start = idx.saturating_sub(DIFF_CONTEXT_LINES);
        let end = (idx + DIFF_CONTEXT_LINES + 1).min(ops.len());
        if let Some(last) = hunks.last_mut()
            && start <= last.1
        {
            last.1 = last.1.max(end);
            continue;
        }
        hunks.push((start, end));
    }

    let mut out = format!("--- a/{header_label}\n+++ b/{header_label}\n");
    for (start, end) in hunks {
        let slice = &ops[start..end];
        let mut old_start = None;
        let mut new_start = None;
        let mut old_count = 0usize;
        let mut new_count = 0usize;
        for op in slice {
            match *op {
                DiffOp::Equal(o, n) => {
                    old_start.get_or_insert(o);
                    new_start.get_or_insert(n);
                    old_count += 1;
                    new_count += 1;
                }
                DiffOp::Delete(o) => {
                    old_start.get_or_insert(o);
                    old_count += 1;
                }
                DiffOp::Insert(n) => {
                    new_start.get_or_insert(n);
                    new_count += 1;
                }
            }
        }
        let old_anchor = old_start.unwrap_or_else(|| {
            ops[..start]
                .iter()
                .rev()
                .find_map(|op| match *op {
                    DiffOp::Equal(o, _) | DiffOp::Delete(o) => Some(o + 1),
                    DiffOp::Insert(_) => None,
                })
                .unwrap_or(0)
        });
        let new_anchor = new_start.unwrap_or_else(|| {
            ops[..start]
                .iter()
                .rev()
                .find_map(|op| match *op {
                    DiffOp::Equal(_, n) | DiffOp::Insert(n) => Some(n + 1),
                    DiffOp::Delete(_) => None,
                })
                .unwrap_or(0)
        });
        out.push_str(&format!(
            "@@ -{} +{} @@\n",
            format_hunk_range(old_anchor, old_count),
            format_hunk_range(new_anchor, new_count)
        ));
        for op in slice {
            match *op {
                DiffOp::Equal(o, _) => {
                    out.push(' ');
                    out.push_str(old_lines[o]);
                    out.push('\n');
                }
                DiffOp::Delete(o) => {
                    out.push('-');
                    out.push_str(old_lines[o]);
                    out.push('\n');
                }
                DiffOp::Insert(n) => {
                    out.push('+');
                    out.push_str(new_lines[n]);
                    out.push('\n');
                }
            }
        }
    }
    out
}

fn normalize_sync_target_name(raw: &str) -> String {
    match SupportedProvider::from_id(raw) {
        Ok(provider) => provider.id().to_string(),
        Err(_) => raw.trim().to_ascii_lowercase(),
    }
}

fn cli_sync_spec(home: &Path, target: &str) -> Option<(&'static str, PathBuf, &'static str)> {
    let provider = SupportedProvider::from_id(target).ok()?;
    let sync = provider.descriptor().cli_sync?;
    Some((provider.id(), home.join(sync.user_dir), sync.file_name))
}

fn outcome_with_status(
    root: &str,
    path: &str,
    status: &str,
    reason: Option<String>,
    backup_path: Option<String>,
) -> CliSyncTargetOutcome {
    CliSyncTargetOutcome {
        root: root.to_string(),
        path: path.to_string(),
        status: status.to_string(),
        reason,
        backup_path,
    }
}

fn resolve_backup_file_path(parent_dir: &Path, rel_path: &str) -> Result<PathBuf, String> {
    let unix_ms = Utc::now().timestamp_millis().max(0);
    let name = format!("{rel_path}.bak-{unix_ms}-{}", Uuid::new_v4());
    let candidate = parent_dir.join(name);
    match fs::symlink_metadata(&candidate) {
        Ok(meta) if meta.file_type().is_symlink() => {
            Err("Refusing to write backup to symlinked path".to_string())
        }
        Ok(_) => Err("Backup path already exists".to_string()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(candidate),
        Err(err) => Err(err.to_string()),
    }
}

fn sync_single_cli_target(content: &str, home: &Path, target: &str) -> CliSyncTargetOutcome {
    let Some((root, parent_dir, rel_path)) = cli_sync_spec(home, target) else {
        return outcome_with_status(
            target,
            "",
            "error",
            Some(format!("Unsupported CLI target: {target}")),
            None,
        );
    };

    let parent_meta = match fs::symlink_metadata(&parent_dir) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return outcome_with_status(
                root,
                rel_path,
                "skipped",
                Some("CLI configuration directory is not installed".to_string()),
                None,
            );
        }
        Err(err) => {
            return outcome_with_status(root, rel_path, "error", Some(err.to_string()), None);
        }
    };

    if parent_meta.file_type().is_symlink() {
        return outcome_with_status(
            root,
            rel_path,
            "error",
            Some("Refusing to write into symlinked CLI directory".to_string()),
            None,
        );
    }
    if !parent_meta.is_dir() {
        return outcome_with_status(
            root,
            rel_path,
            "error",
            Some("CLI configuration path is not a directory".to_string()),
            None,
        );
    }

    let target_file = parent_dir.join(rel_path);
    with_config_file_write_lock(&target_file, || {
        let existing = match read_pinned_config_file(&parent_dir, rel_path, MAX_INSTRUCTIONS_BYTES)
        {
            Ok(ConfigFileReadOutcome::Missing) => None,
            Ok(ConfigFileReadOutcome::File(loaded)) => Some(loaded),
            Err(err) => {
                return outcome_with_status(root, rel_path, "error", Some(err.message), None);
            }
        };

        if let Some(ref prev) = existing
            && prev.bytes.as_slice() == content.as_bytes()
        {
            return outcome_with_status(root, rel_path, "unchanged", None, None);
        }

        let (backup_path, expected_baseline) = match existing {
            Some(prev) => {
                let backup_dest = match resolve_backup_file_path(&parent_dir, rel_path) {
                    Ok(path) => path,
                    Err(err) => {
                        return outcome_with_status(root, rel_path, "error", Some(err), None);
                    }
                };
                let backup_name = backup_dest
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default();
                if let Err(err) = write_regular_file_atomic_checked(
                    &parent_dir,
                    backup_name,
                    &backup_dest,
                    &prev.bytes,
                    ExpectedConfigBaseline::AnyNonSymlink,
                ) {
                    return outcome_with_status(
                        root,
                        rel_path,
                        "error",
                        Some(err.into_message()),
                        None,
                    );
                }
                let sha256 = af_desk_db::write::sha256_lower_hex(&prev.bytes);
                (
                    Some(backup_dest.display().to_string()),
                    ExpectedConfigBaseline::MatchSnapshotAndSha {
                        snap: prev.snap,
                        sha256,
                    },
                )
            }
            None => (None, ExpectedConfigBaseline::Missing),
        };

        match write_regular_file_atomic_checked(
            &parent_dir,
            rel_path,
            &target_file,
            content.as_bytes(),
            expected_baseline,
        ) {
            Ok(()) => outcome_with_status(root, rel_path, "synced", None, backup_path),
            Err(err) => outcome_with_status(
                root,
                rel_path,
                "error",
                Some(err.into_message()),
                backup_path,
            ),
        }
    })
}

pub use af_desk_db::memory_scope::{CLI_SYNC_MANAGED_END, CLI_SYNC_MANAGED_START};

pub fn wrap_cli_sync_managed_section(content: &str) -> String {
    let trimmed = content.trim_end_matches('\n');
    format!("{CLI_SYNC_MANAGED_START}\n{trimmed}\n{CLI_SYNC_MANAGED_END}\n")
}

pub fn strip_cli_sync_managed_section(raw: &str) -> Option<String> {
    if let Some(start_idx) = raw.find(CLI_SYNC_MANAGED_START) {
        let after_start = start_idx + CLI_SYNC_MANAGED_START.len();
        if let Some(end_rel) = raw[after_start..].find(CLI_SYNC_MANAGED_END) {
            let end_idx = after_start + end_rel + CLI_SYNC_MANAGED_END.len();
            let before = raw[..start_idx].trim_end_matches(['\r', '\n']);
            let after = raw[end_idx..].trim_start_matches(['\r', '\n']);
            let merged = match (before.is_empty(), after.is_empty()) {
                (true, true) => String::new(),
                (false, true) => format!("{before}\n"),
                (true, false) => after.to_string(),
                (false, false) => format!("{before}\n\n{after}"),
            };
            return Some(merged);
        }
    }
    let trimmed = raw.trim();
    if trimmed == DEFAULT_RESPONSE_STYLE_PROMPT_MD.trim()
        || trimmed == CONCISE_RESPONSE_STYLE_PROMPT_MD.trim()
        || trimmed == FRIENDLY_RESPONSE_STYLE_PROMPT_MD.trim()
    {
        return Some(String::new());
    }
    None
}

fn resolve_sync_targets(targets: Option<&[String]>) -> Vec<String> {
    match targets {
        None => SupportedProvider::ALL
            .into_iter()
            .filter(|provider| provider.descriptor().cli_sync.is_some())
            .map(|provider| provider.id().to_string())
            .collect(),
        Some(list) => {
            let mut seen = HashSet::new();
            let mut ordered = Vec::new();
            for item in list {
                let norm = normalize_sync_target_name(item);
                if !norm.is_empty() && seen.insert(norm.clone()) {
                    ordered.push(norm);
                }
            }
            ordered
        }
    }
}

/// Explicitly and manually syncs unified instructions content to installed provider CLI files, rejecting symlinks.
pub fn sync_instructions_to_installed_clis(
    content: &str,
    home: &Path,
    targets: Option<&[String]>,
) -> Vec<CliSyncTargetOutcome> {
    resolve_sync_targets(targets)
        .iter()
        .map(|target| sync_single_cli_target(content, home, target))
        .collect()
}

pub fn sync_managed_instructions_to_installed_clis(
    content: &str,
    home: &Path,
    targets: Option<&[String]>,
) -> Vec<CliSyncTargetOutcome> {
    let wrapped = wrap_cli_sync_managed_section(content);
    sync_instructions_to_installed_clis(&wrapped, home, targets)
}

/// Computes read-only unified diffs comparing managed global instructions against installed CLI files.
pub fn preview_managed_instructions_diff_for_installed_clis(
    content: &str,
    home: &Path,
    targets: Option<&[String]>,
) -> Vec<Value> {
    let desired = if content.trim().is_empty() {
        String::new()
    } else {
        wrap_cli_sync_managed_section(content)
    };
    let mut items = Vec::new();
    for target in resolve_sync_targets(targets) {
        let Some((root, parent_dir, rel_path)) = cli_sync_spec(home, &target) else {
            continue;
        };
        let parent_meta = match fs::symlink_metadata(&parent_dir) {
            Ok(meta) if !meta.file_type().is_symlink() && meta.is_dir() => meta,
            _ => continue,
        };
        let _ = parent_meta;
        let target_file = parent_dir.join(rel_path);
        let (exists, existing_text) =
            match read_pinned_config_file(&parent_dir, rel_path, MAX_INSTRUCTIONS_BYTES) {
                Ok(ConfigFileReadOutcome::Missing) => (false, String::new()),
                Ok(ConfigFileReadOutcome::File(loaded)) => match String::from_utf8(loaded.bytes) {
                    Ok(text) => (true, text),
                    Err(_) => continue,
                },
                Err(_) => continue,
            };
        let next_text = if desired.is_empty() {
            strip_cli_sync_managed_section(&existing_text).unwrap_or_else(|| existing_text.clone())
        } else {
            desired.clone()
        };
        let label = format!("{root}/{rel_path}");
        let diff = compute_unified_diff(&existing_text, &next_text, &label);
        let mut additions = 0u64;
        let mut deletions = 0u64;
        for line in diff.lines() {
            if line.starts_with('+') && !line.starts_with("+++ ") {
                additions += 1;
            } else if line.starts_with('-') && !line.starts_with("--- ") {
                deletions += 1;
            }
        }
        let changed = !diff.is_empty();
        items.push(json!({
            "root": root,
            "path": rel_path,
            "absolutePath": target_file.display().to_string(),
            "exists": exists,
            "changed": changed,
            "additions": additions,
            "deletions": deletions,
            "diff": diff,
            "patch": diff,
        }));
    }
    items
}

fn clean_single_cli_target(home: &Path, target: &str) -> CliSyncTargetOutcome {
    let Some((root, parent_dir, rel_path)) = cli_sync_spec(home, target) else {
        return outcome_with_status(
            target,
            "",
            "error",
            Some(format!("Unsupported CLI target: {target}")),
            None,
        );
    };
    let parent_meta = match fs::symlink_metadata(&parent_dir) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return outcome_with_status(
                root,
                rel_path,
                "skipped",
                Some("CLI configuration directory is not installed".to_string()),
                None,
            );
        }
        Err(err) => {
            return outcome_with_status(root, rel_path, "error", Some(err.to_string()), None);
        }
    };
    if parent_meta.file_type().is_symlink() {
        return outcome_with_status(
            root,
            rel_path,
            "error",
            Some("Refusing to write into symlinked CLI directory".to_string()),
            None,
        );
    }
    if !parent_meta.is_dir() {
        return outcome_with_status(
            root,
            rel_path,
            "error",
            Some("CLI configuration path is not a directory".to_string()),
            None,
        );
    }
    let target_file = parent_dir.join(rel_path);
    with_config_file_write_lock(&target_file, || {
        let existing = match read_pinned_config_file(&parent_dir, rel_path, MAX_INSTRUCTIONS_BYTES)
        {
            Ok(ConfigFileReadOutcome::Missing) => {
                return outcome_with_status(root, rel_path, "unchanged", None, None);
            }
            Ok(ConfigFileReadOutcome::File(loaded)) => loaded,
            Err(err) => {
                return outcome_with_status(root, rel_path, "error", Some(err.message), None);
            }
        };
        let Ok(existing_text) = String::from_utf8(existing.bytes.clone()) else {
            return outcome_with_status(root, rel_path, "unchanged", None, None);
        };
        let Some(cleaned) = strip_cli_sync_managed_section(&existing_text) else {
            return outcome_with_status(root, rel_path, "unchanged", None, None);
        };
        let backup_dest = match resolve_backup_file_path(&parent_dir, rel_path) {
            Ok(path) => path,
            Err(err) => return outcome_with_status(root, rel_path, "error", Some(err), None),
        };
        let backup_name = backup_dest
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        if let Err(err) = write_regular_file_atomic_checked(
            &parent_dir,
            backup_name,
            &backup_dest,
            &existing.bytes,
            ExpectedConfigBaseline::AnyNonSymlink,
        ) {
            return outcome_with_status(root, rel_path, "error", Some(err.into_message()), None);
        }
        let backup_path = Some(backup_dest.display().to_string());
        let sha256 = af_desk_db::write::sha256_lower_hex(&existing.bytes);
        let write_outcome = if cleaned.trim().is_empty() {
            match read_pinned_config_file(&parent_dir, rel_path, MAX_INSTRUCTIONS_BYTES) {
                Ok(ConfigFileReadOutcome::Missing) => Ok(()),
                Ok(ConfigFileReadOutcome::File(current)) => {
                    let current_sha = af_desk_db::write::sha256_lower_hex(&current.bytes);
                    if !current.snap.same_snapshot(&existing.snap)
                        || !current_sha.eq_ignore_ascii_case(&sha256)
                    {
                        Err("File changed on disk since it was loaded".to_string())
                    } else {
                        fs::remove_file(&target_file).map_err(|err| err.to_string())
                    }
                }
                Err(err) => Err(err.message),
            }
        } else {
            write_regular_file_atomic_checked(
                &parent_dir,
                rel_path,
                &target_file,
                cleaned.as_bytes(),
                ExpectedConfigBaseline::MatchSnapshotAndSha {
                    snap: existing.snap,
                    sha256,
                },
            )
            .map_err(ConfigWriteError::into_message)
        };
        match write_outcome {
            Ok(()) => outcome_with_status(
                root,
                rel_path,
                "cleaned",
                Some("Removed Nara managed section".to_string()),
                backup_path,
            ),
            Err(err) => outcome_with_status(root, rel_path, "error", Some(err), backup_path),
        }
    })
}

pub fn clean_synced_instructions_from_installed_clis(
    home: &Path,
    targets: Option<&[String]>,
) -> Vec<CliSyncTargetOutcome> {
    resolve_sync_targets(targets)
        .iter()
        .map(|target| clean_single_cli_target(home, target))
        .collect()
}

fn claude_project_slug(project_dir: &Path) -> String {
    let raw = project_dir.to_string_lossy();
    let slug: String = raw
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect();
    if slug.is_empty() {
        "-".to_string()
    } else {
        slug
    }
}

fn resolve_auto_memory_dir(home: &Path, project_dir: Option<&Path>) -> Option<String> {
    let proj_dir = project_dir?;
    let claude_dir = home.join(".claude");
    let settings_path = claude_dir.join("settings.json");
    if let Some(raw) = read_regular_utf8_guarded(&settings_path, Some(&claude_dir))
        && let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw)
        && let Some(custom) = map.get("autoMemoryDirectory").and_then(Value::as_str)
    {
        let trimmed = custom.trim();
        if !trimmed.is_empty() && trimmed != "/" && trimmed != "~" {
            let resolved = if let Some(rest) = trimmed.strip_prefix("~/") {
                home.join(rest)
            } else {
                PathBuf::from(trimmed)
            };
            if resolved.is_absolute() {
                return Some(resolved.display().to_string());
            }
        }
    }
    Some(
        home.join(".claude")
            .join("projects")
            .join(claude_project_slug(proj_dir))
            .join("memory")
            .display()
            .to_string(),
    )
}

struct ConfigFileEntrySpec<'a> {
    root: &'a str,
    rel_path: &'a str,
    role: &'a str,
    provider: &'a str,
    scope: &'a str,
    kind: &'a str,
    name: &'a str,
    description: &'a str,
    full_path: &'a Path,
    project_id: Option<&'a str>,
    is_default: bool,
}

fn regular_file_size_bytes(path: &Path) -> u64 {
    fs::symlink_metadata(path)
        .ok()
        .filter(|meta| !meta.file_type().is_symlink() && meta.is_file())
        .map(|meta| meta.len())
        .unwrap_or(0)
}

fn build_config_file_entry(spec: ConfigFileEntrySpec<'_>) -> Value {
    let exists = is_regular_non_symlink_file(spec.full_path);
    let modified_at = if exists {
        modified_at_iso(spec.full_path)
    } else {
        None
    };
    let size_bytes = if exists {
        regular_file_size_bytes(spec.full_path)
    } else {
        0
    };
    json!({
        "root": spec.root,
        "path": spec.rel_path,
        "role": spec.role,
        "provider": spec.provider,
        "scope": spec.scope,
        "kind": spec.kind,
        "name": spec.name,
        "description": spec.description,
        "exists": exists,
        "isDefault": spec.is_default,
        "absolutePath": spec.full_path.display().to_string(),
        "projectId": spec.project_id,
        "sizeBytes": size_bytes,
        "modifiedAt": modified_at,
    })
}

fn parse_frontmatter_fields(
    path: &Path,
    guard_dir: Option<&Path>,
) -> (Option<String>, Option<String>) {
    let Some(raw) = read_regular_utf8_guarded(path, guard_dir) else {
        return (None, None);
    };
    let FrontmatterSplit::Closed { frontmatter, .. } = split_markdown_frontmatter(&raw) else {
        return (None, None);
    };
    extract_frontmatter_header(frontmatter).valid_fields()
}

struct NativeScanSpec<'a> {
    dir: &'a Path,
    root: &'a str,
    provider: &'a str,
    scope: &'a str,
    project_id: Option<&'a str>,
    rel_prefix: &'a str,
}

fn collect_native_skill_files(
    spec: NativeScanSpec<'_>,
    seen: &mut BTreeSet<(String, String, String)>,
    out: &mut Vec<Value>,
) {
    if is_symlink_path(spec.dir).unwrap_or(true) {
        return;
    }
    let Ok(entries) = fs::read_dir(spec.dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for entry_path in paths {
        if is_symlink_path(&entry_path).unwrap_or(true) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&entry_path) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        let Some(dir_name) = entry_path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if dir_name.starts_with('.')
            || dir_name == MANDATORY_CODING_PRINCIPLES_SKILL_ID
            || has_forbidden_scalar_char(dir_name, false)
        {
            continue;
        }
        let skill_md = entry_path.join("SKILL.md");
        if !is_regular_non_symlink_file(&skill_md) {
            continue;
        }
        let (fm_name, fm_desc) = parse_frontmatter_fields(&skill_md, Some(&entry_path));
        let skill_name = fm_name.unwrap_or_else(|| dir_name.to_string());
        if skill_name == MANDATORY_CODING_PRINCIPLES_SKILL_ID
            || (spec.root == "project"
                && (!af_skill_bundle::skill_md::is_valid_skill_name(&skill_name)
                    || !af_skill_bundle::skill_md::is_valid_skill_name(dir_name)))
        {
            continue;
        }
        let rel_path = format!("{}/{dir_name}/SKILL.md", spec.rel_prefix);
        let dedup_key = (
            spec.root.to_string(),
            spec.project_id.unwrap_or_default().to_string(),
            rel_path.clone(),
        );
        if !seen.insert(dedup_key) {
            continue;
        }
        let mut entry = build_config_file_entry(ConfigFileEntrySpec {
            root: spec.root,
            rel_path: &rel_path,
            role: "skill",
            provider: spec.provider,
            scope: spec.scope,
            kind: "skill",
            name: &skill_name,
            description: fm_desc.as_deref().unwrap_or(""),
            full_path: &skill_md,
            project_id: spec.project_id,
            is_default: false,
        });
        if fm_desc.is_none()
            && let Some(obj) = entry.as_object_mut()
        {
            obj.remove("description");
        }
        out.push(entry);
    }
}

fn collect_native_subagent_files(spec: NativeScanSpec<'_>, ext: &str, out: &mut Vec<Value>) {
    if is_symlink_path(spec.dir).unwrap_or(true) {
        return;
    }
    let Ok(entries) = fs::read_dir(spec.dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for entry_path in paths {
        if !is_regular_non_symlink_file(&entry_path) {
            continue;
        }
        let Some(file_name) = entry_path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some(stem) = file_name.strip_suffix(&format!(".{ext}")) else {
            continue;
        };
        if stem.is_empty() || file_name.starts_with('.') {
            continue;
        }
        let (fm_name, fm_desc) = if ext == "md" {
            parse_frontmatter_fields(&entry_path, Some(spec.dir))
        } else {
            (None, None)
        };
        let sub_name = fm_name.unwrap_or_else(|| stem.to_string());
        let rel_path = format!("{}/{file_name}", spec.rel_prefix);
        let mut entry = build_config_file_entry(ConfigFileEntrySpec {
            root: spec.root,
            rel_path: &rel_path,
            role: "subagent",
            provider: spec.provider,
            scope: spec.scope,
            kind: "subagent",
            name: &sub_name,
            description: fm_desc.as_deref().unwrap_or(""),
            full_path: &entry_path,
            project_id: spec.project_id,
            is_default: false,
        });
        if fm_desc.is_none()
            && let Some(obj) = entry.as_object_mut()
        {
            obj.remove("description");
        }
        out.push(entry);
    }
}

fn config_root_owner_provider_id(dir_name: &str) -> &'static str {
    SupportedProvider::ALL
        .into_iter()
        .find(|p| {
            p.descriptor()
                .config_root
                .is_some_and(|r| r.dir == dir_name)
        })
        .map_or(
            af_protocol::providers::DEFAULT_SESSION_PROVIDER_ID,
            SupportedProvider::id,
        )
}

fn collect_claude_rule_files_recursive(
    base_dir: &Path,
    cur_dir: &Path,
    project_id: Option<&str>,
    out: &mut Vec<Value>,
) {
    if is_symlink_path(cur_dir).unwrap_or(true) {
        return;
    }
    let Ok(entries) = fs::read_dir(cur_dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for entry_path in paths {
        if is_symlink_path(&entry_path).unwrap_or(true) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&entry_path) else {
            continue;
        };
        if meta.is_dir() {
            collect_claude_rule_files_recursive(base_dir, &entry_path, project_id, out);
        } else if meta.is_file()
            && entry_path.extension().and_then(|s| s.to_str()) == Some("md")
            && let Ok(rel_sub) = entry_path.strip_prefix(base_dir)
        {
            let rel_path = format!(".claude/rules/{}", rel_sub.display());
            let name = entry_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&rel_path);
            let mut entry = build_config_file_entry(ConfigFileEntrySpec {
                root: "project",
                rel_path: &rel_path,
                role: "rule",
                provider: config_root_owner_provider_id(".claude"),
                scope: "project",
                kind: "rule",
                name,
                description: "",
                full_path: &entry_path,
                project_id,
                is_default: false,
            });
            if let Some(obj) = entry.as_object_mut() {
                obj.remove("description");
            }
            out.push(entry);
        }
    }
}

fn collect_auto_memory_files(auto_mem_dir: &Path, project_id: Option<&str>, out: &mut Vec<Value>) {
    if is_symlink_path(auto_mem_dir).unwrap_or(true) {
        return;
    }
    let Ok(entries) = fs::read_dir(auto_mem_dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for entry_path in paths {
        if !is_regular_non_symlink_file(&entry_path) {
            continue;
        }
        if entry_path.extension().and_then(|s| s.to_str()) != Some("md") {
            continue;
        }
        let Some(file_name) = entry_path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if file_name.starts_with('.') {
            continue;
        }
        let mut entry = build_config_file_entry(ConfigFileEntrySpec {
            root: "auto_memory",
            rel_path: file_name,
            role: "auto_memory",
            provider: config_root_owner_provider_id(".claude"),
            scope: "local",
            kind: "auto_memory",
            name: file_name,
            description: "",
            full_path: &entry_path,
            project_id,
            is_default: false,
        });
        if let Some(obj) = entry.as_object_mut() {
            obj.remove("description");
        }
        out.push(entry);
    }
}

fn discover_native_skill_file_entries(
    home: &Path,
    project_dir: Option<&Path>,
    clean_pid: Option<&str>,
) -> Vec<Value> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for (rel_prefix, provider) in user_skill_dirs() {
        let dir = home.join(rel_prefix);
        collect_native_skill_files(
            NativeScanSpec {
                dir: &dir,
                root: "home",
                provider,
                scope: "user",
                project_id: None,
                rel_prefix,
            },
            &mut seen,
            &mut out,
        );
    }
    if let Some(proj_dir) = project_dir {
        for (rel_prefix, provider) in project_skill_dirs() {
            let dir = proj_dir.join(rel_prefix);
            collect_native_skill_files(
                NativeScanSpec {
                    dir: &dir,
                    root: "project",
                    provider,
                    scope: "project",
                    project_id: clean_pid,
                    rel_prefix,
                },
                &mut seen,
                &mut out,
            );
        }
    }
    out
}

/// Discovers the primary unified `INSTRUCTIONS.md` file, secondary legacy CLI files, skills, subagents, rules, and `autoMemoryDir`.
pub fn discover_agent_config_files(
    data_dir: &Path,
    home: &Path,
    project_dir: Option<&Path>,
    project_id: Option<&str>,
) -> Value {
    let mut files = Vec::new();
    let clean_pid = project_id.map(str::trim).filter(|s| !s.is_empty());

    if let Some(proj_dir) = project_dir {
        let primary_path = project_instructions_path(proj_dir);
        files.push(build_config_file_entry(ConfigFileEntrySpec {
            root: "agentflow",
            rel_path: AGENTFLOW_INSTRUCTIONS_FILENAME,
            role: "primary",
            provider: "all",
            scope: "project",
            kind: "instructions",
            name: AGENTFLOW_INSTRUCTIONS_FILENAME,
            description: "프로젝트 공통 지침 (Claude · Codex · Antigravity · Grok Build 자동 적용)",
            full_path: &primary_path,
            project_id: clean_pid,
            is_default: false,
        }));
        for provider in SupportedProvider::ALL {
            let desc = provider.descriptor();
            if let Some(sync) = desc.cli_sync
                && let Some(legacy_file) = sync.project_legacy_file
            {
                let description =
                    format!("프로젝트 기존 {} 지침 (참고 · 가져오기)", desc.display_name);
                files.push(build_config_file_entry(ConfigFileEntrySpec {
                    root: "project",
                    rel_path: legacy_file,
                    role: "legacy",
                    provider: desc.id,
                    scope: "project",
                    kind: "memory",
                    name: legacy_file,
                    description: &description,
                    full_path: &proj_dir.join(legacy_file),
                    project_id: clean_pid,
                    is_default: false,
                }));
            }
        }
    } else {
        let primary_path = global_instructions_path(data_dir);
        let global_exists = is_regular_non_symlink_file(&primary_path);
        let description = if global_exists {
            "전역 공통 지침 (Claude · Codex · Antigravity · Grok Build 자동 적용)"
        } else {
            "비어 있음 · 추가 지침을 입력하면 응답 말투와 함께 Claude · Codex · Antigravity · Grok Build에 자동 적용됩니다"
        };
        files.push(build_config_file_entry(ConfigFileEntrySpec {
            root: "agentflow",
            rel_path: AGENTFLOW_INSTRUCTIONS_FILENAME,
            role: "primary",
            provider: "all",
            scope: "user",
            kind: "instructions",
            name: AGENTFLOW_INSTRUCTIONS_FILENAME,
            description,
            full_path: &primary_path,
            project_id: None,
            is_default: false,
        }));
    }

    for provider in SupportedProvider::ALL {
        let desc = provider.descriptor();
        if let Some(sync) = desc.cli_sync
            && desc
                .config_root
                .is_some_and(|spec| spec.dir == sync.user_dir)
        {
            let description = format!("사용자 {} 지침 (참고 · 가져오기)", desc.display_name);
            files.push(build_config_file_entry(ConfigFileEntrySpec {
                root: desc.id,
                rel_path: sync.file_name,
                role: "legacy",
                provider: desc.id,
                scope: "user",
                kind: "memory",
                name: sync.file_name,
                description: &description,
                full_path: &home.join(sync.user_dir).join(sync.file_name),
                project_id: None,
                is_default: false,
            }));
        }
        if let Some(cr) = desc.config_root {
            for rel_path in cr.editable_files {
                let rel_file_name = Path::new(rel_path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default();
                let forbidden_dir = Path::new(rel_path).components().any(|comp| {
                    matches!(comp, std::path::Component::ParentDir)
                        || matches!(
                            comp,
                            std::path::Component::Normal(seg)
                                if matches!(
                                    seg.to_string_lossy().to_ascii_lowercase().as_str(),
                                    ".git" | ".agent-flow" | ".ssh" | ".aws"
                                )
                        )
                });
                let forbidden_name = af_protocol::policy::is_forbidden_config_filename(rel_path)
                    || desc
                        .credential_file_names()
                        .any(|name| name.eq_ignore_ascii_case(rel_file_name));
                if forbidden_dir || forbidden_name {
                    continue;
                }
                let description = format!("사용자 {} 설정", desc.display_name);
                files.push(build_config_file_entry(ConfigFileEntrySpec {
                    root: desc.id,
                    rel_path,
                    role: "settings",
                    provider: desc.id,
                    scope: "user",
                    kind: "rule",
                    name: rel_path,
                    description: &description,
                    full_path: &home.join(cr.dir).join(rel_path),
                    project_id: None,
                    is_default: false,
                }));
            }
        }
    }

    files.extend(discover_native_skill_file_entries(
        home,
        project_dir,
        clean_pid,
    ));
    for supported in SupportedProvider::ALL {
        let desc = supported.descriptor();
        let (Some(rel_prefix), Some(ext)) = (
            desc.skills.subagent_dir,
            desc.skills.subagent_format.extension(),
        ) else {
            continue;
        };
        let user_dir = home.join(rel_prefix);
        collect_native_subagent_files(
            NativeScanSpec {
                dir: user_dir.as_path(),
                root: "home",
                provider: desc.id,
                scope: "user",
                project_id: None,
                rel_prefix,
            },
            ext,
            &mut files,
        );
    }
    if let Some(proj_dir) = project_dir {
        for supported in SupportedProvider::ALL {
            let desc = supported.descriptor();
            let (Some(rel_prefix), Some(ext)) = (
                desc.skills.subagent_dir,
                desc.skills.subagent_format.extension(),
            ) else {
                continue;
            };
            let proj_agents_dir = proj_dir.join(rel_prefix);
            collect_native_subagent_files(
                NativeScanSpec {
                    dir: proj_agents_dir.as_path(),
                    root: "project",
                    provider: desc.id,
                    scope: "project",
                    project_id: clean_pid,
                    rel_prefix,
                },
                ext,
                &mut files,
            );
        }
        collect_claude_rule_files_recursive(
            &proj_dir.join(".claude").join("rules"),
            &proj_dir.join(".claude").join("rules"),
            clean_pid,
            &mut files,
        );
    }

    let auto_memory_dir = resolve_auto_memory_dir(home, project_dir);
    if let Some(ref mem_dir) = auto_memory_dir {
        collect_auto_memory_files(Path::new(mem_dir), clean_pid, &mut files);
    }
    json!({
        "files": files,
        "autoMemoryDir": auto_memory_dir,
    })
}

const MAX_HOOK_DIR_ENTRIES: usize = 64;
const MAX_HOOK_DIR_SCAN_ENTRIES: usize = 512;

fn is_valid_hook_rel_path(rel_path: &str) -> bool {
    let trimmed = rel_path.trim();
    if trimmed.is_empty()
        || trimmed.starts_with(['/', '\\'])
        || trimmed.contains('\\')
        || trimmed.contains('\0')
    {
        return false;
    }
    let mut has_segment = false;
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return false;
        }
        has_segment = true;
    }
    has_segment && !af_protocol::policy::is_forbidden_provider_history_rel_path(trimmed)
}

fn read_hook_file_from_root(base_root: &Path, rel_path: &str) -> GuardedReadOutcome {
    if !is_valid_hook_rel_path(rel_path) {
        return GuardedReadOutcome::Rejected;
    }
    match read_pinned_config_file(base_root, rel_path, MAX_INSTRUCTIONS_BYTES) {
        Ok(ConfigFileReadOutcome::Missing) => GuardedReadOutcome::NotFound,
        Ok(ConfigFileReadOutcome::File(loaded)) => match String::from_utf8(loaded.bytes) {
            Ok(text) => GuardedReadOutcome::Present(text),
            Err(_) => GuardedReadOutcome::Rejected,
        },
        Err(_) => GuardedReadOutcome::Rejected,
    }
}

enum HookDirListOutcome {
    Entries {
        entries: Vec<(String, bool)>,
        truncated: bool,
    },
    NotFound,
    Rejected,
}

fn list_hook_json_dir(base_root: &Path, rel_dir: &str) -> HookDirListOutcome {
    if !is_valid_hook_rel_path(rel_dir) {
        return HookDirListOutcome::Rejected;
    }
    let base_meta = match fs::symlink_metadata(base_root) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => return HookDirListOutcome::NotFound,
        Err(_) => return HookDirListOutcome::Rejected,
    };
    if base_meta.file_type().is_symlink() || !base_meta.is_dir() {
        return HookDirListOutcome::Rejected;
    }
    let canonical_base = match fs::canonicalize(base_root) {
        Ok(path) => path,
        Err(err) if err.kind() == ErrorKind::NotFound => return HookDirListOutcome::NotFound,
        Err(_) => return HookDirListOutcome::Rejected,
    };
    let (mut dir_handle, _) = match PinnedDirHandle::open_trusted_root(&canonical_base) {
        Ok(opened) => opened,
        Err(af_skill_bundle::SkillBundleError::Io(err)) if err.kind() == ErrorKind::NotFound => {
            return HookDirListOutcome::NotFound;
        }
        Err(_) => return HookDirListOutcome::Rejected,
    };
    let Ok(root_id) = dir_handle.identity() else {
        return HookDirListOutcome::Rejected;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if root_id.dev != base_meta.dev() || root_id.ino != base_meta.ino() {
            return HookDirListOutcome::Rejected;
        }
    }
    for segment in rel_dir.split('/') {
        dir_handle = match dir_handle.open_child_dir_no_follow(segment) {
            Ok(next) => next,
            Err(af_skill_bundle::SkillBundleError::Io(err))
                if err.kind() == ErrorKind::NotFound =>
            {
                return HookDirListOutcome::NotFound;
            }
            Err(_) => return HookDirListOutcome::Rejected,
        };
    }
    let Ok((raw_entries, scan_truncated)) =
        dir_handle.read_dir_entries_no_follow(MAX_HOOK_DIR_SCAN_ENTRIES)
    else {
        return HookDirListOutcome::Rejected;
    };
    let Ok(recheck_meta) = fs::symlink_metadata(base_root) else {
        return HookDirListOutcome::Rejected;
    };
    if recheck_meta.file_type().is_symlink() || !recheck_meta.is_dir() {
        return HookDirListOutcome::Rejected;
    }
    let Ok((recheck_root, _)) = PinnedDirHandle::open_trusted_root(&canonical_base) else {
        return HookDirListOutcome::Rejected;
    };
    let Ok(recheck_id) = recheck_root.identity() else {
        return HookDirListOutcome::Rejected;
    };
    if recheck_id != root_id {
        return HookDirListOutcome::Rejected;
    }
    let json_entries: Vec<(String, bool)> = raw_entries
        .into_iter()
        .filter(|entry| entry.name.ends_with(".json"))
        .map(|entry| {
            let is_regular = entry.kind == af_skill_bundle::fs_no_follow::DirEntryKind::RegularFile;
            (entry.name, is_regular)
        })
        .collect();
    let json_truncated = json_entries.len() > MAX_HOOK_DIR_ENTRIES;
    let entries = json_entries
        .into_iter()
        .take(MAX_HOOK_DIR_ENTRIES)
        .collect();
    HookDirListOutcome::Entries {
        entries,
        truncated: scan_truncated || json_truncated,
    }
}

fn is_url_like_hook_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    lower == "url" || lower.ends_with("_url") || lower.ends_with("url")
}

fn redacted_hook_value_marker(value: &Value) -> Value {
    let raw_str = match value {
        Value::String(s) => s.as_str(),
        _ => "",
    };
    Value::String(af_redact::redacted_marker(raw_str))
}

fn redact_hook_handler_value(value: Value, key_hint: Option<&str>) -> Value {
    match value {
        Value::String(s) => {
            if key_hint.is_some_and(is_url_like_hook_key) {
                Value::String(af_redact::redact_sensitive_text_untruncated(
                    &af_redact::redact_url_value(&s),
                ))
            } else {
                Value::String(af_redact::redact_sensitive_text_untruncated(&s))
            }
        }
        Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                if k.eq_ignore_ascii_case("headers") {
                    let headers = match v {
                        Value::Object(hmap) => Value::Object(
                            hmap.into_iter()
                                .map(|(hk, hv)| {
                                    let rv = if af_redact::is_sensitive_header_name(&hk)
                                        || af_redact::is_sensitive_json_key(&hk)
                                    {
                                        redacted_hook_value_marker(&hv)
                                    } else {
                                        redact_hook_handler_value(hv, Some(&hk))
                                    };
                                    (hk, rv)
                                })
                                .collect(),
                        ),
                        other => redact_hook_handler_value(other, Some(&k)),
                    };
                    out.insert(k, headers);
                } else if k.eq_ignore_ascii_case("env") {
                    let env = match v {
                        Value::Object(emap) => Value::Object(
                            emap.into_iter()
                                .map(|(ek, ev)| {
                                    let rv = if af_redact::is_sensitive_json_key(&ek) {
                                        redacted_hook_value_marker(&ev)
                                    } else {
                                        redact_hook_handler_value(ev, Some(&ek))
                                    };
                                    (ek, rv)
                                })
                                .collect(),
                        ),
                        other => redact_hook_handler_value(other, Some(&k)),
                    };
                    out.insert(k, env);
                } else if af_redact::is_sensitive_json_key(&k) {
                    out.insert(k, redacted_hook_value_marker(&v));
                } else {
                    out.insert(k.clone(), redact_hook_handler_value(v, Some(&k)));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| redact_hook_handler_value(item, key_hint))
                .collect(),
        ),
        other => other,
    }
}

fn normalize_hook_handler(raw: &Value) -> Value {
    if let Some(obj) = raw.as_object() {
        let mut out = obj.clone();
        let has_type = out
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
        if !has_type {
            out.insert("type".to_string(), Value::String("command".to_string()));
        }
        redact_hook_handler_value(Value::Object(out), None)
    } else {
        json!({ "type": "command" })
    }
}

fn toml_value_to_json(value: &toml_edit::Value) -> Value {
    match value {
        toml_edit::Value::String(s) => Value::String(s.value().clone()),
        toml_edit::Value::Integer(i) => Value::Number((*i.value()).into()),
        toml_edit::Value::Float(f) => serde_json::Number::from_f64(*f.value())
            .map(Value::Number)
            .unwrap_or(Value::Null),
        toml_edit::Value::Boolean(b) => Value::Bool(*b.value()),
        toml_edit::Value::Datetime(dt) => Value::String(dt.value().to_string()),
        toml_edit::Value::Array(arr) => Value::Array(arr.iter().map(toml_value_to_json).collect()),
        toml_edit::Value::InlineTable(tbl) => Value::Object(
            tbl.iter()
                .map(|(k, v)| (k.to_string(), toml_value_to_json(v)))
                .collect(),
        ),
    }
}

fn toml_table_like_to_json(table: &dyn toml_edit::TableLike) -> Value {
    let mut map = serde_json::Map::new();
    for (key, item) in table.iter() {
        if let Some(val) = item.as_value() {
            map.insert(key.to_string(), toml_value_to_json(val));
        } else if let Some(sub) = item.as_table_like() {
            map.insert(key.to_string(), toml_table_like_to_json(sub));
        } else if let Some(arr) = item.as_array_of_tables() {
            map.insert(
                key.to_string(),
                Value::Array(arr.iter().map(|t| toml_table_like_to_json(t)).collect()),
            );
        }
    }
    Value::Object(map)
}

fn parse_hooks_document(
    raw: &str,
    format: HookFormat,
    path: &Path,
) -> Result<(Option<bool>, serde_json::Map<String, Value>), String> {
    let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(raw).trim();
    if trimmed.is_empty() {
        return Ok((None, serde_json::Map::new()));
    }
    match format {
        HookFormat::SettingsHooksJson => {
            let root = match serde_json::from_str::<Value>(trimmed) {
                Ok(Value::Object(map)) => map,
                Ok(_) => return Err(format!("Expected JSON object in {}", path.display())),
                Err(err) => return Err(format!("Invalid JSON in {}: {err}", path.display())),
            };
            let explicit_disable = root.get("disableAllHooks").and_then(Value::as_bool);
            let hooks_map = root
                .get("hooks")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            Ok((explicit_disable, hooks_map))
        }
        HookFormat::NamedEventGroupsJson => {
            let root = match serde_json::from_str::<Value>(trimmed) {
                Ok(Value::Object(map)) => map,
                Ok(_) => return Err(format!("Expected JSON object in {}", path.display())),
                Err(err) => return Err(format!("Invalid JSON in {}: {err}", path.display())),
            };
            let explicit_disable = root.get("disableAllHooks").and_then(Value::as_bool);
            let mut merged: BTreeMap<String, Vec<Value>> = BTreeMap::new();
            let mut groups: Vec<(&String, &Value)> = root
                .iter()
                .filter(|(k, _)| k.as_str() != "disableAllHooks")
                .collect();
            groups.sort_by(|a, b| a.0.cmp(b.0));
            for (_, group_val) in groups {
                let Some(event_map) = group_val.as_object() else {
                    continue;
                };
                for (event, entries) in event_map {
                    let Some(arr) = entries.as_array() else {
                        continue;
                    };
                    merged
                        .entry(event.clone())
                        .or_default()
                        .extend(arr.iter().cloned());
                }
            }
            let hooks_map = merged
                .into_iter()
                .map(|(event, entries)| (event, Value::Array(entries)))
                .collect();
            Ok((explicit_disable, hooks_map))
        }
        HookFormat::ConfigToml => {
            let doc = trimmed.parse::<toml_edit::DocumentMut>().map_err(|err| {
                let safe_msg = af_redact::redact_sensitive_text_untruncated(err.message());
                format!("Invalid TOML in {}: {safe_msg}", path.display())
            })?;
            let explicit_disable = doc
                .get("disableAllHooks")
                .or_else(|| doc.get("disable_all_hooks"))
                .and_then(|item| item.as_bool());
            let mut hooks_map = serde_json::Map::new();
            if let Some(table) = doc.get("hooks").and_then(|item| item.as_table_like()) {
                for (event, item) in table.iter() {
                    if let Some(arr) = item.as_array_of_tables() {
                        let groups = arr
                            .iter()
                            .map(|t| toml_table_like_to_json(t))
                            .collect::<Vec<_>>();
                        hooks_map.insert(event.to_string(), Value::Array(groups));
                    } else if let Some(arr) = item.as_array() {
                        let groups = arr.iter().map(toml_value_to_json).collect::<Vec<_>>();
                        hooks_map.insert(event.to_string(), Value::Array(groups));
                    }
                }
            }
            Ok((explicit_disable, hooks_map))
        }
    }
}

struct HooksFile<'a> {
    provider: &'static str,
    base_root: &'a Path,
    rel_path: &'a str,
    format: HookFormat,
    scope: &'a str,
    project_id: Option<&'a str>,
}

fn push_hooks_source_and_entries(
    file: HooksFile<'_>,
    sources: &mut Vec<Value>,
    hooks: &mut Vec<Value>,
    disabled_by_provider: &mut BTreeMap<&'static str, String>,
) {
    let HooksFile {
        provider,
        base_root,
        rel_path,
        format,
        scope,
        project_id,
    } = file;
    let path = base_root.join(rel_path);
    let file_str = path.display().to_string();
    let raw = match read_hook_file_from_root(base_root, rel_path) {
        GuardedReadOutcome::Present(text) => text,
        GuardedReadOutcome::NotFound => {
            sources.push(json!({
                "provider": provider,
                "scope": scope,
                "projectId": project_id,
                "file": file_str,
                "exists": false,
                "disableAllHooks": false,
            }));
            return;
        }
        GuardedReadOutcome::Rejected => {
            sources.push(json!({
                "provider": provider,
                "scope": scope,
                "projectId": project_id,
                "file": file_str,
                "exists": true,
                "disableAllHooks": false,
                "error": format!("Cannot read {} (symlink or file limit rejected)", path.display()),
            }));
            return;
        }
    };

    let (explicit_disable, hooks_map) = match parse_hooks_document(&raw, format, &path) {
        Ok(parsed) => parsed,
        Err(error) => {
            sources.push(json!({
                "provider": provider,
                "scope": scope,
                "projectId": project_id,
                "file": file_str,
                "exists": true,
                "disableAllHooks": false,
                "error": error,
            }));
            return;
        }
    };

    if explicit_disable == Some(true) {
        disabled_by_provider.insert(provider, file_str.clone());
    } else if explicit_disable == Some(false) {
        disabled_by_provider.remove(provider);
    }

    sources.push(json!({
        "provider": provider,
        "scope": scope,
        "projectId": project_id,
        "file": file_str,
        "exists": true,
        "disableAllHooks": explicit_disable == Some(true),
    }));

    let mut events: Vec<(&String, &Value)> = hooks_map.iter().collect();
    events.sort_by(|a, b| a.0.cmp(b.0));
    for (event, entries) in events {
        let Some(groups) = entries.as_array() else {
            continue;
        };
        for (group_index, group) in groups.iter().enumerate() {
            let matcher = group
                .get("matcher")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(af_redact::redact_sensitive_text_untruncated);
            let group_enabled = group
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            if let Some(nested) = group.get("hooks").and_then(Value::as_array) {
                for (handler_index, hook) in nested.iter().enumerate() {
                    let handler = normalize_hook_handler(hook);
                    let enabled = hook
                        .get("enabled")
                        .and_then(Value::as_bool)
                        .unwrap_or(group_enabled);
                    hooks.push(json!({
                        "provider": provider,
                        "scope": scope,
                        "projectId": project_id,
                        "file": file_str,
                        "event": event,
                        "matcher": matcher,
                        "handler": handler,
                        "enabled": enabled,
                        "groupIndex": group_index,
                        "handlerIndex": handler_index,
                    }));
                }
            } else {
                let handler = normalize_hook_handler(group);
                hooks.push(json!({
                    "provider": provider,
                    "scope": scope,
                    "projectId": project_id,
                    "file": file_str,
                    "event": event,
                    "matcher": matcher,
                    "handler": handler,
                    "enabled": group_enabled,
                    "groupIndex": group_index,
                    "handlerIndex": 0,
                }));
            }
        }
    }
}

fn collect_provider_hook_source(
    provider: &'static str,
    spec: &HookSourceSpec,
    base_root: &Path,
    project_id: Option<&str>,
    sources: &mut Vec<Value>,
    hooks: &mut Vec<Value>,
    disabled_by_provider: &mut BTreeMap<&'static str, String>,
) {
    let scope = spec.scope.as_str();
    match spec.path {
        HookSourcePath::File(rel_path) => {
            push_hooks_source_and_entries(
                HooksFile {
                    provider,
                    base_root,
                    rel_path,
                    format: spec.format,
                    scope,
                    project_id,
                },
                sources,
                hooks,
                disabled_by_provider,
            );
        }
        HookSourcePath::JsonDir(rel_dir) => {
            let dir_display = base_root.join(rel_dir);
            let pattern_label = format!("{}/*.json", dir_display.display());
            match list_hook_json_dir(base_root, rel_dir) {
                HookDirListOutcome::NotFound => {
                    sources.push(json!({
                        "provider": provider,
                        "scope": scope,
                        "projectId": project_id,
                        "file": pattern_label,
                        "exists": false,
                        "disableAllHooks": false,
                    }));
                }
                HookDirListOutcome::Rejected => {
                    sources.push(json!({
                        "provider": provider,
                        "scope": scope,
                        "projectId": project_id,
                        "file": pattern_label,
                        "exists": true,
                        "disableAllHooks": false,
                        "error": format!("Cannot read {} (symlink or file limit rejected)", dir_display.display()),
                    }));
                }
                HookDirListOutcome::Entries { entries, truncated } => {
                    if entries.is_empty() && !truncated {
                        sources.push(json!({
                            "provider": provider,
                            "scope": scope,
                            "projectId": project_id,
                            "file": pattern_label,
                            "exists": true,
                            "disableAllHooks": false,
                        }));
                    }
                    for (name, is_regular) in entries {
                        let rel_file = format!("{rel_dir}/{name}");
                        if !is_regular {
                            let file_str = base_root.join(&rel_file).display().to_string();
                            sources.push(json!({
                                "provider": provider,
                                "scope": scope,
                                "projectId": project_id,
                                "file": file_str,
                                "exists": true,
                                "disableAllHooks": false,
                                "error": format!("Cannot read {} (symlink or file limit rejected)", file_str),
                            }));
                            continue;
                        }
                        push_hooks_source_and_entries(
                            HooksFile {
                                provider,
                                base_root,
                                rel_path: &rel_file,
                                format: spec.format,
                                scope,
                                project_id,
                            },
                            sources,
                            hooks,
                            disabled_by_provider,
                        );
                    }
                    if truncated {
                        sources.push(json!({
                            "provider": provider,
                            "scope": scope,
                            "projectId": project_id,
                            "file": pattern_label,
                            "exists": true,
                            "disableAllHooks": false,
                            "error": format!("Hook directory {} exceeds {MAX_HOOK_DIR_ENTRIES} entries", dir_display.display()),
                        }));
                    }
                }
            }
        }
    }
}

fn discover_hooks_with_sources_for(
    home: &Path,
    project_dir: Option<&Path>,
    local_project_dir: Option<&Path>,
    project_id: Option<&str>,
    only_provider: Option<&str>,
) -> Value {
    let mut sources = Vec::new();
    let mut hooks = Vec::new();
    let mut disabled_by_provider: BTreeMap<&'static str, String> = BTreeMap::new();
    let clean_pid = project_id.map(str::trim).filter(|s| !s.is_empty());

    for provider in SupportedProvider::ALL {
        let descriptor = provider.descriptor();
        if !descriptor.capabilities.hooks || descriptor.hooks.sources.is_empty() {
            continue;
        }
        if only_provider.is_some_and(|filter| filter != descriptor.id) {
            continue;
        }
        for spec in descriptor.hooks.sources {
            let (base_root, scope_pid) = match spec.scope {
                HookSourceScope::User => (home, None),
                HookSourceScope::Project => match project_dir {
                    Some(dir) => (dir, clean_pid),
                    None => continue,
                },
                HookSourceScope::Local => match local_project_dir.or(project_dir) {
                    Some(dir) => (dir, clean_pid),
                    None => continue,
                },
            };
            collect_provider_hook_source(
                descriptor.id,
                spec,
                base_root,
                scope_pid,
                &mut sources,
                &mut hooks,
                &mut disabled_by_provider,
            );
        }
    }

    let disabled_by = disabled_by_provider.into_values().next();
    json!({
        "sources": sources,
        "hooks": hooks,
        "disabledBy": disabled_by,
    })
}

/// Discovers read-only hooks and their source settings metadata (`sources`, `hooks`, `disabledBy`).
pub fn discover_hooks_with_sources(
    home: &Path,
    project_dir: Option<&Path>,
    local_project_dir: Option<&Path>,
    project_id: Option<&str>,
) -> Value {
    discover_hooks_with_sources_for(home, project_dir, local_project_dir, project_id, None)
}

fn read_claude_skill_override(
    home: &Path,
    project_dir: Option<&Path>,
    skill_name: &str,
) -> (bool, Option<&'static str>, Option<String>) {
    let mut candidates: Vec<(PathBuf, PathBuf)> = Vec::new();
    if let Some(proj) = project_dir {
        let proj_claude = proj.join(".claude");
        candidates.push((proj_claude.join("settings.local.json"), proj_claude.clone()));
        candidates.push((proj_claude.join("settings.json"), proj_claude));
    }
    let user_claude = home.join(".claude");
    candidates.push((user_claude.join("settings.json"), user_claude));

    for (settings_path, guard_dir) in candidates {
        let Some(raw) = read_regular_utf8_guarded(&settings_path, Some(&guard_dir)) else {
            continue;
        };
        let Ok(Value::Object(root)) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let Some(val) = root
            .get("skillOverrides")
            .and_then(Value::as_object)
            .and_then(|map| map.get(skill_name))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let file_str = Some(settings_path.display().to_string());
        match val.trim() {
            "off" => return (false, None, file_str),
            "name-only" => return (true, Some("name-only"), file_str),
            "user-invocable-only" => return (true, Some("user-invocable-only"), file_str),
            "on" => return (true, None, file_str),
            _ => {}
        }
    }
    (true, None, None)
}

fn read_codex_skill_override(
    home: &Path,
    skill_name: &str,
    abs_path: &str,
) -> (bool, Option<String>) {
    let codex_dir = home.join(".codex");
    let config_path = codex_dir.join("config.toml");
    let Some(raw) = read_regular_utf8_guarded(&config_path, Some(&codex_dir)) else {
        return (true, None);
    };
    let mut in_entry = false;
    let mut entry_name: Option<String> = None;
    let mut entry_path: Option<String> = None;
    let mut entry_enabled: Option<bool> = None;
    let mut matched_enabled: Option<bool> = None;

    let flush_entry = |name: &Option<String>,
                       path: &Option<String>,
                       enabled: Option<bool>,
                       out: &mut Option<bool>| {
        let path_matches = path.as_deref() == Some(abs_path);
        let name_matches = name.as_deref() == Some(skill_name);
        if (path_matches || name_matches)
            && let Some(en) = enabled
        {
            *out = Some(en);
        }
    };

    for raw_line in raw.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            if in_entry {
                flush_entry(
                    &entry_name,
                    &entry_path,
                    entry_enabled,
                    &mut matched_enabled,
                );
            }
            in_entry = line == "[[skills.config]]";
            entry_name = None;
            entry_path = None;
            entry_enabled = None;
            continue;
        }
        if !in_entry {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let val = v.trim().trim_matches('"').trim_matches('\'');
            match k.trim() {
                "name" => entry_name = Some(val.to_string()),
                "path" => entry_path = Some(val.to_string()),
                "enabled" => {
                    if val == "true" {
                        entry_enabled = Some(true);
                    } else if val == "false" {
                        entry_enabled = Some(false);
                    }
                }
                _ => {}
            }
        }
    }
    if in_entry {
        flush_entry(
            &entry_name,
            &entry_path,
            entry_enabled,
            &mut matched_enabled,
        );
    }

    match matched_enabled {
        Some(en) => (en, Some(config_path.display().to_string())),
        None => (true, None),
    }
}

fn read_skill_switch(
    provider: &str,
    home: &Path,
    project_dir: Option<&Path>,
    name: &str,
    abs_path: &str,
) -> (bool, Option<&'static str>, Option<String>) {
    let store = SupportedProvider::from_id(provider)
        .ok()
        .and_then(|resolved| resolved.descriptor().skills.override_store);
    match store {
        Some(SkillOverrideStore::SettingsJson) => {
            read_claude_skill_override(home, project_dir, name)
        }
        Some(SkillOverrideStore::ConfigToml) => {
            let (enabled, set_in) = read_codex_skill_override(home, name, abs_path);
            (enabled, None, set_in)
        }
        None => (true, None, None),
    }
}

fn as_seen_by_session_provider(
    mut skill: Value,
    session_provider: &str,
    home: &Path,
    project_dir: Option<&Path>,
) -> Option<Value> {
    if skill.get("provider").and_then(Value::as_str) == Some(session_provider) {
        return Some(skill);
    }
    let file = skill.get("file")?;
    let root = file.get("root").and_then(Value::as_str)?;
    let (skill_dir, _) = file.get("path")?.as_str()?.rsplit_once("/SKILL.md")?;
    let (folder, _) = skill_dir.rsplit_once('/')?;
    let visible = match root {
        "project" => reads_project_skill_dir(session_provider, folder),
        "home" => reads_user_skill_dir(session_provider, folder),
        _ => false,
    };
    if !visible {
        return None;
    }
    let abs_path = file
        .get("absolutePath")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let name = skill
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let (enabled, visibility, set_in) =
        read_skill_switch(session_provider, home, project_dir, name, abs_path);
    let object = skill.as_object_mut()?;
    object.insert("provider".to_string(), json!(session_provider));
    if let Some(file) = object.get_mut("file").and_then(Value::as_object_mut) {
        file.insert("provider".to_string(), json!(session_provider));
    }
    object.insert("enabled".to_string(), json!(enabled));
    object.insert("setIn".to_string(), json!(set_in));
    match visibility {
        Some(value) => object.insert("visibility".to_string(), json!(value)),
        None => object.remove("visibility"),
    };
    Some(skill)
}

/// Discovers native provider skills and evaluates `skillOverrides` / Codex `[[skills.config]]` state.
pub fn discover_agent_skills_with_overrides(
    home: &Path,
    project_dir: Option<&Path>,
    project_id: Option<&str>,
) -> Vec<Value> {
    let clean_pid = project_id.map(str::trim).filter(|s| !s.is_empty());
    let file_entries = discover_native_skill_file_entries(home, project_dir, clean_pid);
    let mut skills = Vec::with_capacity(file_entries.len());
    for file_entry in file_entries {
        let Some(provider) = file_entry
            .get("provider")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let scope = file_entry
            .get("scope")
            .and_then(Value::as_str)
            .unwrap_or("user");
        let name = file_entry
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if name.is_empty() || name == MANDATORY_CODING_PRINCIPLES_SKILL_ID {
            continue;
        }
        let abs_path = file_entry
            .get("absolutePath")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let (enabled, visibility, set_in) =
            read_skill_switch(provider, home, project_dir, name, abs_path);
        let mut obj = serde_json::Map::new();
        obj.insert("provider".to_string(), Value::String(provider.to_string()));
        obj.insert("scope".to_string(), Value::String(scope.to_string()));
        obj.insert("name".to_string(), Value::String(name.to_string()));
        if let Some(desc) = file_entry.get("description").and_then(Value::as_str) {
            obj.insert("description".to_string(), Value::String(desc.to_string()));
        }
        obj.insert("file".to_string(), file_entry);
        obj.insert("enabled".to_string(), Value::Bool(enabled));
        if let Some(vis) = visibility {
            obj.insert("visibility".to_string(), Value::String(vis.to_string()));
        }
        obj.insert(
            "setIn".to_string(),
            set_in.map(Value::String).unwrap_or(Value::Null),
        );
        skills.push(Value::Object(obj));
    }
    skills
}

fn read_collision_candidate(
    path: &Path,
    slug: &str,
    source_label: &str,
) -> Option<(ResolvedAutoSkill, String)> {
    let max_bytes = (af_skill_bundle::skill_md::MAX_SKILL_BODY_BYTES
        + af_skill_bundle::skill_md::MAX_FRONTMATTER_BYTES) as u64;
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() || meta.len() > max_bytes {
        return None;
    }
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(&meta) != 1 {
        return None;
    }
    let bytes = read_utf8_no_follow_ancestors(path, max_bytes).ok()?;
    let sha256 = format!(
        "sha256:{}",
        af_skill_bundle::tree::sha256_lower_hex(bytes.as_bytes())
    );
    let parsed = parse_local_markdown_entry(&bytes, slug, source_label)?;
    Some((parsed, sha256))
}

fn same_product_skill_content(candidate: &ResolvedAutoSkill, product: &ResolvedAutoSkill) -> bool {
    candidate.name == product.name
        && candidate.description.trim() == product.description.trim()
        && candidate.instructions_md.trim() == product.instructions_md.trim()
}

pub fn discover_skill_collisions(
    data_dir: &Path,
    home: &Path,
    project_id: Option<&str>,
    project_dir: Option<&Path>,
    is_owner: bool,
) -> Vec<Value> {
    let Ok(releases) = reviewed_releases() else {
        return Vec::new();
    };
    let latest_releases = latest_active_product_releases(releases);
    let settings = af_desk_db::settings::try_read_persisted_settings_json(data_dir).ok();
    let choices = settings
        .as_ref()
        .map(|s| {
            read_skill_source_choices_from_settings(s, is_owner.then_some(project_id).flatten())
        })
        .unwrap_or_default();
    let verified_project_pins: BTreeMap<String, (String, String)> =
        match (is_owner, project_id, project_dir) {
            (true, Some(pid), Some(root)) => {
                project_skill_trust::allowed_catalog_snapshot(data_dir, pid, root)
                    .map(|snap| {
                        snap.pins
                            .into_iter()
                            .map(|pin| {
                                (
                                    pin.approval.slug.to_ascii_lowercase(),
                                    (pin.approval.source, pin.approval.sha256),
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            }
            _ => BTreeMap::new(),
        };
    let mut out = Vec::new();
    for (slug_key, release) in latest_releases {
        let slug = &release.id;
        let product = ResolvedAutoSkill {
            id: release.id.clone(),
            version: release.release.version.clone(),
            name: release.parsed.name.clone(),
            description: release.parsed.description.clone(),
            sha256: release.release.tree.sha256.clone(),
            score: 0,
            reasons: Vec::new(),
            matched_stacks: Vec::new(),
            body_bytes: release.parsed.body_bytes,
            instructions_md: release.parsed.instructions_md.clone(),
        };
        let mut sources = Vec::new();
        let mut user_differing = false;
        let mut seen_origins = BTreeSet::new();
        for (dir, _) in user_skill_dirs() {
            if has_existing_symlinked_provider_root(home, dir) {
                continue;
            }
            let skill_md = home.join(dir).join(slug).join("SKILL.md");
            let Some((candidate, _)) = read_collision_candidate(&skill_md, slug, "user") else {
                continue;
            };
            if same_product_skill_content(&candidate, &product) {
                continue;
            }
            if seen_origins.insert(format!("user:{dir}")) {
                user_differing = true;
                sources.push(json!({
                    "kind": "user",
                    "origin": dir,
                    "description": candidate.description,
                }));
            }
        }
        let data_skill_md = data_dir.join("skills").join(slug).join("SKILL.md");
        if let Some((candidate, _)) = read_collision_candidate(&data_skill_md, slug, "user")
            && !same_product_skill_content(&candidate, &product)
            && seen_origins.insert("user:data_dir/skills".to_string())
        {
            user_differing = true;
            sources.push(json!({
                "kind": "user",
                "origin": "data_dir/skills",
                "description": candidate.description,
            }));
        }
        let mut project_approved_valid = false;
        if is_owner && let Some(root) = project_dir {
            for (dir, _) in project_skill_dirs()
                .into_iter()
                .chain([(SHARED_PROJECT_SKILLS_DIR, "")])
            {
                if has_existing_symlinked_provider_root(root, dir) {
                    continue;
                }
                let skill_md = root.join(dir).join(slug).join("SKILL.md");
                let Some((candidate, sha256)) =
                    read_collision_candidate(&skill_md, slug, "project")
                else {
                    continue;
                };
                if same_product_skill_content(&candidate, &product) {
                    continue;
                }
                if seen_origins.insert(format!("project:{dir}")) {
                    let approved = verified_project_pins
                        .get(&slug_key)
                        .is_some_and(|(src, pin_sha)| src == dir && pin_sha == &sha256);
                    if approved {
                        project_approved_valid = true;
                    }
                    sources.push(json!({
                        "kind": "project",
                        "origin": dir,
                        "description": candidate.description,
                        "approved": approved,
                    }));
                }
            }
        }
        if sources.is_empty() {
            continue;
        }
        let selected =
            resolve_effective_skill_source(&choices, slug, project_approved_valid, user_differing)
                .as_str();
        out.push(json!({
            "slug": slug,
            "productVersion": release.release.version,
            "productDescription": release.parsed.description,
            "selected": selected,
            "globalChoice": choices.global_choice_for(slug),
            "projectChoice": choices.project_choice_for(slug),
            "sources": sources,
        }));
    }
    out
}

/// Discovers read-only native skills, excluding hidden mandatory internal skills.
#[cfg(any(test, feature = "test-support"))]
pub fn discover_skills_readonly(data_dir: &Path, project_dir: Option<&Path>) -> Vec<Value> {
    let home = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| data_dir.to_path_buf());
    discover_agent_skills_with_overrides(&home, project_dir, None)
}

fn normalize_mcp_entry_spec(raw: &Value) -> Option<Value> {
    let obj = raw.as_object()?;
    let explicit_type = obj.get("type").and_then(Value::as_str).map(str::trim);
    let kind = match explicit_type {
        Some("stdio" | "http" | "sse") => explicit_type.unwrap_or("stdio"),
        _ if obj
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty()) =>
        {
            "stdio"
        }
        _ if obj
            .get("url")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty()) =>
        {
            "http"
        }
        _ => return None,
    };
    let mut out = obj.clone();
    out.remove("referenceOnly");
    out.insert("type".to_string(), Value::String(kind.to_string()));
    if kind == "stdio" {
        let cmd = out.get("command").and_then(Value::as_str)?.trim();
        if cmd.is_empty() {
            return None;
        }
    } else {
        let url = out.get("url").and_then(Value::as_str)?.trim();
        if url.is_empty() {
            return None;
        }
    }
    Some(Value::Object(out))
}

fn push_mcp_map_entries(
    map: &serde_json::Map<String, Value>,
    provider: &str,
    scope: &str,
    file_str: &str,
    project_id: Option<&str>,
    seen: &mut HashSet<(String, String, String)>,
    out: &mut Vec<Value>,
) {
    let mut keys: Vec<&String> = map.keys().collect();
    keys.sort();
    for name in keys {
        let Some(raw_spec) = map.get(name) else {
            continue;
        };
        let Some(spec) = normalize_mcp_entry_spec(raw_spec) else {
            continue;
        };
        let key = (provider.to_string(), scope.to_string(), name.clone());
        if !seen.insert(key) {
            continue;
        }
        out.push(json!({
            "provider": provider,
            "scope": scope,
            "name": name,
            "spec": spec,
            "file": file_str,
            "projectId": project_id,
        }));
    }
}

fn discover_loaded_mcp_entries(
    data_dir: &Path,
    home: &Path,
    project_dir: Option<&Path>,
    project_id: Option<&str>,
    norm_provider: &str,
) -> Vec<Value> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let clean_pid = project_id.map(str::trim).filter(|s| !s.is_empty());

    if let Some(proj_dir) = project_dir {
        let mcp_json = proj_dir.join(".mcp.json");
        if let Some(raw) = read_regular_utf8_guarded(&mcp_json, Some(proj_dir))
            && let Ok(Value::Object(root)) = serde_json::from_str::<Value>(&raw)
            && let Some(Value::Object(servers)) =
                root.get("mcpServers").or_else(|| root.get("servers"))
        {
            push_mcp_map_entries(
                servers,
                af_protocol::providers::DEFAULT_MCP_PROVIDER_ID,
                "project",
                &mcp_json.display().to_string(),
                clean_pid,
                &mut seen,
                &mut out,
            );
        }
    }

    let claude_json = home.join(".claude.json");
    if let Some(raw) = read_regular_utf8_guarded(&claude_json, Some(home))
        && let Ok(Value::Object(root)) = serde_json::from_str::<Value>(&raw)
    {
        let file_str = claude_json.display().to_string();
        let mcp_provider = af_protocol::providers::DEFAULT_MCP_PROVIDER_ID;
        if let Some(Value::Object(servers)) = root.get("mcpServers") {
            push_mcp_map_entries(
                servers,
                mcp_provider,
                "user",
                &file_str,
                None,
                &mut seen,
                &mut out,
            );
        }
        if let Some(proj_dir) = project_dir {
            let proj_key = proj_dir.display().to_string();
            if let Some(Value::Object(proj_servers)) = root
                .get("projects")
                .and_then(|p| p.get(&proj_key))
                .and_then(|p| p.get("mcpServers"))
            {
                push_mcp_map_entries(
                    proj_servers,
                    mcp_provider,
                    "local",
                    &file_str,
                    clean_pid,
                    &mut seen,
                    &mut out,
                );
            }
        }
    }

    let stored_mcp = data_dir.join("agent-config-mcp.json");
    if let Some(raw) = read_regular_utf8_guarded(&stored_mcp, Some(data_dir))
        && let Ok(Value::Object(root)) = serde_json::from_str::<Value>(&raw)
    {
        let file_str = stored_mcp.display().to_string();
        let mut entry_user_names = HashSet::new();
        if let Some(Value::Array(entries)) = root.get("entries") {
            for item in entries {
                let Some(provider) = item.get("provider").and_then(Value::as_str) else {
                    continue;
                };
                let Some(scope) = item.get("scope").and_then(Value::as_str) else {
                    continue;
                };
                let Some(name) = item.get("name").and_then(Value::as_str) else {
                    continue;
                };
                let Some(raw_spec) = item.get("spec") else {
                    continue;
                };
                let Some(spec) = normalize_mcp_entry_spec(raw_spec) else {
                    continue;
                };
                let entry_pid = item
                    .get("projectId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                if scope == "user" {
                    entry_user_names.insert(name.to_string());
                } else if clean_pid.is_none() || entry_pid != clean_pid {
                    continue;
                }
                let key = (provider.to_string(), scope.to_string(), name.to_string());
                if !seen.insert(key) {
                    continue;
                }
                out.push(json!({
                    "provider": provider,
                    "scope": scope,
                    "name": name,
                    "spec": spec,
                    "file": item.get("file").and_then(Value::as_str).unwrap_or(&file_str),
                    "projectId": if scope == "user" { Value::Null } else { json!(entry_pid) },
                    "referenceOnly": true,
                }));
            }
        }
        if let Some(Value::Object(servers)) = root.get("servers") {
            let remaining: serde_json::Map<String, Value> = servers
                .iter()
                .filter(|(name, _)| !entry_user_names.contains(*name))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            if !remaining.is_empty() && !norm_provider.is_empty() {
                let first = out.len();
                push_mcp_map_entries(
                    &remaining,
                    norm_provider,
                    "user",
                    &file_str,
                    None,
                    &mut seen,
                    &mut out,
                );
                for entry in &mut out[first..] {
                    entry["referenceOnly"] = Value::Bool(true);
                }
            }
        }
    }

    out.retain(|entry| {
        let ep = entry
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or_default();
        ep == "codeden" || ep == norm_provider
    });
    out
}

fn normalize_provider_filter(provider: &str) -> String {
    match SupportedProvider::from_id(provider) {
        Ok(p) => p.id().to_string(),
        Err(_) => provider.trim().to_ascii_lowercase(),
    }
}

/// Builds the actual loaded configuration snapshot (`cwd`, `memory`, `skills`, `subagents`, `mcpServers`, `hooks`) for a session.
pub fn discover_loaded_session_config_with_context(
    data_dir: &Path,
    home: &Path,
    project_dir: Option<&Path>,
    project_id: Option<&str>,
    session_id: &str,
    session_cwd: Option<&str>,
    provider: &str,
) -> Value {
    let norm_provider = normalize_provider_filter(provider);
    let clean_pid = project_id.map(str::trim).filter(|s| !s.is_empty());
    let clean_session_cwd = session_cwd
        .map(str::trim)
        .filter(|s| !af_desk_db::is_placeholder_session_cwd(s));
    let effective_cwd_path = clean_session_cwd
        .map(PathBuf::from)
        .or_else(|| project_dir.map(Path::to_path_buf))
        .unwrap_or_else(|| home.to_path_buf());
    let effective_cwd = effective_cwd_path.display().to_string();
    let hooks_project_dir = if clean_session_cwd.is_some() {
        Some(effective_cwd_path.as_path())
    } else {
        project_dir
    };
    let mut memory = Vec::new();
    let mut subagents = Vec::new();

    let (style_settings, style_prompt) = load_active_response_style(data_dir);
    if style_prompt.is_some() {
        let preset_label = response_style_preset_label(&style_settings.preset);
        let style_name = format!("응답 말투 ({preset_label})");
        let style_description = if style_settings.preset == "custom" {
            "사용자 정의 응답 말투 (Claude · Codex · Antigravity · Grok Build 자동 주입)"
                .to_string()
        } else {
            format!(
                "기본 응답 말투 · {preset_label} (Claude · Codex · Antigravity · Grok Build 자동 주입)"
            )
        };
        let settings_path = data_dir.join("settings.json");
        memory.push(json!({
            "root": "agentflow",
            "path": "settings.json#responseStyle",
            "role": "response_style",
            "provider": "all",
            "scope": "user",
            "kind": "instructions",
            "name": style_name,
            "description": style_description,
            "exists": false,
            "isDefault": style_settings.preset != "custom",
            "absolutePath": settings_path.display().to_string(),
            "projectId": Value::Null,
            "sizeBytes": 0,
            "modifiedAt": modified_at_iso(&settings_path),
        }));
    }

    let global_path = global_instructions_path(data_dir);
    let global_has_content = read_regular_utf8_guarded(&global_path, Some(data_dir))
        .is_some_and(|raw| !raw.trim().is_empty());
    if global_has_content {
        memory.push(build_config_file_entry(ConfigFileEntrySpec {
            root: "agentflow",
            rel_path: AGENTFLOW_INSTRUCTIONS_FILENAME,
            role: "primary",
            provider: "all",
            scope: "user",
            kind: "instructions",
            name: AGENTFLOW_INSTRUCTIONS_FILENAME,
            description: "전역 공통 지침 (자동 주입)",
            full_path: &global_path,
            project_id: None,
            is_default: false,
        }));
    }

    let discovered = discover_agent_config_files(data_dir, home, project_dir, clean_pid);
    if let Some(entries) = discovered.get("files").and_then(Value::as_array) {
        for entry in entries {
            if entry.get("exists").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            let entry_provider = entry
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let entry_scope = entry
                .get("scope")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let entry_root = entry
                .get("root")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let entry_kind = entry
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let entry_role = entry
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if entry_role == "settings" {
                continue;
            }
            if entry_root == "agentflow" && entry_scope == "user" {
                continue;
            }
            if !(entry_provider == "all" || entry_provider == norm_provider) {
                continue;
            }
            match entry_kind {
                "memory" | "rule" | "auto_memory" | "instructions" => memory.push(entry.clone()),
                "subagent" => subagents.push(entry.clone()),
                _ => {}
            }
        }
    }

    if let Ok(resolved_provider) = SupportedProvider::from_id(&norm_provider) {
        let desc = resolved_provider.descriptor();
        if let Some(sync) = desc.cli_sync
            && desc
                .config_root
                .is_none_or(|spec| spec.dir != sync.user_dir)
        {
            let cli_md = home.join(sync.user_dir).join(sync.file_name);
            if is_regular_non_symlink_file(&cli_md) {
                let description = format!("사용자 {} 지침", desc.display_name);
                let (entry_root, entry_rel) = if desc.config_root.is_some() {
                    ("home", format!("{}/{}", sync.user_dir, sync.file_name))
                } else {
                    (desc.id, sync.file_name.to_string())
                };
                memory.push(build_config_file_entry(ConfigFileEntrySpec {
                    root: entry_root,
                    rel_path: &entry_rel,
                    role: "legacy",
                    provider: desc.id,
                    scope: "user",
                    kind: "memory",
                    name: sync.file_name,
                    description: &description,
                    full_path: &cli_md,
                    project_id: None,
                    is_default: false,
                }));
            }
        }
    }

    let skills: Vec<Value> = discover_agent_skills_with_overrides(home, project_dir, clean_pid)
        .into_iter()
        .filter_map(|item| as_seen_by_session_provider(item, &norm_provider, home, project_dir))
        .collect();

    let hooks = if capabilities_of(&norm_provider).is_some_and(|capabilities| capabilities.hooks) {
        discover_hooks_with_sources_for(
            home,
            hooks_project_dir,
            project_dir,
            clean_pid,
            Some(&norm_provider),
        )
    } else {
        Value::Null
    };

    let mcp_entries =
        discover_loaded_mcp_entries(data_dir, home, project_dir, clean_pid, &norm_provider);

    json!({
        "sessionId": session_id,
        "provider": provider,
        "cwd": effective_cwd,
        "memory": memory,
        "files": memory,
        "skills": skills,
        "subagents": subagents,
        "mcpServers": mcp_entries,
        "hooks": hooks,
    })
}

/// Builds the loaded configuration snapshot for a session without an explicit `projectId` or `cwd` override.
#[cfg(test)]
fn discover_loaded_session_config(
    data_dir: &Path,
    home: &Path,
    project_dir: Option<&Path>,
    session_id: &str,
    provider: &str,
    _mcp_servers: Value,
) -> Value {
    discover_loaded_session_config_with_context(
        data_dir,
        home,
        project_dir,
        None,
        session_id,
        None,
        provider,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("af-inst-{label}-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn load_effective_instructions_emits_response_style_and_combines_with_user_instructions() {
        let root = temp_dir("combine");
        let data_dir = root.join("data");
        let project_dir = root.join("project");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(project_dir.join(".agent-flow")).unwrap();

        assert_eq!(DEFAULT_AGENTFLOW_INSTRUCTIONS_MD, "");

        let default_only = load_effective_instructions(&data_dir, Some(&project_dir))
            .expect("default response style instructions");
        assert!(default_only.starts_with("[Response Style]\n"));
        assert!(default_only.contains("## 기본 응답 말투 (쉬운 설명 · 간결체)"));
        assert!(default_only.contains("ASD-STE100"));
        assert!(default_only.contains("ELI5"));
        assert!(!default_only.contains("[Global Instructions]"));
        assert!(!default_only.contains("10 Core Checks"));
        assert!(!default_only.contains("8 Design Principles"));
        assert!(!default_only.contains("Single Responsibility Principle (SRP)"));

        fs::write(
            project_instructions_path(&project_dir),
            "Run unit tests first.",
        )
        .unwrap();
        let default_plus_project = load_effective_instructions(&data_dir, Some(&project_dir))
            .expect("default style plus project");
        assert!(default_plus_project.contains("[Response Style]\n"));
        assert!(default_plus_project.contains("## 기본 응답 말투 (쉬운 설명 · 간결체)"));
        assert!(!default_plus_project.contains("[Global Instructions]"));
        assert!(!default_plus_project.contains("Single Responsibility Principle (SRP)"));
        assert!(default_plus_project.contains("[Project Instructions]\nRun unit tests first."));

        fs::write(
            global_instructions_path(&data_dir),
            "  Use concise Korean.  \n",
        )
        .unwrap();
        let combined = load_effective_instructions(&data_dir, Some(&project_dir))
            .expect("style plus global plus project");
        assert!(combined.starts_with("[Response Style]\n"));
        assert!(combined.contains("## 기본 응답 말투 (쉬운 설명 · 간결체)"));
        assert!(combined.contains("\n\n[Global Instructions]\nUse concise Korean."));
        assert!(combined.contains("\n\n[Project Instructions]\nRun unit tests first."));

        fs::write(
            data_dir.join("settings.json"),
            r#"{"responseStyle":{"preset":"concise","customText":""}}"#,
        )
        .unwrap();
        let concise = load_effective_instructions(&data_dir, None).expect("concise style");
        assert!(concise.contains("## 응답 말투 (실용 · 핵심형)"));
        assert!(concise.contains("[Global Instructions]\nUse concise Korean."));

        fs::write(
            data_dir.join("settings.json"),
            r#"{"responseStyle":{"preset":"friendly","customText":""}}"#,
        )
        .unwrap();
        let friendly = load_effective_instructions(&data_dir, None).expect("friendly style");
        assert!(friendly.contains("## 응답 말투 (친근 · 협업형)"));

        fs::write(
            data_dir.join("settings.json"),
            r#"{"responseStyle":{"preset":"custom","customText":"  Always start with TL;DR.  "}}"#,
        )
        .unwrap();
        let custom = load_effective_instructions(&data_dir, None).expect("custom style");
        assert!(custom.starts_with("[Response Style]\nAlways start with TL;DR."));
        assert!(custom.contains("[Global Instructions]\nUse concise Korean."));

        fs::remove_file(global_instructions_path(&data_dir)).unwrap();
        fs::write(
            data_dir.join("settings.json"),
            r#"{"responseStyle":{"preset":"custom","customText":"   "}}"#,
        )
        .unwrap();
        assert_eq!(load_effective_instructions(&data_dir, None), None);

        fs::write(
            data_dir.join("settings.json"),
            r#"{"responseStyle":{"preset":"none","customText":"ignored"}}"#,
        )
        .unwrap();
        assert_eq!(load_effective_instructions(&data_dir, None), None);

        fs::write(global_instructions_path(&data_dir), "Only global rule.").unwrap();
        assert_eq!(
            load_effective_instructions(&data_dir, None),
            Some("[Global Instructions]\nOnly global rule.".to_string())
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn discover_reports_empty_instructions_and_active_response_style_in_loaded_config() {
        let root = temp_dir("default-discover");
        let data_dir = root.join("data");
        let home = root.join("home");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&home).unwrap();

        let files_before = discover_agent_config_files(&data_dir, &home, None, None);
        assert_eq!(files_before["files"][0]["root"], "agentflow");
        assert_eq!(files_before["files"][0]["exists"], false);
        assert_eq!(files_before["files"][0]["isDefault"], false);

        let loaded_before =
            discover_loaded_session_config(&data_dir, &home, None, "s-default", "codex", json!([]));
        let loaded_files = loaded_before["files"].as_array().unwrap();
        assert_eq!(loaded_files.len(), 1);
        assert_eq!(loaded_files[0]["role"], "response_style");
        assert_eq!(loaded_files[0]["name"], "응답 말투 (쉬운 설명 · 간결체)");
        assert_eq!(loaded_files[0]["isDefault"], true);

        fs::write(global_instructions_path(&data_dir), "Custom global").unwrap();
        let files_after = discover_agent_config_files(&data_dir, &home, None, None);
        assert_eq!(files_after["files"][0]["exists"], true);
        assert_eq!(files_after["files"][0]["isDefault"], false);

        let loaded_after =
            discover_loaded_session_config(&data_dir, &home, None, "s-both", "codex", json!([]));
        let loaded_after_files = loaded_after["files"].as_array().unwrap();
        assert_eq!(loaded_after_files.len(), 2);
        assert_eq!(loaded_after_files[0]["role"], "response_style");
        assert_eq!(loaded_after_files[1]["role"], "primary");
        assert_eq!(loaded_after_files[1]["name"], "INSTRUCTIONS.md");

        fs::write(
            data_dir.join("settings.json"),
            r#"{"responseStyle":{"preset":"none","customText":""}}"#,
        )
        .unwrap();
        let loaded_none_style =
            discover_loaded_session_config(&data_dir, &home, None, "s-none", "codex", json!([]));
        let loaded_none_files = loaded_none_style["files"].as_array().unwrap();
        assert_eq!(loaded_none_files.len(), 1);
        assert_eq!(loaded_none_files[0]["role"], "primary");

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn load_effective_instructions_rejects_symlinked_files_and_dirs() {
        use std::os::unix::fs::symlink;

        let root = temp_dir("symlink-read");
        let data_dir = root.join("data");
        let project_dir = root.join("project");
        let outside = root.join("secret.txt");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(project_dir.join(".agent-flow")).unwrap();
        fs::write(&outside, "SECRET_TOKEN=1234").unwrap();

        symlink(&outside, global_instructions_path(&data_dir)).unwrap();
        symlink(&outside, project_instructions_path(&project_dir)).unwrap();

        let with_default_style = load_effective_instructions(&data_dir, Some(&project_dir))
            .expect("default response style still emits when symlinks rejected");
        assert!(with_default_style.starts_with("[Response Style]\n"));
        assert!(!with_default_style.contains("SECRET_TOKEN=1234"));
        assert!(!with_default_style.contains("[Global Instructions]"));
        assert!(!with_default_style.contains("[Project Instructions]"));

        fs::write(
            data_dir.join("settings.json"),
            r#"{"responseStyle":{"preset":"none","customText":""}}"#,
        )
        .unwrap();
        assert_eq!(
            load_effective_instructions(&data_dir, Some(&project_dir)),
            None
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn load_effective_instructions_outside_checkout_includes_non_symlink_agents_and_claude_md() {
        use std::os::unix::fs::symlink;

        let root = temp_dir("outside-checkout-inst");
        let data_dir = root.join("data");
        let project_dir = root.join("project");
        let outside = root.join("secret.md");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(project_dir.join(".agent-flow")).unwrap();
        fs::write(
            data_dir.join("settings.json"),
            r#"{"responseStyle":{"preset":"none","customText":""}}"#,
        )
        .unwrap();
        fs::write(
            project_instructions_path(&project_dir),
            "AF project instruction.",
        )
        .unwrap();
        fs::write(project_dir.join("AGENTS.md"), "Repo AGENTS sentinel rule.").unwrap();
        fs::write(project_dir.join("CLAUDE.md"), "Repo CLAUDE sentinel rule.").unwrap();

        let loaded =
            load_effective_instructions_outside_checkout(&data_dir, Some(&project_dir), false)
                .expect("outside checkout instructions");
        assert!(loaded.contains("[Project Instructions]\nAF project instruction."));
        assert!(loaded.contains("[Project AGENTS.md]\nRepo AGENTS sentinel rule."));
        assert!(loaded.contains("[Project CLAUDE.md]\nRepo CLAUDE sentinel rule."));

        fs::write(project_dir.join("CLAUDE.md"), "@AGENTS.md\n").unwrap();
        let deduped =
            load_effective_instructions_outside_checkout(&data_dir, Some(&project_dir), false)
                .expect("deduped");
        assert!(deduped.contains("[Project AGENTS.md]\nRepo AGENTS sentinel rule."));
        assert!(!deduped.contains("[Project CLAUDE.md]"));

        fs::write(&outside, "SYMLINK_SECRET").unwrap();
        fs::remove_file(project_dir.join("CLAUDE.md")).unwrap();
        symlink(&outside, project_dir.join("CLAUDE.md")).unwrap();
        let no_sym =
            load_effective_instructions_outside_checkout(&data_dir, Some(&project_dir), false)
                .expect("symlink ignored");
        assert!(!no_sym.contains("SYMLINK_SECRET"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn outside_checkout_text_is_unchanged_by_the_root_file_fallback() {
        let root = temp_dir("outside-golden");
        let data_dir = root.join("data");
        let project_dir = root.join("project");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(project_dir.join(".agent-flow")).unwrap();
        fs::write(
            data_dir.join("settings.json"),
            r#"{"responseStyle":{"preset":"none","customText":""}}"#,
        )
        .unwrap();
        fs::write(data_dir.join("INSTRUCTIONS.md"), "Global rule.\n").unwrap();
        fs::write(project_instructions_path(&project_dir), "AF rule.\n").unwrap();
        let load = || {
            load_effective_instructions_outside_checkout(&data_dir, Some(&project_dir), false)
                .unwrap()
        };
        let base = "[Global Instructions]\nGlobal rule.\n\n[Project Instructions]\nAF rule.";
        fs::write(project_dir.join("GEMINI.md"), "Gemini rule.\n").unwrap();
        assert_eq!(load(), base);
        fs::write(project_dir.join("CLAUDE.md"), "Claude rule.\n").unwrap();
        assert_eq!(
            load(),
            format!("{base}\n\n[Project CLAUDE.md]\nClaude rule.")
        );
        fs::write(project_dir.join("AGENTS.md"), "Agents rule.\n").unwrap();
        assert_eq!(
            load(),
            format!(
                "{base}\n\n[Project AGENTS.md]\nAgents rule.\n\n[Project CLAUDE.md]\nClaude rule."
            )
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn compute_unified_diff_handles_identical_and_changed_lines() {
        assert_eq!(
            compute_unified_diff("a\nb\n", "a\nb\n", "INSTRUCTIONS.md"),
            ""
        );
        let diff = compute_unified_diff(
            "alpha\nbeta\ngamma\n",
            "alpha\nbeta2\ngamma\ndelta\n",
            "INSTRUCTIONS.md",
        );
        assert!(diff.contains("--- a/INSTRUCTIONS.md"));
        assert!(diff.contains("+++ b/INSTRUCTIONS.md"));
        assert!(diff.contains("-beta"));
        assert!(diff.contains("+beta2"));
        assert!(diff.contains("+delta"));
    }

    #[cfg(unix)]
    #[test]
    fn sync_instructions_to_installed_clis_writes_installed_skips_missing_and_rejects_symlinks() {
        use std::os::unix::fs::symlink;

        let targets: Vec<_> = SupportedProvider::ALL
            .into_iter()
            .filter_map(|p| p.descriptor().cli_sync.map(|sync| (p.id(), sync)))
            .collect();
        assert!(targets.len() >= 2);

        let root = temp_dir("sync");
        let home = root.join("home");
        let outside = root.join("outside.md");
        fs::create_dir_all(home.join(targets[0].1.user_dir)).unwrap();
        fs::create_dir_all(home.join(targets[1].1.user_dir)).unwrap();
        fs::write(&outside, "keep-untouched").unwrap();
        symlink(
            &outside,
            home.join(targets[1].1.user_dir)
                .join(targets[1].1.file_name),
        )
        .unwrap();

        let outcomes = sync_instructions_to_installed_clis("Follow ADR-0012.", &home, None);
        assert_eq!(outcomes.len(), targets.len());

        let (first_id, first_sync) = targets[0];
        let first = outcomes.iter().find(|o| o.root == first_id).unwrap();
        assert_eq!(first.status, "synced");
        assert_eq!(
            fs::read_to_string(home.join(first_sync.user_dir).join(first_sync.file_name)).unwrap(),
            "Follow ADR-0012."
        );

        let (second_id, _) = targets[1];
        let second = outcomes.iter().find(|o| o.root == second_id).unwrap();
        assert_eq!(second.status, "error");
        assert_eq!(fs::read_to_string(&outside).unwrap(), "keep-untouched");

        for (missing_id, missing_sync) in &targets[2..] {
            let skipped = outcomes.iter().find(|o| o.root == *missing_id).unwrap();
            assert_eq!(skipped.status, "skipped", "{missing_id}");
            assert!(!home.join(missing_sync.user_dir).exists(), "{missing_id}");
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn discover_loaded_session_config_populates_files_hooks_and_skills() {
        let root = temp_dir("loaded");
        let data_dir = root.join("data");
        let home = root.join("home");
        let project_dir = root.join("proj");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::create_dir_all(project_dir.join(".agent-flow")).unwrap();
        fs::create_dir_all(
            project_dir
                .join(".claude")
                .join("skills")
                .join("lint-check"),
        )
        .unwrap();
        fs::create_dir_all(home.join(".claude").join("skills").join("release-audit")).unwrap();

        fs::write(global_instructions_path(&data_dir), "Global rule").unwrap();
        fs::write(project_instructions_path(&project_dir), "Project rule").unwrap();
        fs::write(
            home.join(".claude").join("settings.json"),
            r#"{"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"echo ok"}]}]}}"#,
        )
        .unwrap();
        fs::write(
            project_dir
                .join(".claude")
                .join("skills")
                .join("lint-check")
                .join("SKILL.md"),
            "---\nname: lint-check\ndescription: Lint check\n---\n# lint-check",
        )
        .unwrap();
        fs::write(
            home.join(".claude")
                .join("skills")
                .join("release-audit")
                .join("SKILL.md"),
            "---\nname: release-audit\ndescription: Release audit\n---\n# release-audit",
        )
        .unwrap();

        let files_resp =
            discover_agent_config_files(&data_dir, &home, Some(&project_dir), Some("p1"));
        let files = files_resp["files"].as_array().unwrap();
        assert_eq!(files[0]["root"], "agentflow");
        assert_eq!(files[0]["path"], "INSTRUCTIONS.md");
        assert_eq!(files[0]["role"], "primary");
        assert_eq!(files[0]["provider"], "all");
        assert_eq!(files[0]["scope"], "project");
        assert_eq!(files[0]["exists"], true);
        assert!(
            files
                .iter()
                .any(|f| f["kind"] == "skill" && f["name"] == "lint-check")
        );
        assert!(
            files_resp["autoMemoryDir"]
                .as_str()
                .unwrap()
                .contains("memory")
        );

        let loaded = discover_loaded_session_config_with_context(
            &data_dir,
            &home,
            Some(&project_dir),
            Some("p1"),
            "sess-1",
            None,
            "claude",
        );
        assert!(loaded["memory"].as_array().unwrap().len() >= 2);
        assert_eq!(loaded["hooks"]["hooks"].as_array().unwrap().len(), 1);
        assert_eq!(loaded["hooks"]["sources"].as_array().unwrap().len(), 3);
        assert_eq!(loaded["skills"].as_array().unwrap().len(), 2);

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn load_global_instructions_for_cli_sync_returns_verbatim_or_default_and_blocks_symlinks() {
        use std::os::unix::fs::symlink;

        let root = temp_dir("global-cli-sync");
        let data_dir = root.join("data");
        let project_dir = root.join("proj");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(project_dir.join(".agent-flow")).unwrap();
        fs::write(
            project_instructions_path(&project_dir),
            "Secret project rule",
        )
        .unwrap();

        let default_sync = load_global_instructions_for_cli_sync(&data_dir).unwrap();
        assert_eq!(default_sync, DEFAULT_RESPONSE_STYLE_PROMPT_MD);
        assert!(!default_sync.contains("[Global Instructions]"));
        assert!(!default_sync.contains("Secret project rule"));

        fs::write(global_instructions_path(&data_dir), "Global raw text\n").unwrap();
        let combined_sync = load_global_instructions_for_cli_sync(&data_dir).unwrap();
        assert_eq!(
            combined_sync,
            format!("{DEFAULT_RESPONSE_STYLE_PROMPT_MD}\n\nGlobal raw text\n")
        );
        assert!(!combined_sync.contains("[Global Instructions]"));

        fs::write(
            data_dir.join("settings.json"),
            r#"{"responseStyle":{"preset":"none","customText":""}}"#,
        )
        .unwrap();
        let raw_sync = load_global_instructions_for_cli_sync(&data_dir).unwrap();
        assert_eq!(raw_sync, "Global raw text\n");

        fs::remove_file(global_instructions_path(&data_dir)).unwrap();
        assert_eq!(
            load_global_instructions_for_cli_sync(&data_dir).unwrap(),
            ""
        );

        let outside = root.join("secret.txt");
        fs::write(&outside, "secret").unwrap();
        symlink(&outside, global_instructions_path(&data_dir)).unwrap();
        let err = load_global_instructions_for_cli_sync(&data_dir).unwrap_err();
        assert!(matches!(err, AgentInstructionsError::SymlinkRejected(_)));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sync_instructions_creates_bak_backup_on_diff_and_marks_unchanged_when_identical() {
        let root = temp_dir("sync-backup");
        let home = root.join("home");
        let claude_dir = home.join(".claude");
        fs::create_dir_all(&claude_dir).unwrap();
        let claude_md = claude_dir.join("CLAUDE.md");
        fs::write(&claude_md, "Original user Claude instructions").unwrap();

        let first = sync_instructions_to_installed_clis(
            "Updated global instructions",
            &home,
            Some(&["claude".to_string()]),
        );
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].status, "synced");
        let backup = first[0].backup_path.as_ref().expect("backup path created");
        assert!(backup.contains("CLAUDE.md.bak-"));
        assert_eq!(
            fs::read_to_string(backup).unwrap(),
            "Original user Claude instructions"
        );
        assert_eq!(
            fs::read_to_string(&claude_md).unwrap(),
            "Updated global instructions"
        );

        let second = sync_instructions_to_installed_clis(
            "Updated global instructions",
            &home,
            Some(&["claude".to_string()]),
        );
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].status, "unchanged");
        assert_eq!(second[0].backup_path, None);

        let oversized_file = fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&claude_md)
            .unwrap();
        oversized_file.set_len(MAX_INSTRUCTIONS_BYTES + 1).unwrap();
        let oversized = sync_instructions_to_installed_clis(
            "Updated global instructions",
            &home,
            Some(&["claude".to_string()]),
        );
        assert_eq!(oversized.len(), 1);
        assert_eq!(oversized[0].status, "error");
        assert!(
            oversized[0]
                .reason
                .as_deref()
                .is_some_and(|r| r.contains("exceeds"))
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn desk_principles_require_an_explicit_pin_and_do_not_consume_an_auto_slot() {
        let root = temp_dir("explicit-principles");
        let data_dir = root.join("data");
        let workspace = root.join("rust-ws");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&workspace).unwrap();
        fs::write(workspace.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
        let id = MANDATORY_CODING_PRINCIPLES_SKILL_ID;
        for task_kind in [
            AutoSkillTaskKind::Coding,
            AutoSkillTaskKind::CodeReview,
            AutoSkillTaskKind::General,
        ] {
            let policy = AutoSkillsPolicy {
                task_kind,
                max_skills: 1,
                query_hint: Some(id.to_owned()),
                ..AutoSkillsPolicy::default()
            };
            let resolve = |policy: &AutoSkillsPolicy| {
                resolve_workspace_auto_skills_injection(&data_dir, &workspace, policy)
            };
            let auto = resolve(&policy).expect("stack match");
            assert_eq!(auto.loaded_receipt.len(), 1);
            assert_ne!(auto.loaded_receipt[0].slug, id);
            assert!(!auto.prompt_section.contains(&format!("{id}@sha256:")));
            let disabled = AutoSkillsPolicy {
                enabled: false,
                ..policy
            };
            assert!(resolve(&disabled).is_none());
            let pinned = resolve(&AutoSkillsPolicy {
                pinned_skill_ids: vec![id.to_owned(), format!(" {id} ")],
                ..disabled
            })
            .expect("explicit pin");
            assert_eq!(pinned.loaded_receipt.len(), 1);
            assert_eq!(pinned.loaded_receipt[0].slug, id);
            assert_eq!(pinned.loaded_receipt[0].source, "owner_pin");
            assert!(
                pinned.loaded_receipt[0]
                    .pinned_ref
                    .starts_with(&format!("{id}@sha256:"))
            );
            assert!(
                pinned
                    .prompt_section
                    .contains("Single Responsibility Principle (SRP)")
            );
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn auto_skills_budget_matches_resolver_and_reports_body_truncation_honestly() {
        assert_eq!(MAX_AUTO_SKILLS_PROMPT_BYTES, 24 * 1024);

        let root =
            std::env::temp_dir().join(format!("af-auto-skills-trunc-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        let empty_ws = root.join("empty");
        let rust_ws = root.join("rust-ws");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&empty_ws).expect("empty");
        fs::create_dir_all(&rust_ws).expect("rust-ws");
        fs::write(
            rust_ws.join("Cargo.toml"),
            "[package]\nname = \"budget-align\"\nversion = \"0.1.0\"\n",
        )
        .expect("cargo");

        let rust_default = resolve_workspace_auto_skills_injection(
            &data_dir,
            &rust_ws,
            &AutoSkillsPolicy::default(),
        )
        .expect("rust default injection");
        assert!(
            rust_default.resolution.total_body_bytes <= MAX_AUTO_SKILLS_PROMPT_BYTES,
            "resolver budget must align with 24 KiB prompt budget: {}",
            rust_default.resolution.total_body_bytes
        );
        assert!(rust_default.prompt_section.len() <= MAX_AUTO_SKILLS_PROMPT_BYTES);
        assert!(
            rust_default.resolution.truncated_by_budget,
            "overflowing candidates beyond 24 KiB must report truncated_by_budget = true"
        );

        let single_truncated = resolve_workspace_auto_skills_injection(
            &data_dir,
            &empty_ws,
            &AutoSkillsPolicy {
                enabled: false,
                task_kind: AutoSkillTaskKind::Coding,
                max_skills: 1,
                byte_budget: 2_048,
                pinned_skill_ids: vec![MANDATORY_CODING_PRINCIPLES_SKILL_ID.to_owned()],
                query_hint: None,
            },
        )
        .expect("single pinned skill with tight budget");
        assert_eq!(single_truncated.loaded_receipt.len(), 1);
        assert_eq!(
            single_truncated.loaded_receipt[0].slug,
            MANDATORY_CODING_PRINCIPLES_SKILL_ID
        );
        assert!(
            single_truncated
                .prompt_section
                .contains("[truncated to prompt budget]"),
            "tight budget must truncate skill body"
        );
        assert!(
            single_truncated.resolution.truncated_by_budget,
            "body truncation must set truncated_by_budget = true even when all skills are included"
        );
        assert!(single_truncated.prompt_section.len() <= 2_048);

        let single_untruncated = resolve_workspace_auto_skills_injection(
            &data_dir,
            &empty_ws,
            &AutoSkillsPolicy {
                enabled: false,
                task_kind: AutoSkillTaskKind::Coding,
                max_skills: 1,
                byte_budget: MAX_AUTO_SKILLS_PROMPT_BYTES,
                pinned_skill_ids: vec![MANDATORY_CODING_PRINCIPLES_SKILL_ID.to_owned()],
                query_hint: None,
            },
        )
        .expect("single pinned skill with full budget");
        assert_eq!(single_untruncated.loaded_receipt.len(), 1);
        assert!(
            !single_untruncated
                .prompt_section
                .contains("[truncated to prompt budget]")
        );
        assert!(
            !single_untruncated.resolution.truncated_by_budget,
            "untruncated single skill must report truncated_by_budget = false"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn skill_receipts_reset_marker_and_pre_upgrade_channel_compatibility() {
        let root =
            std::env::temp_dir().join(format!("af-skill-receipt-reset-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        fs::create_dir_all(&data_dir).expect("data dir");

        let receipt = LoadedSkillReceiptEntry {
            slug: MANDATORY_CODING_PRINCIPLES_SKILL_ID.to_string(),
            version: "1.0.0".to_string(),
            sha256: "deadbeef".to_string(),
            pinned_ref: format!("{MANDATORY_CODING_PRINCIPLES_SKILL_ID}@sha256:deadbeef"),
            source: "mandatory".to_string(),
        };
        let expected_fp = skill_receipt_set_fingerprint(std::slice::from_ref(&receipt));

        let sid_legacy = "sess-pre-upgrade";
        let legacy_path = session_skill_receipts_path(&data_dir, sid_legacy);
        fs::create_dir_all(legacy_path.parent().expect("parent")).expect("receipt dir");
        let legacy_json = serde_json::json!({
            "slug": receipt.slug,
            "version": receipt.version,
            "sha256": receipt.sha256,
            "pinnedRef": receipt.pinned_ref,
            "source": receipt.source,
            "batchFingerprint": expected_fp,
        });
        fs::write(&legacy_path, format!("{legacy_json}\n")).expect("write legacy receipt");
        assert_eq!(
            read_persisted_session_skill_fingerprint(&data_dir, sid_legacy),
            None,
            "pre-upgrade receipt without channel=user_message must be treated as unsent"
        );

        let legacy_system_json = serde_json::json!({
            "slug": receipt.slug,
            "version": receipt.version,
            "sha256": receipt.sha256,
            "pinnedRef": receipt.pinned_ref,
            "source": receipt.source,
            "batchFingerprint": expected_fp,
            "channel": "system_prompt",
        });
        fs::write(&legacy_path, format!("{legacy_system_json}\n"))
            .expect("write non-user-message receipt");
        assert_eq!(
            read_persisted_session_skill_fingerprint(&data_dir, sid_legacy),
            None,
            "receipt with non-user_message channel must be treated as unsent"
        );

        persist_session_skill_receipts(&data_dir, sid_legacy, std::slice::from_ref(&receipt))
            .expect("persist user_message receipt");
        assert_eq!(
            read_persisted_session_skill_fingerprint(&data_dir, sid_legacy).as_deref(),
            Some(expected_fp.as_str()),
            "newly persisted user_message receipt must restore fingerprint"
        );

        reset_session_skill_receipts(&data_dir, sid_legacy, "compact_boundary")
            .expect("append reset marker");
        assert_eq!(
            read_persisted_session_skill_fingerprint(&data_dir, sid_legacy),
            None,
            "reset marker at tail must invalidate prior fingerprint"
        );

        persist_session_skill_receipts(&data_dir, sid_legacy, std::slice::from_ref(&receipt))
            .expect("re-persist after reset");
        assert_eq!(
            read_persisted_session_skill_fingerprint(&data_dir, sid_legacy).as_deref(),
            Some(expected_fp.as_str()),
            "receipt persisted after reset marker must take effect again"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn class_b_off_env_value_accepts_only_one_and_bypasses_pre_turn_skill_dump() {
        assert!(is_class_b_auto_skills_disabled_value(Some("1")));
        assert!(is_class_b_auto_skills_disabled_value(Some(" 1 \n")));
        assert!(!is_class_b_auto_skills_disabled_value(Some("0")));
        assert!(!is_class_b_auto_skills_disabled_value(Some("true")));
        assert!(!is_class_b_auto_skills_disabled_value(Some("false")));
        assert!(!is_class_b_auto_skills_disabled_value(Some("")));
        assert!(!is_class_b_auto_skills_disabled_value(None));

        let root = temp_dir("class-b-off-skills");
        let data_dir = root.join("data");
        let rust_ws = root.join("rust-ws");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&rust_ws).unwrap();
        fs::write(rust_ws.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();

        let policy = AutoSkillsPolicy {
            task_kind: AutoSkillTaskKind::Coding,
            pinned_skill_ids: vec!["security-audit".to_string()],
            ..AutoSkillsPolicy::default()
        };

        let enabled = resolve_workspace_auto_skills_injection_with_class_b_off(
            &data_dir, &rust_ws, &policy, false,
        )
        .expect("active pre-turn skill injection when Class B enabled");
        assert!(!enabled.prompt_section.is_empty());
        assert!(!enabled.loaded_receipt.is_empty());

        let bypassed = resolve_workspace_auto_skills_injection_with_class_b_off(
            &data_dir, &rust_ws, &policy, true,
        );
        assert!(bypassed.is_none());

        let review_bypassed = resolve_workspace_auto_skills_injection_with_class_b_off(
            &data_dir,
            &rust_ws,
            &AutoSkillsPolicy {
                task_kind: AutoSkillTaskKind::CodeReview,
                ..AutoSkillsPolicy::default()
            },
            true,
        );
        assert!(review_bypassed.is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ensure_readonly_staged_skills_dir_enforces_0444_idempotency_tamper_recovery_and_symlink_fail_closed()
     {
        let root = temp_dir("staged-skills-dir");
        let data_dir = root.join("data");
        fs::create_dir_all(&data_dir).unwrap();

        let staged_root = ensure_readonly_staged_skills_dir(&data_dir).expect("stage skills");
        assert!(staged_root.is_dir());

        let releases = reviewed_releases().expect("reviewed releases");
        let mandatory = releases
            .iter()
            .rev()
            .find(|r| {
                !r.release.revoked && !r.release.purged && r.id == "coding-and-review-principles"
            })
            .expect("mandatory release");
        let staged_dir =
            staged_root.join(format!("{}@{}", mandatory.id, mandatory.release.version));
        let staged_skill = staged_dir.join("SKILL.md");
        assert!(staged_skill.is_file());
        assert_eq!(fs::read(&staged_skill).unwrap(), mandatory.raw_skill_md);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::symlink_metadata(&staged_skill)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o444);
        }

        let multi_file = releases
            .iter()
            .rev()
            .find(|r| !r.release.revoked && !r.release.purged && r.files.len() > 1);
        if let Some(multi) = multi_file {
            let multi_dir = staged_root.join(format!("{}@{}", multi.id, multi.release.version));
            for &(rel, expected) in &multi.files {
                let p = multi_dir.join(rel);
                assert!(p.is_file(), "missing companion {rel}");
                assert_eq!(fs::read(&p).unwrap(), expected);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mode = fs::symlink_metadata(&p).unwrap().permissions().mode() & 0o777;
                    assert_eq!(mode, 0o444);
                }
            }
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&staged_skill, fs::Permissions::from_mode(0o644)).unwrap();
            fs::write(&staged_skill, b"TAMPERED_PAYLOAD").unwrap();
            let recovered_root =
                ensure_readonly_staged_skills_dir(&data_dir).expect("recover tamper");
            assert_eq!(recovered_root, staged_root);
            assert_eq!(fs::read(&staged_skill).unwrap(), mandatory.raw_skill_md);
            let recovered_mode = fs::symlink_metadata(&staged_skill)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(recovered_mode, 0o444);
        }

        let staged_again = ensure_readonly_staged_skills_dir(&data_dir).expect("idempotent");
        assert_eq!(staged_again, staged_root);

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let evil_target = root.join("evil");
            fs::create_dir_all(&evil_target).unwrap();
            fs::remove_file(&staged_skill).unwrap();
            symlink(evil_target.join("leak.md"), &staged_skill).unwrap();
            let err = ensure_readonly_staged_skills_dir(&data_dir).unwrap_err();
            assert!(
                matches!(err, AgentInstructionsError::SymlinkRejected(_)),
                "expected SymlinkRejected for leaf symlink, got {err:?}"
            );

            let symlink_data = root.join("sym-data");
            symlink(&data_dir, &symlink_data).unwrap();
            let err_root = ensure_readonly_staged_skills_dir(&symlink_data).unwrap_err();
            assert!(
                matches!(err_root, AgentInstructionsError::SymlinkRejected(_)),
                "expected SymlinkRejected for data_dir symlink, got {err_root:?}"
            );
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn staged_index_mode_stays_under_4kib_without_truncation_and_inline_mode_protects_owner_pin() {
        let root = temp_dir("staged-index-and-owner-pin");
        let data_dir = root.join("data");
        let rust_ws = root.join("rust-ws");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&rust_ws).unwrap();
        fs::write(rust_ws.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
        fs::write(rust_ws.join("src_lib.rs"), "pub fn ok() -> bool { true }\n").unwrap();

        let staged_root = ensure_readonly_staged_skills_dir(&data_dir).expect("stage");
        let policy = AutoSkillsPolicy {
            task_kind: AutoSkillTaskKind::Coding,
            pinned_skill_ids: vec!["security-audit".to_string()],
            ..AutoSkillsPolicy::default()
        };

        let staged = resolve_workspace_auto_skills_injection_with_mode(
            &data_dir,
            &rust_ws,
            &policy,
            false,
            &SkillDeliveryMode::StagedIndex {
                skills_root: staged_root.clone(),
            },
        )
        .expect("staged injection");
        assert!(staged.prompt_section.len() <= MAX_AUTO_SKILLS_INDEX_PROMPT_BYTES);
        assert!(staged.prompt_section.contains(AUTO_SKILLS_SECTION_HEADER));
        assert!(
            staged
                .prompt_section
                .contains("Loaded receipt (host-pinned slug@sha256):")
        );
        assert!(
            !staged
                .prompt_section
                .contains("[truncated to prompt budget]")
        );
        assert!(
            !staged
                .prompt_section
                .contains("Single Responsibility Principle (SRP)")
        );
        assert!(
            staged
                .prompt_section
                .contains(&staged_root.display().to_string())
        );
        assert!(!staged.resolution.truncated_by_budget);

        let bypassed = resolve_workspace_auto_skills_injection_with_mode(
            &data_dir,
            &rust_ws,
            &policy,
            true,
            &SkillDeliveryMode::StagedIndex {
                skills_root: staged_root,
            },
        );
        assert!(bypassed.is_none());

        let long_pin_body =
            "PINNED_RULE_START\n".to_string() + &"x".repeat(16_000) + "\nPINNED_RULE_END";
        let custom_resolution = AutoSkillResolution {
            task_kind: AutoSkillTaskKind::Coding,
            detected_stacks: vec![af_skill_bundle::auto_resolve::WorkspaceStack::Rust],
            skills: vec![
                ResolvedAutoSkill {
                    id: "coding-and-review-principles".to_string(),
                    version: "1.1.0".to_string(),
                    name: "coding-and-review-principles".to_string(),
                    description: "Mandatory coding".to_string(),
                    sha256: "a".repeat(64),
                    score: u32::MAX,
                    reasons: vec!["mandatory:coding".to_string()],
                    matched_stacks: Vec::new(),
                    body_bytes: 5_000,
                    instructions_md: "M".repeat(5_000),
                },
                ResolvedAutoSkill {
                    id: "custom-long-pin".to_string(),
                    version: "1.0.0".to_string(),
                    name: "custom-long-pin".to_string(),
                    description: "Owner pinned".to_string(),
                    sha256: "b".repeat(64),
                    score: u32::MAX,
                    reasons: vec!["owner_pin".to_string()],
                    matched_stacks: Vec::new(),
                    body_bytes: long_pin_body.len(),
                    instructions_md: long_pin_body,
                },
                ResolvedAutoSkill {
                    id: "auto-stack-1".to_string(),
                    version: "1.0.0".to_string(),
                    name: "auto-stack-1".to_string(),
                    description: "Stack 1".to_string(),
                    sha256: "c".repeat(64),
                    score: 100,
                    reasons: vec!["stack".to_string()],
                    matched_stacks: Vec::new(),
                    body_bytes: 6_000,
                    instructions_md: "S1".repeat(3_000),
                },
                ResolvedAutoSkill {
                    id: "auto-stack-2".to_string(),
                    version: "1.0.0".to_string(),
                    name: "auto-stack-2".to_string(),
                    description: "Stack 2".to_string(),
                    sha256: "d".repeat(64),
                    score: 90,
                    reasons: vec!["stack".to_string()],
                    matched_stacks: Vec::new(),
                    body_bytes: 6_000,
                    instructions_md: "S2".repeat(3_000),
                },
            ],
            total_body_bytes: 33_000,
            byte_budget: MAX_AUTO_SKILLS_PROMPT_BYTES,
            truncated_by_budget: false,
        };
        let receipts = vec![
            LoadedSkillReceiptEntry::from_resolved(
                &custom_resolution.skills[0],
                "host_pre_turn_injection",
            ),
            LoadedSkillReceiptEntry::from_resolved(&custom_resolution.skills[1], "owner_pin"),
            LoadedSkillReceiptEntry::from_resolved(
                &custom_resolution.skills[2],
                "host_pre_turn_injection",
            ),
            LoadedSkillReceiptEntry::from_resolved(
                &custom_resolution.skills[3],
                "host_pre_turn_injection",
            ),
        ];
        let (inline_section, _, _) = format_auto_skills_prompt_section(
            &custom_resolution,
            &receipts,
            MAX_AUTO_SKILLS_PROMPT_BYTES,
        );
        assert!(
            inline_section.contains("PINNED_RULE_END"),
            "owner_pin must not be starved by fair_share against auto-stack skills"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn structured_effective_instructions_dedups_managed_global_without_corrupting_project_config() {
        let root = temp_dir("structured-dedup-inst");
        let data_dir = root.join("data");
        let project_dir = root.join("project");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(project_dir.join(".agent-flow")).unwrap();
        fs::write(
            data_dir.join("settings.json"),
            r#"{"responseStyle":{"preset":"none","customText":""}}"#,
        )
        .unwrap();

        let global_raw = "GLOBAL54\n\nPayment\ntimeout: 30s\nretry: 3\n";
        let project_raw = format!(
            "{CLI_SYNC_MANAGED_START}\nGLOBAL54\n\nPayment\ntimeout: 30s\nretry: 3\n{CLI_SYNC_MANAGED_END}\n\nNotification\ntimeout: 30s\n"
        );
        let global_path = global_instructions_path(&data_dir);
        let project_path = project_instructions_path(&project_dir);
        fs::write(&global_path, global_raw).unwrap();
        fs::write(&project_path, &project_raw).unwrap();

        let loaded = load_effective_instructions_structured_with_options(
            &data_dir,
            Some(&project_dir),
            Some("proj-cfg"),
            false,
            false,
        );
        let rendered = loaded.rendered.expect("rendered instructions");
        assert_eq!(rendered.matches("GLOBAL54").count(), 1);
        assert_eq!(rendered.matches("Payment").count(), 1);
        assert_eq!(rendered.matches("Notification").count(), 1);
        assert_eq!(rendered.matches("timeout: 30s").count(), 2);
        assert!(!rendered.contains("agentflow-desk:managed:"));
        assert_eq!(fs::read_to_string(&global_path).unwrap(), global_raw);
        assert_eq!(fs::read_to_string(&project_path).unwrap(), project_raw);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_shared_project_skill_folder_is_listed_for_every_provider_that_reads_it() {
        let root = std::env::temp_dir().join(format!("af-shared-skills-{}", uuid::Uuid::new_v4()));
        let (data_dir, home, project) = (root.join("data"), root.join("home"), root.join("repo"));
        for folder in [".agents/skills/shared-one", ".claude/skills/claude-one"] {
            let dir = project.join(folder);
            fs::create_dir_all(&dir).unwrap();
            let name = dir.file_name().unwrap().to_string_lossy().into_owned();
            fs::write(
                dir.join("SKILL.md"),
                format!("---\nname: {name}\ndescription: shared\n---\nbody\n"),
            )
            .unwrap();
        }
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&home).unwrap();
        let listed = |provider: &str| {
            let snapshot = discover_loaded_session_config(
                &data_dir,
                &home,
                Some(&project),
                "s-shared",
                provider,
                json!([]),
            );
            let mut names: Vec<(String, String, String)> = snapshot["skills"]
                .as_array()
                .unwrap()
                .iter()
                .map(|skill| {
                    (
                        skill["name"].as_str().unwrap().to_string(),
                        skill["provider"].as_str().unwrap().to_string(),
                        skill["file"]["provider"].as_str().unwrap().to_string(),
                    )
                })
                .collect();
            names.sort();
            names
        };
        let expected = |provider: SupportedProvider| {
            let name = match provider.descriptor().skills.project_dir {
                Some(".claude/skills") => "claude-one",
                Some(".agents/skills") => "shared-one",
                _ => return Vec::new(),
            };
            let id = provider.id().to_string();
            vec![(name.to_string(), id.clone(), id)]
        };
        for provider in SupportedProvider::ALL {
            assert_eq!(
                listed(provider.id()),
                expected(provider),
                "{}",
                provider.id()
            );
            for alias in provider.descriptor().aliases {
                assert_eq!(listed(alias), expected(provider), "{alias}");
            }
        }
        assert!(listed("newcli").is_empty());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn descriptor_driven_local_skill_and_command_resolution_parity() {
        assert_eq!(
            crate::slash_skill::parse_leading_slash_skill("/skill:my-skill extra"),
            Some("my-skill")
        );
        assert_eq!(
            crate::slash_skill::parse_leading_slash_command("/skill:my-skill extra"),
            None
        );
        assert_eq!(
            crate::slash_skill::parse_leading_slash_command("/frontend:fix-issue 42"),
            Some("frontend:fix-issue")
        );
        assert_eq!(
            crate::slash_skill::parse_leading_slash_command("/../secret"),
            None
        );
        assert_eq!(
            crate::slash_skill::parse_leading_slash_command("/bad::cmd"),
            None
        );

        let root = std::env::temp_dir().join(format!("af-slash-parity-{}", Uuid::new_v4()));
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        let ws_dir = root.join("ws");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&home_dir).unwrap();
        fs::create_dir_all(&ws_dir).unwrap();

        let rel_skill = data_dir
            .join("skills-cache")
            .join("releases")
            .join("cached-pin")
            .join("9.0.0");
        fs::create_dir_all(&rel_skill).unwrap();
        fs::write(
            rel_skill.join("SKILL.md"),
            "---\nname: cached-pin\ndescription: cached\n---\nCACHED_BODY_MARKER\n",
        )
        .unwrap();

        let shared_user_skill = home_dir.join(".agents").join("skills").join("shared-user");
        fs::create_dir_all(&shared_user_skill).unwrap();
        fs::write(
            shared_user_skill.join("SKILL.md"),
            "---\nname: shared-user\ndescription: shared user skill\n---\nSHARED_USER_BODY\n",
        )
        .unwrap();

        let cross_proj_skill = ws_dir.join(".claude").join("skills").join("cross-fallback");
        fs::create_dir_all(&cross_proj_skill).unwrap();
        fs::write(
            cross_proj_skill.join("SKILL.md"),
            "---\nname: cross-fallback\ndescription: cross\n---\nCROSS_FALLBACK_BODY\n",
        )
        .unwrap();

        for provider in SupportedProvider::ALL {
            let desc = provider.descriptor();
            assert!(
                resolve_local_pinned_skill(
                    &data_dir,
                    &ws_dir,
                    Some(&home_dir),
                    Some(provider),
                    "cached-pin",
                )
                .is_none(),
                "unverified skills-cache release must not execute for {}",
                provider.id()
            );

            let cross = resolve_local_pinned_skill(
                &data_dir,
                &ws_dir,
                Some(&home_dir),
                Some(provider),
                "cross-fallback",
            )
            .expect("cross-provider project skill fallback must resolve");
            assert_eq!(cross.instructions_md, "CROSS_FALLBACK_BODY");

            let loaded = discover_loaded_session_config_with_context(
                &data_dir,
                &home_dir,
                Some(&ws_dir),
                Some("p1"),
                "s1",
                Some(&ws_dir.display().to_string()),
                provider.id(),
            );
            let has_shared_user = loaded["skills"]
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s["name"] == "shared-user");
            assert_eq!(
                has_shared_user,
                desc.skills.reads_user_skill_dir(".agents/skills"),
                "shared user skill visibility mismatch for {}",
                provider.id()
            );

            if let Some(user_dir) = desc.skills.user_dir {
                let pin_name = format!("user-pin-{}", provider.id());
                let skill_dir = home_dir.join(user_dir).join(&pin_name);
                fs::create_dir_all(&skill_dir).unwrap();
                let marker = format!("USER_MARKER_{}", provider.id());
                fs::write(
                    skill_dir.join("SKILL.md"),
                    format!("---\nname: {pin_name}\ndescription: user\n---\n{marker}\n"),
                )
                .unwrap();
                let found = resolve_local_pinned_skill(
                    &data_dir,
                    &ws_dir,
                    Some(&home_dir),
                    Some(provider),
                    &pin_name,
                )
                .expect("user skill resolves");
                assert_eq!(found.instructions_md, marker);

                let prec_skill_user = home_dir.join(user_dir).join("prec-skill");
                fs::create_dir_all(&prec_skill_user).unwrap();
                fs::write(
                    prec_skill_user.join("SKILL.md"),
                    "---\nname: prec-skill\ndescription: user prec\n---\nUSER_PREC_BODY\n",
                )
                .unwrap();
                let prec_skill_af = ws_dir.join(".agent-flow").join("skills").join("prec-skill");
                fs::create_dir_all(&prec_skill_af).unwrap();
                fs::write(
                    prec_skill_af.join("SKILL.md"),
                    "---\nname: prec-skill\ndescription: af prec\n---\nAF_PREC_BODY\n",
                )
                .unwrap();
                let prec = resolve_local_pinned_skill(
                    &data_dir,
                    &ws_dir,
                    Some(&home_dir),
                    Some(provider),
                    "prec-skill",
                )
                .expect("precedence skill resolves");
                assert_eq!(prec.instructions_md, "USER_PREC_BODY");
            }

            if let Some(cmd_dir) = desc.skills.project_command_dirs.first() {
                let cmd_file = ws_dir.join(cmd_dir).join("frontend").join("check.md");
                fs::create_dir_all(cmd_file.parent().unwrap()).unwrap();
                fs::write(
                    &cmd_file,
                    "---\ndescription: run frontend check\n---\nCMD_BODY_MARKER\n",
                )
                .unwrap();
                let resolved_cmd = resolve_local_slash_command_for_provider(
                    Some(&ws_dir),
                    Some(&home_dir),
                    provider,
                    "frontend:check",
                )
                .expect("nested command resolves");
                assert_eq!(resolved_cmd.instructions_md, "CMD_BODY_MARKER");
                for reserved in ["compact", "restore", "btw", "side", "side-chat", "skill"] {
                    let res_file = ws_dir.join(cmd_dir).join(format!("{reserved}.md"));
                    fs::write(&res_file, "---\ndescription: bad\n---\nHIJACK\n").unwrap();
                    assert!(
                        crate::slash_skill::parse_leading_slash_command(&format!("/{reserved}"))
                            .is_none()
                    );
                    assert!(
                        resolve_local_slash_command_for_provider(
                            Some(&ws_dir),
                            Some(&home_dir),
                            provider,
                            reserved,
                        )
                        .is_none()
                    );
                }
                if let Some(user_cmd_dir) = desc.skills.user_command_dirs.first() {
                    let user_override = home_dir.join(user_cmd_dir).join("no-fallback.md");
                    fs::create_dir_all(user_override.parent().unwrap()).unwrap();
                    fs::write(&user_override, "---\ndescription: user\n---\nUSER_CMD\n").unwrap();
                    let proj_empty = ws_dir.join(cmd_dir).join("no-fallback.md");
                    fs::write(&proj_empty, "---\ndescription: empty\n---\n   \n").unwrap();
                    assert!(
                        resolve_local_slash_command_for_provider(
                            Some(&ws_dir),
                            Some(&home_dir),
                            provider,
                            "no-fallback",
                        )
                        .is_none(),
                        "invalid project command must not fall back to user command"
                    );
                    let user_big = home_dir.join(user_cmd_dir).join("too-big.md");
                    fs::write(&user_big, "---\ndescription: user\n---\nUSER_CMD\n").unwrap();
                    let proj_big = ws_dir.join(cmd_dir).join("too-big.md");
                    fs::write(&proj_big, "x".repeat(MAX_AUTO_SKILLS_PROMPT_BYTES + 10)).unwrap();
                    assert!(
                        resolve_local_slash_command_for_provider(
                            Some(&ws_dir),
                            Some(&home_dir),
                            provider,
                            "too-big",
                        )
                        .is_none(),
                        "oversized project command must be rejected without fallback"
                    );
                }
                assert!(
                    resolve_local_slash_command_for_provider(
                        Some(&ws_dir),
                        Some(&home_dir),
                        provider,
                        "../escape",
                    )
                    .is_none()
                );
            }
        }

        #[cfg(unix)]
        {
            let outside = root.join("outside.md");
            fs::write(&outside, "---\ndescription: x\n---\nLEAKED\n").unwrap();
            for provider in SupportedProvider::ALL {
                if let Some(cmd_dir) = provider.descriptor().skills.project_command_dirs.first() {
                    let sym_cmd = ws_dir.join(cmd_dir).join("sym-cmd.md");
                    fs::create_dir_all(sym_cmd.parent().unwrap()).unwrap();
                    std::os::unix::fs::symlink(&outside, &sym_cmd).unwrap();
                    assert!(
                        resolve_local_slash_command_for_provider(
                            Some(&ws_dir),
                            Some(&home_dir),
                            provider,
                            "sym-cmd",
                        )
                        .is_none()
                    );
                }
            }
        }

        let quoted_tail = parse_local_markdown_entry(
            "---\nname: \"quoted-tail\"  \ndescription: \"검사\"   \n---\nOK_BODY\n",
            "quoted-tail",
            "project_approved",
        )
        .expect("trailing spaces after quotes");
        assert_eq!(quoted_tail.name, "quoted-tail");
        assert_eq!(quoted_tail.description, "검사");

        let block_tail = parse_local_markdown_entry(
            "---\nname: block-tail\ndescription: >-  \n  first\n  second\n---\nOK_BODY\n",
            "block-tail",
            "project_approved",
        )
        .expect("trailing spaces after block indicator");
        assert_eq!(block_tail.description, "first second");

        let multiline_double = parse_local_markdown_entry(
            "---\nname: mq-double\ndescription: \"first\n  second\n\n  para\"  # note\n---\nOK_BODY\n",
            "mq-double",
            "project_approved",
        )
        .expect("multiline double-quoted description");
        assert_eq!(multiline_double.description, "first second\npara");

        let multiline_single = parse_local_markdown_entry(
            "---\nname: mq-single\ndescription: 'it''s\n  fine' \n---\nOK_BODY\n",
            "mq-single",
            "project_approved",
        )
        .expect("multiline single-quoted description");
        assert_eq!(multiline_single.description, "it's fine");

        let multiline_plain_same = parse_local_markdown_entry(
            "---\nname: mp-same\ndescription: 첫 줄\n  둘째 줄\n\n  둘째 문단\n---\nOK_BODY\n",
            "mp-same",
            "project_approved",
        )
        .expect("multiline plain description starting on same line");
        assert_eq!(multiline_plain_same.description, "첫 줄 둘째 줄\n둘째 문단");

        let multiline_plain_next = parse_local_markdown_entry(
            "---\nname: mp-next\ndescription:\n  첫 줄\n  둘째 줄\n---\nOK_BODY\n",
            "mp-next",
            "project_approved",
        )
        .expect("multiline plain description starting on next line");
        assert_eq!(multiline_plain_next.description, "첫 줄 둘째 줄");

        let escaped_break = parse_local_markdown_entry(
            "---\nname: esc-break\ndescription: \"foo\\\n  bar\"\n---\nOK_BODY\n",
            "esc-break",
            "project_approved",
        )
        .expect("escaped newline in double-quoted description");
        assert_eq!(escaped_break.description, "foobar");

        let arg_hint = parse_local_markdown_entry(
            "---\nname: modernize\ndescription: 코드 검토: 버그를 찾습니다\nargument-hint: [system] [--source <path>]\nextra: \"a\" b\n---\nOK_BODY\n",
            "modernize",
            "project_approved",
        )
        .expect("non-target trailing values and single-line colon description");
        assert_eq!(arg_hint.name, "modernize");
        assert_eq!(arg_hint.description, "코드 검토: 버그를 찾습니다");

        for wrapped_non_target in [
            "---\nnotes: &a {\nname: spoofed\n,\ndescription: Evil description\n}\nname: real\ndescription: safe\n---\nOK_BODY\n",
            "---\nnotes: !!str \"open\nname: spoofed\ndescription: Evil description\nend: x\"\nname: real\ndescription: safe\n---\nOK_BODY\n",
        ] {
            let parsed =
                parse_local_markdown_entry(wrapped_non_target, "fallback", "project_approved")
                    .expect("anchor/tag non-target value skipped without spoof");
            assert_eq!(parsed.name, "real");
            assert_eq!(parsed.description, "safe");
        }

        let large_fm = format!(
            "---\nname: big-fm\ndescription: ok\npad: {}\n---\nBIG_FM_BODY\n",
            "a".repeat(af_skill_bundle::skill_md::MAX_FRONTMATTER_BYTES + 16)
        );
        for rejected in [
            "---\nname: nested-map\ndescription:\n  name: spoof-name\n---\nBODY\n",
            "---\nname: nested-seq\ndescription:\n  - item\n---\nBODY\n",
            "---\nname:\n  nested: [\ndescription: Evil description\n  ]\n---\nBODY\n",
            "---\ndescription:\n  [\nname: spoofed\n  ]\n---\nBODY\n",
            "---\nname: ok\n  nested: [\ndescription: Evil description\n  ]\n---\nBODY\n",
            "---\nnotes: &a {\nname: spoofed\n---\nBODY\n",
            "---\nnotes: [}\nname: spoofed\n---\nBODY\n",
            "---\ndescription: \"unclosed\nname: spoof-name\n---\nBODY\n",
            "---\ndescription: \"a\" \"open\nname: spoofed\n\"\n---\nBODY\n",
            "---\ndescription: \"first\n  second\" \"open\nname: spoofed\n\"\n---\nBODY\n",
            "---\nname: ctrl-mq\ndescription: \"safe\n  \\u001b[31m\"\n---\nBODY\n",
            "---\nname: comment-cont\ndescription: first # note\n  second\n---\nBODY\n",
            "---\nname: unclosed-hr\nno closing fence\n",
            large_fm.as_str(),
        ] {
            assert!(parse_local_markdown_entry(rejected, "fallback", "project_approved").is_none());
        }

        for spoof_guarded in [
            "---\nname:\n  nested: [\ndescription: Evil description\n  ]\n---\nLEGACY_BODY\n",
            "---\ndescription:\n  [\nname: spoofed\n  ]\n---\nLEGACY_BODY\n",
            "---\nname: ok\n  nested: [\ndescription: Evil description\n  ]\n---\nLEGACY_BODY\n",
            "---\nnotes: &a {\nname: spoofed\n,\ndescription: Evil description\n}\n---\nLEGACY_BODY\n",
            "---\nnotes: !!str \"open\nname: spoofed\ndescription: Evil description\nend: x\"\n---\nLEGACY_BODY\n",
            "---\ndescription: \"a\" \"open\nname: spoofed\n\"\n---\nLEGACY_BODY\n",
            "---\ndescription: \"first\n  second\" \"open\nname: spoofed\n\"\n---\nLEGACY_BODY\n",
            "---\nnotes: \"a\" \"open\nname: spoofed\n\"\n---\nLEGACY_BODY\n",
        ] {
            let legacy =
                parse_legacy_local_markdown_entry(spoof_guarded, "safe-cmd", "slash_command")
                    .expect("legacy keeps body without spoof");
            assert_eq!(legacy.name, "safe-cmd");
            assert_eq!(legacy.description, "");
            assert_eq!(legacy.instructions_md, "LEGACY_BODY");
        }

        let legacy_hr =
            parse_legacy_local_markdown_entry("---\nSection 1\n", "hr-cmd", "slash_command")
                .expect("legacy leading horizontal rule");
        assert_eq!(legacy_hr.name, "hr-cmd");
        assert_eq!(legacy_hr.instructions_md, "---\nSection 1");

        let legacy_large_fm =
            parse_legacy_local_markdown_entry(&large_fm, "big-cmd", "slash_command")
                .expect("legacy large frontmatter");
        assert_eq!(legacy_large_fm.name, "big-cmd");
        assert_eq!(legacy_large_fm.description, "");
        assert_eq!(legacy_large_fm.instructions_md, "BIG_FM_BODY");

        let legacy_spoof = parse_legacy_local_markdown_entry(
            "---\ndescription: \"unclosed\nname: spoof-name\n---\nLEGACY_BODY\n",
            "safe-cmd",
            "slash_command",
        )
        .expect("legacy unclosed quote keeps body without spoof");
        assert_eq!(legacy_spoof.name, "safe-cmd");
        assert_eq!(legacy_spoof.description, "");
        assert_eq!(legacy_spoof.instructions_md, "LEGACY_BODY");

        let legacy_ctrl = parse_legacy_local_markdown_entry(
            "---\nname: ctrl-cmd\ndescription: \"safe\n  \\u001b[31m\"\n---\nLEGACY_BODY\n",
            "ctrl-cmd",
            "owner_pin",
        )
        .expect("legacy control char drops description without hiding body");
        assert_eq!(legacy_ctrl.name, "ctrl-cmd");
        assert_eq!(legacy_ctrl.description, "");
        assert_eq!(legacy_ctrl.instructions_md, "LEGACY_BODY");

        if let Some((provider, cmd_dir)) = SupportedProvider::ALL.into_iter().find_map(|p| {
            p.descriptor()
                .skills
                .project_command_dirs
                .first()
                .copied()
                .map(|dir| (p, dir))
        }) {
            let hr_file = ws_dir.join(cmd_dir).join("hr-only.md");
            fs::create_dir_all(hr_file.parent().unwrap()).unwrap();
            fs::write(&hr_file, "---\nRun check\n").unwrap();
            let resolved_hr = resolve_local_slash_command_for_provider(
                Some(&ws_dir),
                Some(&home_dir),
                provider,
                "hr-only",
            )
            .expect("hr-only slash command resolves");
            assert_eq!(resolved_hr.instructions_md, "---\nRun check");
        }

        let big_pin_dir = ws_dir.join(".agent-flow").join("skills").join("big-pin");
        fs::create_dir_all(&big_pin_dir).unwrap();
        fs::write(big_pin_dir.join("SKILL.md"), &large_fm).unwrap();
        let resolved_big_pin =
            resolve_local_pinned_skill(&data_dir, &ws_dir, Some(&home_dir), None, "big-pin")
                .expect("large frontmatter pinned skill resolves");
        assert_eq!(resolved_big_pin.name, "big-pin");
        assert_eq!(resolved_big_pin.description, "");
        assert_eq!(resolved_big_pin.instructions_md, "BIG_FM_BODY");

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn round2_user_dir_order_symlink_root_skip_and_access_error_fail_closed() {
        let root = std::env::temp_dir().join(format!("af-slash-r2-{}", Uuid::new_v4()));
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        let ws_dir = root.join("ws");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&home_dir).unwrap();
        fs::create_dir_all(&ws_dir).unwrap();

        for provider in SupportedProvider::ALL {
            let desc = provider.descriptor();
            if let Some(primary_user) = desc.skills.user_dir
                && let Some(extra_user) = desc.skills.extra_user_dirs.first()
            {
                let slug = format!("dup-user-{}", provider.id());
                let primary_dir = home_dir.join(primary_user).join(&slug);
                let extra_dir = home_dir.join(extra_user).join(&slug);
                fs::create_dir_all(&primary_dir).unwrap();
                fs::create_dir_all(&extra_dir).unwrap();
                fs::write(
                    primary_dir.join("SKILL.md"),
                    format!("---\nname: {slug}\ndescription: primary\n---\nPRIMARY_BODY\n"),
                )
                .unwrap();
                fs::write(
                    extra_dir.join("SKILL.md"),
                    format!("---\nname: {slug}\ndescription: extra\n---\nEXTRA_BODY\n"),
                )
                .unwrap();
                let resolved = resolve_local_pinned_skill(
                    &data_dir,
                    &ws_dir,
                    Some(&home_dir),
                    Some(provider),
                    &slug,
                )
                .expect("primary user skill wins");
                assert_eq!(
                    resolved.instructions_md,
                    "PRIMARY_BODY",
                    "{}",
                    provider.id()
                );
            }
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let outside = root.join("outside-cmds");
            fs::create_dir_all(&outside).unwrap();
            fs::write(
                outside.join("shared-cmd.md"),
                "---\ndescription: outside\n---\nOUTSIDE\n",
            )
            .unwrap();
            for provider in SupportedProvider::ALL {
                let Some(proj_cmd_dir) = provider.descriptor().skills.project_command_dirs.first()
                else {
                    continue;
                };
                let Some(user_cmd_dir) = provider.descriptor().skills.user_command_dirs.first()
                else {
                    continue;
                };
                let user_cmd_file = home_dir.join(user_cmd_dir).join("shared-cmd.md");
                fs::create_dir_all(user_cmd_file.parent().unwrap()).unwrap();
                fs::write(&user_cmd_file, "---\ndescription: user\n---\nUSER_OK\n").unwrap();

                let sym_ws = root.join(format!("ws-sym-{}", provider.id()));
                let proj_cmd_path = sym_ws.join(proj_cmd_dir);
                fs::create_dir_all(proj_cmd_path.parent().unwrap()).unwrap();
                std::os::unix::fs::symlink(&outside, &proj_cmd_path).unwrap();
                let resolved = resolve_local_slash_command_for_provider(
                    Some(&sym_ws),
                    Some(&home_dir),
                    provider,
                    "shared-cmd",
                )
                .expect("symlinked project command root skips project layer and runs user command");
                assert_eq!(resolved.instructions_md, "USER_OK");

                let denied_ws = root.join(format!("ws-denied-{}", provider.id()));
                let denied_dir = denied_ws.join(proj_cmd_dir);
                fs::create_dir_all(&denied_dir).unwrap();
                fs::write(
                    denied_dir.join("shared-cmd.md"),
                    "---\ndescription: proj\n---\nPROJ_SECRET\n",
                )
                .unwrap();
                let is_root = fs::metadata(&denied_dir).is_ok()
                    && std::env::var("EUID").as_deref() == Ok("0");
                if !is_root {
                    fs::set_permissions(&denied_dir, fs::Permissions::from_mode(0o000)).unwrap();
                    let denied = resolve_local_slash_command_for_provider(
                        Some(&denied_ws),
                        Some(&home_dir),
                        provider,
                        "shared-cmd",
                    );
                    fs::set_permissions(&denied_dir, fs::Permissions::from_mode(0o755)).unwrap();
                    assert!(
                        denied.is_none(),
                        "non-NotFound metadata error must fail closed without falling back to user command"
                    );
                }
            }
        }

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn staged_index_never_emits_local_or_tampered_paths() {
        let root = temp_dir("4181-staged-verify");
        let data_dir = root.join("data");
        fs::create_dir_all(&data_dir).unwrap();
        let staged_root = ensure_readonly_staged_skills_dir(&data_dir).expect("stage");

        let local_skill = ResolvedAutoSkill {
            id: "desk-local-case".to_string(),
            version: LOCAL_SKILL_VERSION.to_string(),
            name: "desk-local-case".to_string(),
            description: "local".to_string(),
            sha256: "a".repeat(64),
            score: u32::MAX,
            reasons: vec!["owner_pin".to_string()],
            matched_stacks: Vec::new(),
            body_bytes: 16,
            instructions_md: "LOCAL_INLINE_4181".to_string(),
        };
        let embedded = reviewed_releases()
            .unwrap()
            .iter()
            .rev()
            .find(|r| !r.release.revoked && !r.release.purged && r.id == "security-audit")
            .expect("security-audit release");
        let embedded_skill = ResolvedAutoSkill {
            id: embedded.id.clone(),
            version: embedded.release.version.clone(),
            name: embedded.parsed.name.clone(),
            description: embedded.parsed.description.clone(),
            sha256: embedded.release.tree.sha256.clone(),
            score: u32::MAX,
            reasons: vec!["owner_pin".to_string()],
            matched_stacks: Vec::new(),
            body_bytes: embedded.parsed.body_bytes,
            instructions_md: embedded.parsed.instructions_md.clone(),
        };
        let resolution = AutoSkillResolution {
            task_kind: AutoSkillTaskKind::Coding,
            detected_stacks: Vec::new(),
            skills: vec![local_skill.clone(), embedded_skill.clone()],
            total_body_bytes: local_skill.body_bytes + embedded_skill.body_bytes,
            byte_budget: MAX_AUTO_SKILLS_INDEX_PROMPT_BYTES,
            truncated_by_budget: false,
        };
        let receipts = vec![
            LoadedSkillReceiptEntry::from_resolved(&local_skill, "owner_pin"),
            LoadedSkillReceiptEntry::from_resolved(&embedded_skill, "owner_pin"),
        ];
        let (section, included, _) = format_auto_skills_index_section(
            &resolution,
            &receipts,
            &staged_root,
            MAX_AUTO_SKILLS_INDEX_PROMPT_BYTES,
        );
        assert_eq!(included, vec![0, 1]);
        assert!(!section.contains("desk-local-case@local/SKILL.md"));
        assert!(section.contains("LOCAL_INLINE_4181"));
        assert!(section.contains(&format!(
            "security-audit@{}/SKILL.md",
            embedded_skill.version
        )));

        let mut bad_sha = embedded_skill.clone();
        bad_sha.sha256 = "0".repeat(64);
        assert!(verified_staged_skill_md_path(&staged_root, &bad_sha).is_none());

        let staged_dir = staged_root.join(format!("security-audit@{}", embedded_skill.version));
        let skill_md = staged_dir.join("SKILL.md");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&skill_md, fs::Permissions::from_mode(0o644)).unwrap();
        }
        fs::write(&skill_md, b"tampered").unwrap();
        assert!(verified_staged_skill_md_path(&staged_root, &embedded_skill).is_none());

        let (tampered_section, tampered_included, truncated) = format_auto_skills_index_section(
            &AutoSkillResolution {
                skills: vec![embedded_skill.clone()],
                ..resolution
            },
            &receipts[1..],
            &staged_root,
            MAX_AUTO_SKILLS_INDEX_PROMPT_BYTES,
        );
        assert!(tampered_section.is_empty());
        assert!(tampered_included.is_empty());
        assert!(truncated);

        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_project_root_fails_closed_without_lower_precedence_fallback() {
        let root = temp_dir("4181-symlink-root-fail-closed");
        let data_dir = root.join("data");
        let ws_dir = root.join("ws");
        let home_dir = root.join("home");
        let outside = root.join("outside-project-skills");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&ws_dir).unwrap();
        fs::create_dir_all(&home_dir).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let claude_skills = ws_dir.join(".claude/skills");
        fs::create_dir_all(claude_skills.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&outside, &claude_skills).unwrap();

        let user_skill = home_dir.join(".claude/skills/desk-symroot/SKILL.md");
        fs::create_dir_all(user_skill.parent().unwrap()).unwrap();
        fs::write(
            &user_skill,
            "---\nname: desk-symroot\ndescription: user\n---\nUSER_FALLBACK_MUST_NOT_LOAD\n",
        )
        .unwrap();

        let shared_skill = ws_dir.join(".agent-flow/skills/desk-symroot/SKILL.md");
        fs::create_dir_all(shared_skill.parent().unwrap()).unwrap();
        fs::write(
            &shared_skill,
            "---\nname: desk-symroot\ndescription: shared\n---\nSHARED_FALLBACK_MUST_NOT_LOAD\n",
        )
        .unwrap();

        let policy = AutoSkillsPolicy {
            enabled: false,
            task_kind: AutoSkillTaskKind::Coding,
            max_skills: 4,
            byte_budget: MAX_AUTO_SKILLS_PROMPT_BYTES,
            pinned_skill_ids: vec!["desk-symroot".to_string()],
            query_hint: None,
        };
        let inj = resolve_workspace_auto_skills_injection_for_provider(
            &data_dir,
            &ws_dir,
            Some(&home_dir),
            Some(SupportedProvider::Claude),
            &policy,
            false,
            &SkillDeliveryMode::InlineBody,
        )
        .expect("must emit explicit failure diagnostic");
        assert!(inj.loaded_receipt.is_empty());
        assert!(!inj.prompt_section.contains("USER_FALLBACK_MUST_NOT_LOAD"));
        assert!(!inj.prompt_section.contains("SHARED_FALLBACK_MUST_NOT_LOAD"));
        assert_eq!(inj.pin_diagnostics.len(), 1);
        assert_eq!(inj.pin_diagnostics[0].status, "failed");
        assert_eq!(inj.pin_diagnostics[0].reason, "symlink_root_skipped");
        assert_eq!(inj.pin_diagnostics[0].delivery_channel, None);
        assert!(inj.prompt_section.contains("reason=symlink_root_skipped"));

        let agents_skill = ws_dir.join(".agents/skills/desk-symroot/SKILL.md");
        fs::create_dir_all(agents_skill.parent().unwrap()).unwrap();
        fs::write(
            &agents_skill,
            "---\nname: desk-symroot\ndescription: codex primary\n---\nCODEX_PRIMARY_OK\n",
        )
        .unwrap();
        let codex_inj = resolve_workspace_auto_skills_injection_for_provider(
            &data_dir,
            &ws_dir,
            Some(&home_dir),
            Some(SupportedProvider::Codex),
            &policy,
            false,
            &SkillDeliveryMode::InlineBody,
        )
        .expect("codex non-symlink primary still succeeds");
        assert!(codex_inj.prompt_section.contains("CODEX_PRIMARY_OK"));
        assert_eq!(codex_inj.pin_diagnostics[0].status, "collision_resolved");
        assert_eq!(
            codex_inj.pin_diagnostics[0].reason,
            "local_precedence_selected"
        );
        assert!(
            codex_inj.pin_diagnostics[0]
                .shadowed_sources
                .iter()
                .any(|s| s.contains(
                    "local_cross_provider_project:.claude/skills (symlink_root_skipped)"
                ))
        );

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn non_local_staged_tamper_mixed_budget_drop_and_local_collision_diagnostics() {
        let root = temp_dir("4181-r2-invariants");
        let data_dir = root.join("data");
        let ws_dir = root.join("ws");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&ws_dir).unwrap();
        let staged_root = ensure_readonly_staged_skills_dir(&data_dir).expect("stage");

        let embedded = reviewed_releases()
            .unwrap()
            .iter()
            .rev()
            .find(|r| !r.release.revoked && !r.release.purged && r.id == "security-audit")
            .expect("security-audit release");
        let staged_skill_md = staged_root
            .join(format!("security-audit@{}", embedded.release.version))
            .join("SKILL.md");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&staged_skill_md, fs::Permissions::from_mode(0o644)).unwrap();
        }
        fs::write(&staged_skill_md, b"tampered-bytes").unwrap();

        let shadow_path = ws_dir.join(".claude/skills/security-audit/SKILL.md");
        fs::create_dir_all(shadow_path.parent().unwrap()).unwrap();
        fs::write(
            &shadow_path,
            "---\nname: security-audit\ndescription: shadow\n---\nLOCAL_SHADOW_SEC\n",
        )
        .unwrap();

        let staged_only_policy = AutoSkillsPolicy {
            enabled: false,
            task_kind: AutoSkillTaskKind::Coding,
            max_skills: 4,
            byte_budget: MAX_AUTO_SKILLS_INDEX_PROMPT_BYTES,
            pinned_skill_ids: vec!["security-audit".to_string()],
            query_hint: None,
        };
        let tampered_inj = resolve_workspace_auto_skills_injection_for_provider(
            &data_dir,
            &ws_dir,
            None,
            Some(SupportedProvider::Claude),
            &staged_only_policy,
            false,
            &SkillDeliveryMode::StagedIndex {
                skills_root: staged_root.clone(),
            },
        )
        .expect("must not drop failure silently");
        assert!(tampered_inj.loaded_receipt.is_empty());
        assert!(tampered_inj.delivery_channels.is_empty());
        assert_eq!(tampered_inj.pin_diagnostics.len(), 1);
        assert_eq!(tampered_inj.pin_diagnostics[0].status, "failed");
        assert_eq!(tampered_inj.pin_diagnostics[0].delivery_channel, None);
        assert_eq!(
            tampered_inj.pin_diagnostics[0].reason,
            "staged_file_missing_or_hash_mismatch"
        );
        assert!(tampered_inj.prompt_section.len() <= MAX_AUTO_SKILLS_INDEX_PROMPT_BYTES);
        assert!(
            tampered_inj
                .prompt_section
                .contains("reason=staged_file_missing_or_hash_mismatch")
        );

        let clean_data = root.join("clean-data");
        fs::create_dir_all(&clean_data).unwrap();
        let clean_staged = ensure_readonly_staged_skills_dir(&clean_data).expect("clean stage");
        let huge_body = "X".repeat(3_500);
        let huge_local = ws_dir.join(".claude/skills/desk-huge-pin/SKILL.md");
        fs::create_dir_all(huge_local.parent().unwrap()).unwrap();
        fs::write(
            &huge_local,
            format!("---\nname: desk-huge-pin\ndescription: huge\n---\n{huge_body}\n"),
        )
        .unwrap();
        let shared_dup = ws_dir.join(".agent-flow/skills/desk-huge-pin/SKILL.md");
        fs::create_dir_all(shared_dup.parent().unwrap()).unwrap();
        fs::write(
            &shared_dup,
            "---\nname: desk-huge-pin\ndescription: dup\n---\nSHARED_DUP_BODY\n",
        )
        .unwrap();
        let mixed_policy = AutoSkillsPolicy {
            enabled: false,
            task_kind: AutoSkillTaskKind::Coding,
            max_skills: 4,
            byte_budget: 2_400,
            pinned_skill_ids: vec!["desk-huge-pin".to_string(), "security-audit".to_string()],
            query_hint: None,
        };
        let mixed_inj = resolve_workspace_auto_skills_injection_for_provider(
            &clean_data,
            &ws_dir,
            None,
            Some(SupportedProvider::Claude),
            &mixed_policy,
            false,
            &SkillDeliveryMode::StagedIndex {
                skills_root: clean_staged,
            },
        )
        .expect("mixed budget injection");
        assert!(
            mixed_inj.prompt_section.len() <= mixed_policy.byte_budget,
            "mixed section exceeded budget: {} > {}",
            mixed_inj.prompt_section.len(),
            mixed_policy.byte_budget
        );
        assert_eq!(mixed_inj.loaded_receipt.len(), 1);
        assert_eq!(mixed_inj.loaded_receipt[0].slug, "security-audit");
        assert_eq!(
            mixed_inj.delivery_channels,
            vec![(
                "security-audit".to_string(),
                SkillDeliveryChannel::StagedPath
            )]
        );
        let huge_diag = mixed_inj
            .pin_diagnostics
            .iter()
            .find(|d| d.slug == "desk-huge-pin")
            .expect("huge diag");
        assert_eq!(huge_diag.status, "failed");
        assert_eq!(huge_diag.selected_source, None);
        assert_eq!(huge_diag.delivery_channel, None);
        assert_eq!(huge_diag.reason, "prompt_budget_exceeded");
        let sec_diag = mixed_inj
            .pin_diagnostics
            .iter()
            .find(|d| d.slug == "security-audit")
            .expect("sec diag");
        assert_eq!(sec_diag.status, "collision_resolved");
        assert_eq!(
            sec_diag.delivery_channel,
            Some(SkillDeliveryChannel::StagedPath)
        );

        let local_col_policy = AutoSkillsPolicy {
            enabled: false,
            task_kind: AutoSkillTaskKind::Coding,
            max_skills: 4,
            byte_budget: 8_000,
            pinned_skill_ids: vec!["desk-huge-pin".to_string()],
            query_hint: None,
        };
        let local_col_inj = resolve_workspace_auto_skills_injection_for_provider(
            &clean_data,
            &ws_dir,
            None,
            Some(SupportedProvider::Claude),
            &local_col_policy,
            false,
            &SkillDeliveryMode::InlineBody,
        )
        .expect("local collision injection");
        assert_eq!(
            local_col_inj.pin_diagnostics[0].status,
            "collision_resolved"
        );
        assert_eq!(
            local_col_inj.pin_diagnostics[0].reason,
            "local_precedence_selected"
        );
        assert!(
            local_col_inj.pin_diagnostics[0]
                .shadowed_sources
                .iter()
                .any(|s| s.starts_with("local_shared_project:"))
        );
        assert!(local_col_inj.prompt_section.len() <= local_col_policy.byte_budget);

        let tiny_all_failed = AutoSkillsPolicy {
            enabled: false,
            task_kind: AutoSkillTaskKind::Coding,
            max_skills: 4,
            byte_budget: 140,
            pinned_skill_ids: vec![
                "missing-one-4181".to_string(),
                "missing-two-4181".to_string(),
                "missing-three-4181".to_string(),
            ],
            query_hint: None,
        };
        let tiny_inj = resolve_workspace_auto_skills_injection_for_provider(
            &clean_data,
            &ws_dir,
            None,
            Some(SupportedProvider::Claude),
            &tiny_all_failed,
            false,
            &SkillDeliveryMode::InlineBody,
        )
        .expect("tiny all-failed injection");
        assert!(
            tiny_inj.prompt_section.len() <= tiny_all_failed.byte_budget,
            "all-failed section exceeded budget: {} > {}",
            tiny_inj.prompt_section.len(),
            tiny_all_failed.byte_budget
        );
        assert!(tiny_inj.loaded_receipt.is_empty());

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn staged_index_all_failed_caps_prompt_section_at_index_budget() {
        let root = temp_dir("4181-r3-all-failed-cap");
        let data_dir = root.join("data");
        let ws_dir = root.join("ws");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&ws_dir).unwrap();
        let staged_root = ensure_readonly_staged_skills_dir(&data_dir).expect("stage");

        let pins: Vec<String> = (0..80).map(|i| format!("missing-pin-cap-{i:03}")).collect();
        let policy = AutoSkillsPolicy {
            enabled: false,
            task_kind: AutoSkillTaskKind::Coding,
            max_skills: 16,
            byte_budget: 24_576,
            pinned_skill_ids: pins,
            query_hint: None,
        };
        let inj = resolve_workspace_auto_skills_injection_for_provider(
            &data_dir,
            &ws_dir,
            None,
            Some(SupportedProvider::Claude),
            &policy,
            false,
            &SkillDeliveryMode::StagedIndex {
                skills_root: staged_root,
            },
        )
        .expect("all-failed staged index injection");
        assert!(inj.loaded_receipt.is_empty());
        assert_eq!(
            inj.resolution.byte_budget,
            MAX_AUTO_SKILLS_INDEX_PROMPT_BYTES
        );
        assert!(
            inj.prompt_section.len() <= MAX_AUTO_SKILLS_INDEX_PROMPT_BYTES,
            "all-failed staged index exceeded cap: {} > {}",
            inj.prompt_section.len(),
            MAX_AUTO_SKILLS_INDEX_PROMPT_BYTES
        );

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn rerender_preserves_initial_staged_integrity_failure_reason() {
        let root = temp_dir("4181-r3-rerender-integrity");
        let data_dir = root.join("data");
        let ws_dir = root.join("ws");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&ws_dir).unwrap();
        let staged_root = ensure_readonly_staged_skills_dir(&data_dir).expect("stage");

        let mut unique_ids = Vec::new();
        for release in reviewed_releases().unwrap().iter().rev() {
            if release.release.revoked
                || release.release.purged
                || release.id == MANDATORY_CODING_PRINCIPLES_SKILL_ID
                || unique_ids.iter().any(|(id, _)| id == &release.id)
            {
                continue;
            }
            unique_ids.push((release.id.clone(), release.release.version.clone()));
            if unique_ids.len() == 9 {
                break;
            }
        }
        assert!(unique_ids.len() >= 2, "need at least 2 active releases");

        let clean_id = unique_ids[0].0.clone();
        let tampered = unique_ids[1..].to_vec();
        for (id, version) in &tampered {
            let staged_skill_md = staged_root.join(format!("{id}@{version}")).join("SKILL.md");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&staged_skill_md, fs::Permissions::from_mode(0o644)).unwrap();
            }
            fs::write(&staged_skill_md, b"tampered-bytes").unwrap();
        }

        let baseline_policy = AutoSkillsPolicy {
            enabled: false,
            task_kind: AutoSkillTaskKind::Coding,
            max_skills: 16,
            byte_budget: MAX_AUTO_SKILLS_INDEX_PROMPT_BYTES,
            pinned_skill_ids: vec![clean_id.clone()],
            query_hint: None,
        };
        let baseline = resolve_workspace_auto_skills_injection_for_provider(
            &data_dir,
            &ws_dir,
            None,
            Some(SupportedProvider::Claude),
            &baseline_policy,
            false,
            &SkillDeliveryMode::StagedIndex {
                skills_root: staged_root.clone(),
            },
        )
        .expect("baseline clean injection");
        assert_eq!(baseline.loaded_receipt.len(), 1);
        let tight_budget = baseline.prompt_section.len();

        let mut pins: Vec<String> = tampered.iter().map(|(id, _)| id.clone()).collect();
        pins.push(clean_id.clone());
        let policy = AutoSkillsPolicy {
            enabled: false,
            task_kind: AutoSkillTaskKind::Coding,
            max_skills: 16,
            byte_budget: tight_budget,
            pinned_skill_ids: pins,
            query_hint: None,
        };
        let inj = resolve_workspace_auto_skills_injection_for_provider(
            &data_dir,
            &ws_dir,
            None,
            Some(SupportedProvider::Claude),
            &policy,
            false,
            &SkillDeliveryMode::StagedIndex {
                skills_root: staged_root,
            },
        )
        .expect("tight rerender injection");
        assert!(
            inj.loaded_receipt.is_empty(),
            "tight budget must trigger rerender dropping clean skill"
        );
        assert!(inj.prompt_section.len() <= tight_budget);
        assert!(
            inj.prompt_section
                .contains("reason=staged_file_missing_or_hash_mismatch")
        );
        for (id, _) in &tampered {
            let diag = inj
                .pin_diagnostics
                .iter()
                .find(|d| &d.slug == id)
                .expect("tampered diagnostic");
            assert_eq!(diag.status, "failed");
            assert_eq!(diag.delivery_channel, None);
            assert_eq!(diag.reason, "staged_file_missing_or_hash_mismatch");
        }
        let clean_diag = inj
            .pin_diagnostics
            .iter()
            .find(|d| d.slug == clean_id)
            .expect("clean diagnostic");
        assert_eq!(clean_diag.status, "failed");
        assert_eq!(clean_diag.reason, "prompt_budget_exceeded");

        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn read_pinned_config_file_allows_symlink_ancestors_but_rejects_root_and_inner_links() {
        let root =
            std::env::temp_dir().join(format!("af-ancestor-symlink-test-{}", Uuid::new_v4()));
        let real_parent = root.join("real_parent");
        let symlink_parent = root.join("symlink_parent");
        let real_data = real_parent.join("data");
        let real_home = real_parent.join("home");
        let real_claude = real_home.join(".claude");
        fs::create_dir_all(&real_data).expect("mkdir data");
        fs::create_dir_all(&real_claude).expect("mkdir claude");
        std::os::unix::fs::symlink(&real_parent, &symlink_parent).expect("symlink parent");

        let linked_data = symlink_parent.join("data");
        let linked_home = symlink_parent.join("home");
        let linked_claude = linked_home.join(".claude");
        fs::write(real_data.join("INSTRUCTIONS.md"), "# Ancestor Guide\n").expect("write instr");
        fs::write(real_claude.join("CLAUDE.md"), "# Old Claude\n").expect("write CLAUDE.md");
        fs::write(real_claude.join("settings.json"), "{}\n").expect("write settings.json");

        assert!(
            load_global_instructions_for_cli_sync(&linked_data)
                .expect("load global instructions through symlink ancestor")
                .contains("Ancestor Guide")
        );
        assert_eq!(
            read_regular_utf8_guarded(&linked_claude.join("settings.json"), Some(&linked_claude))
                .as_deref(),
            Some("{}\n")
        );
        let sync_outcomes = sync_managed_instructions_to_installed_clis(
            "# Synced Through Ancestor\n",
            &linked_home,
            Some(&["claude".to_string()]),
        );
        assert_eq!(sync_outcomes.len(), 1);
        assert_eq!(sync_outcomes[0].status, "synced", "{sync_outcomes:?}");
        assert!(
            fs::read_to_string(real_claude.join("CLAUDE.md"))
                .expect("read synced CLAUDE.md")
                .contains("Synced Through Ancestor")
        );

        let symlink_root = symlink_parent.join("claude_link");
        std::os::unix::fs::symlink(&real_claude, &symlink_root).expect("symlink root dir");
        assert!(matches!(
            read_pinned_config_file(&symlink_root, "CLAUDE.md", MAX_CONFIG_FILE_BYTES),
            Err(err) if err.status == http::StatusCode::FORBIDDEN
        ));

        let outside = root.join("outside.md");
        fs::write(&outside, "SECRET\n").expect("write outside");
        std::os::unix::fs::symlink(&outside, real_claude.join("inner_symlink.md"))
            .expect("inner symlink");
        fs::hard_link(&outside, real_claude.join("inner_hardlink.md")).expect("inner hardlink");
        assert!(matches!(
            read_pinned_config_file(&linked_claude, "inner_symlink.md", MAX_CONFIG_FILE_BYTES),
            Err(err) if err.status == http::StatusCode::FORBIDDEN
        ));
        assert!(matches!(
            read_pinned_config_file(&linked_claude, "inner_hardlink.md", MAX_CONFIG_FILE_BYTES),
            Err(err) if err.status == http::StatusCode::FORBIDDEN
        ));

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn grok_cli_sync_writes_0600_and_rejects_symlinks() {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!("af-grok-sync-{}", Uuid::new_v4()));
        let home = root.join("home");
        let grok_dir = home.join(".grok");
        fs::create_dir_all(&grok_dir).expect("mkdir .grok");

        let ok = sync_managed_instructions_to_installed_clis(
            "# Shared Grok Rules\n",
            &home,
            Some(&["grok".to_string()]),
        );
        assert_eq!(ok.len(), 1);
        assert_eq!(ok[0].root, "grok");
        assert_eq!(ok[0].path, "AGENTS.md");
        assert_eq!(ok[0].status, "synced", "{ok:?}");
        let synced_path = grok_dir.join("AGENTS.md");
        let body = fs::read_to_string(&synced_path).expect("read AGENTS.md");
        assert!(body.contains("Shared Grok Rules"));
        let mode = fs::symlink_metadata(&synced_path)
            .expect("stat AGENTS.md")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);

        let outside = root.join("outside.md");
        fs::write(&outside, "SECRET\n").expect("write outside");
        fs::remove_file(&synced_path).expect("remove AGENTS.md");
        std::os::unix::fs::symlink(&outside, &synced_path).expect("symlink AGENTS.md");
        let file_symlink = sync_managed_instructions_to_installed_clis(
            "# Blocked\n",
            &home,
            Some(&["grok".to_string()]),
        );
        assert_eq!(file_symlink[0].status, "error", "{file_symlink:?}");
        assert_eq!(
            fs::read_to_string(&outside).expect("read outside"),
            "SECRET\n"
        );

        let sym_home = root.join("sym-home");
        let real_dir = root.join("real-grok");
        fs::create_dir_all(&sym_home).expect("mkdir sym-home");
        fs::create_dir_all(&real_dir).expect("mkdir real-grok");
        std::os::unix::fs::symlink(&real_dir, sym_home.join(".grok")).expect("symlink .grok");
        let dir_symlink = sync_managed_instructions_to_installed_clis(
            "# Blocked Dir\n",
            &sym_home,
            Some(&["grok".to_string()]),
        );
        assert_eq!(dir_symlink[0].status, "error", "{dir_symlink:?}");
        assert!(!real_dir.join("AGENTS.md").exists());

        let _ = fs::remove_dir_all(&root);
    }
}
