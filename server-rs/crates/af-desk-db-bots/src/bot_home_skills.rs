use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use af_redact::{
    SecretVerdict, inspect_json_for_persistence, inspect_text_for_persistence,
    redact_text_secrets_untruncated_json, redacted_marker,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::{Value, json};

use crate::BotsDb;
use crate::skill_script_approvals::SkillScripts;
use crate::write_bots::{canonical_json_string, inspect_text_clean};
use af_desk_db_core::DbError;
use af_desk_db_core::{
    append_event_on_conn, new_uuid, now_millis, sha256_lower_hex, with_write_tx,
};

const DEFAULT_MIN_DISTINCT_RUNS: usize = 3;
const MAX_SKILL_TREE_FILES: usize = 256;
const MAX_SKILL_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_SKILL_MD_BYTES: u64 = 36_864;
const MAX_ACTIVE_SKILLS_PER_RUN: usize = 12;

const EXECUTABLE_EXTENSIONS: &[&str] = &[
    ".sh", ".bash", ".zsh", ".py", ".rb", ".pl", ".js", ".mjs", ".cjs", ".ts", ".mts", ".cts",
    ".ps1", ".bat", ".cmd", ".exe", ".bin",
];

const FORBIDDEN_PATH_SEGMENTS: &[&str] = &[".git", ".agent-flow", "agent-flow"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillTreeFile {
    pub rel_path: String,
    pub role: String,
    pub bytes: u64,
    pub sha256: String,
    pub executable: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SkillActivation {
    Activated(Value),
    ApprovalRequired(Value),
}

fn inspect_json_clean(raw: &str) -> Result<(), DbError> {
    match inspect_json_for_persistence(raw) {
        SecretVerdict::Clean => Ok(()),
        SecretVerdict::Sensitive { reason } => Err(DbError::InvalidInput {
            code: "secret_detected",
            message: format!("Persistence rejected: {reason}"),
        }),
        SecretVerdict::Indeterminate { reason } => Err(DbError::InvalidInput {
            code: "secret_inspection_indeterminate",
            message: format!("Persistence inspection indeterminate: {reason}"),
        }),
    }
}

fn validate_string_array_field(val: Option<&Value>, field: &str) -> Result<String, DbError> {
    let Some(raw) = val else {
        return Ok("[]".to_string());
    };
    let Some(items) = raw.as_array() else {
        return Err(DbError::InvalidInput {
            code: "invalid_skill_metadata",
            message: format!("{field} must be an array of non-empty strings"),
        });
    };
    let mut cleaned = Vec::with_capacity(items.len());
    for item in items {
        let Some(s) = item.as_str() else {
            return Err(DbError::InvalidInput {
                code: "invalid_skill_metadata",
                message: format!("{field} entries must be strings"),
            });
        };
        let trimmed = s.trim();
        if trimmed.is_empty() || s.bytes().any(|b| b < 0x20 || b == 0x7f) {
            return Err(DbError::InvalidInput {
                code: "invalid_skill_metadata",
                message: format!("{field} entries must be non-empty without control characters"),
            });
        }
        inspect_text_clean(s)?;
        cleaned.push(s.to_string());
    }
    let serialized = serde_json::to_string(&cleaned)?;
    inspect_json_clean(&serialized)?;
    Ok(serialized)
}

fn valid_hex(s: &str, expected_len: usize) -> bool {
    s.len() == expected_len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn json_str<'a>(val: &'a Value, camel: &str, snake: &str) -> Option<&'a str> {
    val.get(camel)
        .or_else(|| val.get(snake))
        .and_then(Value::as_str)
}

fn json_i64(val: &Value, camel: &str, snake: &str) -> Option<i64> {
    val.get(camel)
        .or_else(|| val.get(snake))
        .and_then(Value::as_i64)
}

pub(crate) fn validate_safe_id(
    raw: &str,
    code: &'static str,
    field: &str,
) -> Result<String, DbError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f)
        || FORBIDDEN_PATH_SEGMENTS
            .iter()
            .any(|seg| trimmed.eq_ignore_ascii_case(seg))
    {
        return Err(DbError::InvalidInput {
            code,
            message: format!("Invalid {field}"),
        });
    }
    inspect_text_clean(trimmed)?;
    Ok(trimmed.to_string())
}

fn classify_skill_role(rel_path: &str) -> &'static str {
    if rel_path == "SKILL.md" {
        "skill_md"
    } else if rel_path.starts_with("references/") {
        "reference"
    } else if rel_path.starts_with("scripts/") {
        "script"
    } else {
        "asset"
    }
}

fn is_executable_file(rel_path: &str, bytes: &[u8], meta: &fs::Metadata) -> bool {
    if rel_path.starts_with("scripts/") {
        return true;
    }
    let lower = rel_path.to_ascii_lowercase();
    if EXECUTABLE_EXTENSIONS.iter().any(|ext| lower.ends_with(ext)) {
        return true;
    }
    if bytes.starts_with(b"#!") {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if (meta.permissions().mode() & 0o111) != 0 {
            return true;
        }
    }
    #[cfg(not(unix))]
    let _ = meta;
    false
}

fn validate_skill_rel_segment(segment: &str) -> Result<(), DbError> {
    if segment.is_empty()
        || segment == "."
        || segment == ".."
        || segment.contains('\0')
        || segment.contains('\\')
        || segment.contains('/')
        || segment.bytes().any(|b| b < 0x20 || b == 0x7f)
        || FORBIDDEN_PATH_SEGMENTS
            .iter()
            .any(|forbidden| segment.eq_ignore_ascii_case(forbidden))
    {
        return Err(DbError::InvalidInput {
            code: "path_escape",
            message: format!("Unsafe skill path segment '{segment}'"),
        });
    }
    Ok(())
}

pub(crate) fn check_estop_on_conn(conn: &Connection) -> Result<(), DbError> {
    let val: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = 'estop' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if matches!(val.as_deref(), Some("1") | Some("true") | Some("on")) {
        return Err(DbError::Forbidden {
            code: "estop_active",
            message: "Nara emergency stop is active".to_string(),
        });
    }
    Ok(())
}

fn read_regular_file_strict(
    canonical_root: &Path,
    file_path: &Path,
    max_bytes: u64,
) -> Result<(Vec<u8>, fs::Metadata), DbError> {
    let lstat = fs::symlink_metadata(file_path)?;
    if lstat.file_type().is_symlink() {
        return Err(DbError::Forbidden {
            code: "symlink_rejected",
            message: "Symlink is forbidden".to_string(),
        });
    }
    if !lstat.file_type().is_file() {
        return Err(DbError::InvalidInput {
            code: "non_regular_file",
            message: "Non-regular file is forbidden".to_string(),
        });
    }
    let canonical_file = fs::canonicalize(file_path)?;
    if !canonical_file.starts_with(canonical_root) {
        return Err(DbError::Forbidden {
            code: "path_escape",
            message: "File escapes root".to_string(),
        });
    }
    let mut file = File::open(&canonical_file)?;
    let meta = file.metadata()?;
    if !meta.file_type().is_file() {
        return Err(DbError::InvalidInput {
            code: "non_regular_file",
            message: "Opened path is not a regular file".to_string(),
        });
    }
    if meta.len() > max_bytes {
        return Err(DbError::InvalidInput {
            code: "file_too_large",
            message: format!("File exceeds {max_bytes} bytes"),
        });
    }
    let mut buf = Vec::with_capacity(meta.len() as usize);
    file.read_to_end(&mut buf)?;
    if buf.len() as u64 > max_bytes {
        return Err(DbError::InvalidInput {
            code: "file_too_large",
            message: format!("File exceeds {max_bytes} bytes"),
        });
    }
    Ok((buf, meta))
}

fn walk_skill_dir_recursive(
    canonical_root: &Path,
    cur_dir: &Path,
    rel_prefix: &str,
    seen_lower: &mut HashSet<String>,
    out: &mut Vec<SkillTreeFile>,
) -> Result<(), DbError> {
    let mut entries = Vec::new();
    for entry_res in fs::read_dir(cur_dir)? {
        let entry = entry_res?;
        entries.push(entry);
    }
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let file_name_os = entry.file_name();
        let Some(name) = file_name_os.to_str() else {
            return Err(DbError::InvalidInput {
                code: "invalid_skill_path",
                message: "Non-UTF-8 file name in skill directory".to_string(),
            });
        };
        validate_skill_rel_segment(name)?;

        let entry_path = entry.path();
        let lstat = fs::symlink_metadata(&entry_path)?;
        if lstat.file_type().is_symlink() {
            return Err(DbError::Forbidden {
                code: "symlink_rejected",
                message: format!("Symlink is forbidden in skill tree: {name}"),
            });
        }

        let rel_path = if rel_prefix.is_empty() {
            name.to_string()
        } else {
            format!("{rel_prefix}/{name}")
        };
        let lower = rel_path.to_ascii_lowercase();
        if !seen_lower.insert(lower) {
            return Err(DbError::Conflict {
                code: "case_collision",
                message: format!("Case-insensitive path collision: {rel_path}"),
            });
        }

        let canonical_entry = fs::canonicalize(&entry_path)?;
        if !canonical_entry.starts_with(canonical_root) {
            return Err(DbError::Forbidden {
                code: "path_escape",
                message: format!("Skill entry escapes root: {rel_path}"),
            });
        }

        if lstat.file_type().is_dir() {
            walk_skill_dir_recursive(canonical_root, &canonical_entry, &rel_path, seen_lower, out)?;
        } else if lstat.file_type().is_file() {
            if out.len() >= MAX_SKILL_TREE_FILES {
                return Err(DbError::InvalidInput {
                    code: "skill_file_limit_exceeded",
                    message: format!("Skill tree exceeds {MAX_SKILL_TREE_FILES} files"),
                });
            }
            let (bytes, meta) =
                read_regular_file_strict(canonical_root, &entry_path, MAX_SKILL_FILE_BYTES)?;
            let role = classify_skill_role(&rel_path).to_string();
            let executable = is_executable_file(&rel_path, &bytes, &meta);
            let sha256 = sha256_lower_hex(&bytes);
            out.push(SkillTreeFile {
                rel_path,
                role,
                bytes: bytes.len() as u64,
                sha256,
                executable,
            });
        } else {
            return Err(DbError::InvalidInput {
                code: "non_regular_file",
                message: format!("Non-regular file in skill tree: {rel_path}"),
            });
        }
    }
    Ok(())
}

pub fn compute_skill_tree_sha256(
    skill_dir: &Path,
) -> Result<(String, Vec<SkillTreeFile>), DbError> {
    let root_lstat = fs::symlink_metadata(skill_dir)?;
    if root_lstat.file_type().is_symlink() {
        return Err(DbError::Forbidden {
            code: "symlink_rejected",
            message: "Skill root cannot be a symlink".to_string(),
        });
    }
    if !root_lstat.file_type().is_dir() {
        return Err(DbError::InvalidInput {
            code: "skill_root_not_directory",
            message: "Skill root is not a directory".to_string(),
        });
    }
    let canonical_root = fs::canonicalize(skill_dir)?;
    let mut seen_lower = HashSet::new();
    let mut files = Vec::new();
    walk_skill_dir_recursive(
        &canonical_root,
        &canonical_root,
        "",
        &mut seen_lower,
        &mut files,
    )?;
    files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    let digest_entries: Vec<Value> = files
        .iter()
        .map(|f| json!([f.rel_path, f.bytes, f.sha256]))
        .collect();
    let tree_sha256 =
        sha256_lower_hex(canonical_json_string(&Value::Array(digest_entries)).as_bytes());
    Ok((tree_sha256, files))
}

pub fn compute_skill_promote_binding_sha256(
    bot_id: &str,
    skill_id: &str,
    manifest_sha256: &str,
    tree_sha256: &str,
    git_commit: &str,
    policy_epoch: i64,
) -> String {
    let payload = json!([
        "skill_promote",
        bot_id,
        skill_id,
        manifest_sha256,
        tree_sha256,
        git_commit,
        policy_epoch
    ]);
    sha256_lower_hex(canonical_json_string(&payload).as_bytes())
}

pub fn compute_script_execution_binding_sha256(
    bot_id: &str,
    skill_id: &str,
    tree_sha256: &str,
    scripts: &[(String, String)],
) -> String {
    let mut sorted = scripts.to_vec();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let script_entries: Vec<Value> = sorted.into_iter().map(|(p, h)| json!([p, h])).collect();
    let payload = json!([
        "skill_script_exec",
        bot_id,
        skill_id,
        tree_sha256,
        script_entries
    ]);
    sha256_lower_hex(canonical_json_string(&payload).as_bytes())
}

fn redact_for_projection(raw: &str) -> String {
    let cleaned = raw.replace('\0', "");
    let first_pass = redact_text_secrets_untruncated_json(&cleaned);
    if inspect_text_for_persistence(&first_pass) == SecretVerdict::Clean {
        return first_pass;
    }
    let mut lines = Vec::new();
    for line in first_pass.lines() {
        if inspect_text_for_persistence(line) == SecretVerdict::Clean {
            lines.push(line.to_string());
        } else {
            lines.push(redacted_marker(line));
        }
    }
    let joined = lines.join("\n");
    if inspect_text_for_persistence(&joined) == SecretVerdict::Clean {
        joined
    } else {
        redacted_marker(&cleaned)
    }
}

pub(crate) fn validate_skill_md_file(skill_dir: &Path) -> Result<(usize, String), DbError> {
    let canonical_root = fs::canonicalize(skill_dir)?;
    let skill_md_path = canonical_root.join("SKILL.md");
    if !skill_md_path.exists() {
        return Err(DbError::InvalidInput {
            code: "missing_skill_md",
            message: "Skill directory must contain SKILL.md".to_string(),
        });
    }
    let (bytes, _) = read_regular_file_strict(&canonical_root, &skill_md_path, MAX_SKILL_MD_BYTES)?;
    if bytes.starts_with(&[0xef, 0xbb, 0xbf]) || bytes.contains(&0) {
        return Err(DbError::InvalidInput {
            code: "invalid_skill_markdown",
            message: "SKILL.md must be plain UTF-8 without BOM or NUL bytes".to_string(),
        });
    }
    let text = String::from_utf8(bytes).map_err(|_| DbError::InvalidInput {
        code: "invalid_skill_markdown",
        message: "SKILL.md must be valid UTF-8".to_string(),
    })?;
    let trimmed_len = text.trim().len();
    if trimmed_len == 0 {
        return Err(DbError::InvalidInput {
            code: "invalid_skill_markdown",
            message: "SKILL.md must be non-empty".to_string(),
        });
    }
    inspect_text_clean(&text)?;
    Ok((text.len(), text))
}

fn validate_path_segments(path: &Path) -> Result<(), DbError> {
    for comp in path.components() {
        match comp {
            Component::ParentDir => {
                return Err(DbError::Forbidden {
                    code: "path_escape",
                    message: format!("Parent traversal is forbidden in path: {}", path.display()),
                });
            }
            Component::Normal(seg) => {
                if let Some(s) = seg.to_str()
                    && FORBIDDEN_PATH_SEGMENTS
                        .iter()
                        .any(|f| s.eq_ignore_ascii_case(f))
                {
                    return Err(DbError::Forbidden {
                        code: "forbidden_path_segment",
                        message: format!("Forbidden path segment '{s}' in {}", path.display()),
                    });
                }
            }
            Component::Prefix(_) | Component::RootDir | Component::CurDir => {}
        }
    }
    Ok(())
}

pub(crate) fn ensure_real_dir(dir: &Path) -> Result<PathBuf, DbError> {
    validate_path_segments(dir)?;
    if let Ok(meta) = fs::symlink_metadata(dir) {
        if meta.file_type().is_symlink() {
            return Err(DbError::Forbidden {
                code: "symlink_rejected",
                message: format!("Directory cannot be a symlink: {}", dir.display()),
            });
        }
        if !meta.file_type().is_dir() {
            return Err(DbError::InvalidInput {
                code: "not_a_directory",
                message: format!("Expected directory: {}", dir.display()),
            });
        }
    } else {
        let mut cursor = dir;
        let mut existing_anc: Option<PathBuf> = None;
        while let Some(parent) = cursor.parent() {
            if let Ok(meta) = fs::symlink_metadata(parent) {
                if meta.file_type().is_symlink() {
                    return Err(DbError::Forbidden {
                        code: "symlink_rejected",
                        message: format!("Ancestor cannot be a symlink: {}", parent.display()),
                    });
                }
                if !meta.file_type().is_dir() {
                    return Err(DbError::InvalidInput {
                        code: "not_a_directory",
                        message: format!("Ancestor is not a directory: {}", parent.display()),
                    });
                }
                existing_anc = Some(parent.to_path_buf());
                break;
            }
            cursor = parent;
        }
        fs::create_dir_all(dir)?;
        if let Some(anc) = existing_anc
            && let Ok(rel) = dir.strip_prefix(&anc)
        {
            let mut probe = anc;
            for comp in rel.components() {
                probe.push(comp.as_os_str());
                let meta = fs::symlink_metadata(&probe)?;
                if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                    return Err(DbError::Forbidden {
                        code: "symlink_rejected",
                        message: format!("Invalid directory component: {}", probe.display()),
                    });
                }
            }
        }
    }
    let canonical = fs::canonicalize(dir)?;
    validate_path_segments(&canonical)?;
    Ok(canonical)
}

pub(crate) fn ensure_contained_subdir(
    parent_canonical: &Path,
    child_name: &str,
) -> Result<PathBuf, DbError> {
    let safe_child = validate_safe_id(child_name, "path_escape", "directory segment")?;
    let target = parent_canonical.join(&safe_child);
    if let Ok(meta) = fs::symlink_metadata(&target) {
        if meta.file_type().is_symlink() {
            return Err(DbError::Forbidden {
                code: "symlink_rejected",
                message: format!("Directory cannot be a symlink: {}", target.display()),
            });
        }
        if !meta.file_type().is_dir() {
            return Err(DbError::InvalidInput {
                code: "not_a_directory",
                message: format!("Expected directory: {}", target.display()),
            });
        }
    } else if let Err(err) = fs::create_dir(&target) {
        if err.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(err.into());
        }
        let meta = fs::symlink_metadata(&target)?;
        if meta.file_type().is_symlink() {
            return Err(DbError::Forbidden {
                code: "symlink_rejected",
                message: format!("Directory cannot be a symlink: {}", target.display()),
            });
        }
        if !meta.file_type().is_dir() {
            return Err(DbError::InvalidInput {
                code: "not_a_directory",
                message: format!("Expected directory: {}", target.display()),
            });
        }
    }
    let resolved = fs::canonicalize(&target)?;
    validate_path_segments(&resolved)?;
    if !resolved.starts_with(parent_canonical) {
        return Err(DbError::Forbidden {
            code: "path_escape",
            message: format!("Directory escapes containment root: {}", resolved.display()),
        });
    }
    Ok(resolved)
}

pub(crate) fn set_file_readonly(path: &Path) -> Result<(), DbError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o444))?;
    }
    #[cfg(not(unix))]
    {
        let mut perms = fs::metadata(path)?.permissions();
        perms.set_readonly(true);
        fs::set_permissions(path, perms)?;
    }
    Ok(())
}

pub(crate) fn remove_tree_safe(path: &Path) -> Result<(), DbError> {
    if !path.exists() && fs::symlink_metadata(path).is_err() {
        return Ok(());
    }
    let lstat = fs::symlink_metadata(path)?;
    if lstat.file_type().is_symlink() {
        fs::remove_file(path)?;
        return Ok(());
    }
    if lstat.file_type().is_dir() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o755));
        }
        for entry_res in fs::read_dir(path)? {
            let entry = entry_res?;
            remove_tree_safe(&entry.path())?;
        }
        fs::remove_dir(path)?;
    } else {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o644));
        }
        #[cfg(not(unix))]
        {
            let mut perms = lstat.permissions();
            perms.set_readonly(false);
            let _ = fs::set_permissions(path, perms);
        }
        fs::remove_file(path)?;
    }
    Ok(())
}

fn write_text_file_atomic(
    parent_canonical: &Path,
    file_name: &str,
    content: &str,
    readonly: bool,
) -> Result<PathBuf, DbError> {
    let safe_name = validate_safe_id(file_name, "path_escape", "file name")?;
    let dest = parent_canonical.join(&safe_name);
    if let Ok(meta) = fs::symlink_metadata(&dest)
        && meta.file_type().is_symlink()
    {
        return Err(DbError::Forbidden {
            code: "symlink_rejected",
            message: format!("Target file cannot be a symlink: {}", dest.display()),
        });
    }
    let tmp = parent_canonical.join(format!(".tmp-{safe_name}-{}", new_uuid()));
    fs::write(&tmp, content.as_bytes())?;
    if readonly {
        set_file_readonly(&tmp)?;
    }
    fs::rename(&tmp, &dest)?;
    Ok(dest)
}

fn install_verified_skill_atomic(
    skills_root_canonical: &Path,
    skill_id: &str,
    source_dir: &Path,
    expected_tree_sha256: &str,
) -> Result<(PathBuf, Vec<SkillTreeFile>), DbError> {
    let safe_skill_id = validate_safe_id(skill_id, "invalid_skill_id", "skillId")?;
    let (actual_tree_sha, files) = compute_skill_tree_sha256(source_dir)?;
    if !files.iter().any(|f| f.rel_path == "SKILL.md") {
        return Err(DbError::InvalidInput {
            code: "missing_skill_md",
            message: format!("Skill {safe_skill_id} is missing SKILL.md"),
        });
    }
    let _ = validate_skill_md_file(source_dir)?;
    if actual_tree_sha != expected_tree_sha256 {
        return Err(DbError::Conflict {
            code: "skill_tree_tampered",
            message: format!(
                "Skill {safe_skill_id} tree sha256 mismatch: expected {expected_tree_sha256}, got {actual_tree_sha}"
            ),
        });
    }

    let source_canonical = fs::canonicalize(source_dir)?;
    let tmp_dir = skills_root_canonical.join(format!(".tmp-{safe_skill_id}-{}", new_uuid()));
    fs::create_dir_all(&tmp_dir)?;
    let stage_res = (|| -> Result<(), DbError> {
        for f in &files {
            let src_file = source_canonical.join(&f.rel_path);
            let (bytes, _) =
                read_regular_file_strict(&source_canonical, &src_file, MAX_SKILL_FILE_BYTES)?;
            if sha256_lower_hex(&bytes) != f.sha256 {
                return Err(DbError::Conflict {
                    code: "skill_tree_tampered",
                    message: format!("File changed during copy: {}", f.rel_path),
                });
            }
            let dst_file = tmp_dir.join(&f.rel_path);
            if let Some(parent) = dst_file.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&dst_file, &bytes)?;
            set_file_readonly(&dst_file)?;
        }
        let (staged_sha, _) = compute_skill_tree_sha256(&tmp_dir)?;
        if staged_sha != expected_tree_sha256 {
            return Err(DbError::Conflict {
                code: "skill_tree_tampered",
                message: format!("Staged skill tree mismatch for {safe_skill_id}"),
            });
        }
        Ok(())
    })();
    if let Err(err) = stage_res {
        let _ = remove_tree_safe(&tmp_dir);
        return Err(err);
    }

    let dest_dir = skills_root_canonical.join(&safe_skill_id);
    if !dest_dir.starts_with(skills_root_canonical) {
        let _ = remove_tree_safe(&tmp_dir);
        return Err(DbError::Forbidden {
            code: "path_escape",
            message: format!("Skill destination escapes root: {}", dest_dir.display()),
        });
    }

    let mut backup_dir: Option<PathBuf> = None;
    if let Ok(meta) = fs::symlink_metadata(&dest_dir) {
        if meta.file_type().is_symlink() {
            let _ = remove_tree_safe(&tmp_dir);
            return Err(DbError::Forbidden {
                code: "symlink_rejected",
                message: format!("Existing skill path is a symlink: {}", dest_dir.display()),
            });
        }
        let bkp = skills_root_canonical.join(format!(".old-{safe_skill_id}-{}", new_uuid()));
        fs::rename(&dest_dir, &bkp)?;
        backup_dir = Some(bkp);
    }

    if let Err(err) = fs::rename(&tmp_dir, &dest_dir) {
        if let Some(ref bkp) = backup_dir {
            let _ = fs::rename(bkp, &dest_dir);
        }
        let _ = remove_tree_safe(&tmp_dir);
        return Err(err.into());
    }
    if let Some(bkp) = backup_dir {
        remove_tree_safe(&bkp)?;
    }
    Ok((dest_dir, files))
}

fn prune_unpinned_skill_dirs(
    skills_root_canonical: &Path,
    pinned_ids: &BTreeSet<String>,
) -> Result<(), DbError> {
    for entry_res in fs::read_dir(skills_root_canonical)? {
        let entry = entry_res?;
        let name_os = entry.file_name();
        let Some(name) = name_os.to_str() else {
            return Err(DbError::InvalidInput {
                code: "invalid_skill_path",
                message: "Non-UTF-8 entry in skills directory".to_string(),
            });
        };
        let path = entry.path();
        let lstat = fs::symlink_metadata(&path)?;
        if lstat.file_type().is_symlink() {
            return Err(DbError::Forbidden {
                code: "symlink_rejected",
                message: format!("Symlink is forbidden inside skills root: {name}"),
            });
        }
        if !pinned_ids.contains(name) {
            remove_tree_safe(&path)?;
        }
    }
    Ok(())
}

fn validate_catalog_pin_consistency(
    tx: &Connection,
    bot_id: &str,
    skill_id: &str,
) -> Result<(String, String), DbError> {
    let pin: Option<(String, String)> = tx
        .query_row(
            "SELECT git_commit, tree_sha256 FROM bot_skills WHERE bot_id = ?1 AND skill_id = ?2 LIMIT 1",
            params![bot_id, skill_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let catalog: Option<(String, String)> = tx
        .query_row(
            "SELECT git_commit, tree_sha256 FROM bot_skill_catalog WHERE bot_id = ?1 AND skill_id = ?2 LIMIT 1",
            params![bot_id, skill_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((pin_commit, pin_tree)) = pin else {
        if catalog.is_some() {
            return Err(DbError::Conflict {
                code: "skill_pin_conflict",
                message: format!(
                    "Catalog entry exists without authoritative pin in bot_skills for ({bot_id}, {skill_id})"
                ),
            });
        }
        return Err(DbError::NotFound {
            code: "skill_not_pinned",
            message: format!("Skill {skill_id} is not pinned for bot {bot_id}"),
        });
    };
    if let Some((cat_commit, cat_tree)) = catalog
        && (cat_commit != pin_commit || cat_tree != pin_tree)
    {
        return Err(DbError::Conflict {
            code: "skill_pin_conflict",
            message: format!(
                "Conflicting pins between bot_skills and bot_skill_catalog for ({bot_id}, {skill_id})"
            ),
        });
    }
    Ok((pin_commit, pin_tree))
}

fn build_procedure_skill_md(sig_sha256: &str, steps: &[(String, String, String)]) -> String {
    let mut out = String::new();
    out.push_str("---\n");
    out.push_str(&format!("name: procedure-{}\n", &sig_sha256[..12]));
    out.push_str("description: Staged candidate from repeated successful bot tool procedures\n");
    out.push_str("allowedTools:\n");
    let mut seen_tools = BTreeSet::new();
    for (tool_name, _, _) in steps {
        if seen_tools.insert(tool_name.as_str()) {
            out.push_str(&format!("  - {tool_name}\n"));
        }
    }
    out.push_str("---\n\n");
    out.push_str("# Staged Procedure Candidate\n\n");
    for (idx, (tool_name, route, schema_sha)) in steps.iter().enumerate() {
        out.push_str(&format!(
            "{}. `{tool_name}` (route=`{route}`, schema=`{schema_sha}`)\n",
            idx + 1
        ));
    }
    out
}

struct IntentRow {
    call_id: String,
    turn_key: String,
    slot: i64,
    created_at: i64,
    step_id: Option<String>,
    run_id: Option<String>,
    tool_name: String,
    route: String,
    schema_sha256: String,
    payload_sha256: String,
}

type ProcedureStepSig = (String, String, String);

struct ProcedureGroup {
    signature: Vec<ProcedureStepSig>,
    distinct_runs: BTreeSet<String>,
    step_ids: BTreeSet<String>,
    call_ids: BTreeSet<String>,
}

impl BotsDb<'_> {
    pub fn detect_skill_promotion_candidates(
        &self,
        bot_id: &str,
        min_distinct_runs: usize,
    ) -> Result<Vec<Value>, DbError> {
        let threshold = if min_distinct_runs == 0 {
            DEFAULT_MIN_DISTINCT_RUNS
        } else {
            min_distinct_runs
        };
        let bot = self.get_bot(bot_id)?;
        let resolved_bot_id = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();

        let rows = self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT i.call_id, i.turn_key, i.slot, i.created_at, i.step_id, s.run_id, \
                 i.tool_name, i.route, i.schema_sha256, i.payload_sha256 \
                 FROM bot_tool_intents i \
                 INNER JOIN bot_tool_receipts r ON r.call_id = i.call_id \
                 LEFT JOIN bot_run_steps s ON s.step_id = i.step_id \
                 WHERE i.bot_id = ?1 AND r.outcome = 'succeeded' \
                 ORDER BY i.created_at ASC, i.turn_key ASC, i.slot ASC, i.call_id ASC",
            )?;
            let mapped = stmt
                .query_map([&resolved_bot_id], |r| {
                    Ok(IntentRow {
                        call_id: r.get(0)?,
                        turn_key: r.get(1)?,
                        slot: r.get(2)?,
                        created_at: r.get(3)?,
                        step_id: r.get(4)?,
                        run_id: r.get(5)?,
                        tool_name: r.get(6)?,
                        route: r.get(7)?,
                        schema_sha256: r.get(8)?,
                        payload_sha256: r.get(9)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(mapped)
        })?;

        let mut turn_to_run: BTreeMap<String, Option<String>> = BTreeMap::new();
        for row in &rows {
            if let Some(ref rid) = row.run_id {
                match turn_to_run.get(&row.turn_key) {
                    None => {
                        turn_to_run.insert(row.turn_key.clone(), Some(rid.clone()));
                    }
                    Some(Some(existing)) if existing != rid => {
                        turn_to_run.insert(row.turn_key.clone(), None);
                    }
                    _ => {}
                }
            }
        }

        let mut seen_call_ids = HashSet::new();
        let mut seen_step_ids = HashSet::new();
        let mut seen_run_dedup_keys = HashSet::new();
        let mut steps_by_run: BTreeMap<String, Vec<IntentRow>> = BTreeMap::new();

        for row in rows {
            if !seen_call_ids.insert(row.call_id.clone()) {
                continue;
            }
            if let Some(ref sid) = row.step_id
                && !seen_step_ids.insert(sid.clone())
            {
                continue;
            }
            let run_key = row
                .run_id
                .clone()
                .or_else(|| turn_to_run.get(&row.turn_key).and_then(|v| v.clone()))
                .unwrap_or_else(|| format!("turn:{}", row.turn_key));
            let dedup_key = (
                run_key.clone(),
                row.tool_name.clone(),
                row.route.clone(),
                row.schema_sha256.clone(),
                row.payload_sha256.clone(),
            );
            if !seen_run_dedup_keys.insert(dedup_key) {
                continue;
            }
            steps_by_run.entry(run_key).or_default().push(row);
        }

        let mut groups: BTreeMap<String, ProcedureGroup> = BTreeMap::new();
        for (run_key, mut run_items) in steps_by_run {
            run_items.sort_by(|a, b| {
                a.created_at
                    .cmp(&b.created_at)
                    .then_with(|| a.turn_key.cmp(&b.turn_key))
                    .then_with(|| a.slot.cmp(&b.slot))
                    .then_with(|| a.call_id.cmp(&b.call_id))
            });
            if run_items.is_empty() {
                continue;
            }
            let sig: Vec<ProcedureStepSig> = run_items
                .iter()
                .map(|item| {
                    (
                        item.tool_name.clone(),
                        item.route.clone(),
                        item.schema_sha256.clone(),
                    )
                })
                .collect();
            let sig_json = Value::Array(sig.iter().map(|(t, r, s)| json!([t, r, s])).collect());
            let sig_sha256 = sha256_lower_hex(canonical_json_string(&sig_json).as_bytes());
            let entry = groups.entry(sig_sha256).or_insert_with(|| ProcedureGroup {
                signature: sig,
                distinct_runs: BTreeSet::new(),
                step_ids: BTreeSet::new(),
                call_ids: BTreeSet::new(),
            });
            entry.distinct_runs.insert(run_key);
            for item in run_items {
                entry.call_ids.insert(item.call_id);
                if let Some(sid) = item.step_id {
                    entry.step_ids.insert(sid);
                }
            }
        }

        struct PreparedCandidate {
            staging_id: String,
            sig_sha256: String,
            skill_uri: String,
            tree_sha256: String,
            files_json: String,
            signature: Vec<ProcedureStepSig>,
            distinct_runs: Vec<String>,
            step_ids: Vec<String>,
            call_ids: Vec<String>,
        }

        let mut prepared = Vec::new();
        for (sig_sha256, group) in groups {
            if group.distinct_runs.len() < threshold {
                continue;
            }
            for (tool_name, route, schema_sha) in &group.signature {
                inspect_text_clean(tool_name)?;
                inspect_text_clean(route)?;
                inspect_text_clean(schema_sha)?;
            }
            let skill_uri = format!("procedure://{sig_sha256}");
            inspect_text_clean(&skill_uri)?;

            let skill_md = build_procedure_skill_md(&sig_sha256, &group.signature);
            inspect_text_clean(&skill_md)?;
            let skill_md_sha = sha256_lower_hex(skill_md.as_bytes());
            let tree_entries = json!([["SKILL.md", skill_md.len(), skill_md_sha]]);
            let tree_sha256 = sha256_lower_hex(canonical_json_string(&tree_entries).as_bytes());
            let steps_meta: Vec<Value> = group
                .signature
                .iter()
                .map(|(tool_name, route, schema_sha)| {
                    json!({
                        "toolName": tool_name,
                        "route": route,
                        "schemaSha256": schema_sha
                    })
                })
                .collect();
            let files_val = json!({
                "schema": 1,
                "kind": "procedure_candidate",
                "procedureSignatureSha256": sig_sha256,
                "steps": steps_meta,
                "distinctRunCount": group.distinct_runs.len(),
                "files": [
                    {
                        "relPath": "SKILL.md",
                        "role": "skill_md",
                        "sha256": skill_md_sha,
                        "bytes": skill_md.len()
                    }
                ]
            });
            let files_json = serde_json::to_string(&files_val)?;
            inspect_text_clean(&files_json)?;

            let staging_seed = format!("{resolved_bot_id}:{sig_sha256}");
            let staging_id = format!(
                "stg_proc_{}",
                &sha256_lower_hex(staging_seed.as_bytes())[..24]
            );
            prepared.push(PreparedCandidate {
                staging_id,
                sig_sha256,
                skill_uri,
                tree_sha256,
                files_json,
                signature: group.signature,
                distinct_runs: group.distinct_runs.into_iter().collect(),
                step_ids: group.step_ids.into_iter().collect(),
                call_ids: group.call_ids.into_iter().collect(),
            });
        }

        if prepared.is_empty() {
            return Ok(Vec::new());
        }

        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut out = Vec::with_capacity(prepared.len());
                for cand in &prepared {
                    tx.execute(
                        "INSERT INTO bot_skill_staging \
                         (staging_id, bot_id, server_id, skill_uri, manifest_sha256, tree_sha256, \
                          is_dynamic, files_json, status, created_at, updated_at) \
                         VALUES (?1, ?2, 'local_procedure', ?3, ?4, ?5, 0, ?6, 'staged', ?7, ?7) \
                         ON CONFLICT(bot_id, server_id, skill_uri, tree_sha256) DO UPDATE SET \
                         manifest_sha256 = excluded.manifest_sha256, \
                         files_json = excluded.files_json, \
                         status = CASE WHEN bot_skill_staging.status = 'promoted' THEN 'promoted' ELSE 'staged' END, \
                         updated_at = excluded.updated_at",
                        params![
                            cand.staging_id,
                            resolved_bot_id,
                            cand.skill_uri,
                            cand.sig_sha256,
                            cand.tree_sha256,
                            cand.files_json,
                            now
                        ],
                    )?;
                    let actual_staging_id: String = tx.query_row(
                        "SELECT staging_id FROM bot_skill_staging \
                         WHERE bot_id = ?1 AND server_id = 'local_procedure' AND skill_uri = ?2 AND tree_sha256 = ?3 LIMIT 1",
                        params![resolved_bot_id, cand.skill_uri, cand.tree_sha256],
                        |r| r.get(0),
                    )?;
                    let (status, approval_id, created_at, updated_at): (
                        String,
                        Option<String>,
                        i64,
                        i64,
                    ) = tx.query_row(
                        "SELECT status, approval_id, created_at, updated_at \
                         FROM bot_skill_staging WHERE staging_id = ?1 LIMIT 1",
                        [&actual_staging_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )?;

                    for step_id in &cand.step_ids {
                        let valid_step: Option<String> = tx
                            .query_row(
                                "SELECT r.bot_id FROM bot_run_steps s \
                                 INNER JOIN bot_runs r ON r.run_id = s.run_id \
                                 WHERE s.step_id = ?1 LIMIT 1",
                                [step_id],
                                |r| r.get(0),
                            )
                            .optional()?;
                        if valid_step.as_deref() == Some(resolved_bot_id.as_str()) {
                            tx.execute(
                                "INSERT OR IGNORE INTO bot_skill_promotion_sources (staging_id, step_id) VALUES (?1, ?2)",
                                params![actual_staging_id, step_id],
                            )?;
                        }
                    }

                    let mut source_steps = Vec::new();
                    {
                        let mut src_stmt = tx.prepare(
                            "SELECT step_id FROM bot_skill_promotion_sources WHERE staging_id = ?1 ORDER BY step_id ASC",
                        )?;
                        let src_rows = src_stmt.query_map([&actual_staging_id], |r| r.get::<_, String>(0))?;
                        for sr in src_rows {
                            source_steps.push(sr?);
                        }
                    }

                    let sig_json: Vec<Value> = cand
                        .signature
                        .iter()
                        .map(|(t, r, s)| json!({ "toolName": t, "route": r, "schemaSha256": s }))
                        .collect();
                    out.push(json!({
                        "stagingId": actual_staging_id,
                        "botId": resolved_bot_id,
                        "skillUri": cand.skill_uri,
                        "manifestSha256": cand.sig_sha256,
                        "treeSha256": cand.tree_sha256,
                        "status": status,
                        "approvalId": approval_id,
                        "createdAt": created_at,
                        "updatedAt": updated_at,
                        "distinctRunCount": cand.distinct_runs.len(),
                        "distinctRuns": cand.distinct_runs,
                        "sourceStepIds": source_steps,
                        "callIds": cand.call_ids,
                        "procedure": sig_json
                    }));
                }
                Ok(out)
            })
        })
    }

    pub fn promote_staged_bot_skill(&self, bot_id: &str, input: &Value) -> Result<Value, DbError> {
        let staging_id = json_str(input, "stagingId", "staging_id")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_staging_id",
                message: "stagingId is required".to_string(),
            })?
            .to_string();
        inspect_text_clean(&staging_id)?;

        let raw_skill_id =
            json_str(input, "skillId", "skill_id").ok_or_else(|| DbError::InvalidInput {
                code: "invalid_skill_id",
                message: "skillId is required".to_string(),
            })?;
        let skill_id = validate_safe_id(raw_skill_id, "invalid_skill_id", "skillId")?;

        let git_commit = json_str(input, "gitCommit", "git_commit")
            .filter(|s| valid_hex(s, 40))
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_git_commit",
                message: "gitCommit must be 40 lowercase hex characters".to_string(),
            })?
            .to_string();
        let tree_sha256 = json_str(input, "treeSha256", "tree_sha256")
            .filter(|s| valid_hex(s, 64))
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_tree_sha256",
                message: "treeSha256 must be 64 lowercase hex characters".to_string(),
            })?
            .to_string();
        let manifest_sha256 = json_str(input, "manifestSha256", "manifest_sha256")
            .filter(|s| valid_hex(s, 64))
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_manifest_sha256",
                message: "manifestSha256 must be 64 lowercase hex characters".to_string(),
            })?
            .to_string();

        let approval_id = json_str(input, "approvalId", "approval_id")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_approval_id",
                message: "approvalId is required".to_string(),
            })?
            .to_string();
        inspect_text_clean(&approval_id)?;

        let expected_policy_epoch = json_i64(input, "expectedPolicyEpoch", "expected_policy_epoch")
            .filter(|v| *v >= 1)
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_policy_epoch",
                message: "expectedPolicyEpoch must be >= 1".to_string(),
            })?;

        let channel = json_str(input, "channel", "channel").map(ToString::to_string);
        if channel
            .as_deref()
            .is_some_and(|ch| ch.eq_ignore_ascii_case("email"))
        {
            return Err(DbError::Forbidden {
                code: "email_approval_channel_forbidden",
                message: "Approvals over email channel are forbidden".to_string(),
            });
        }
        if let Some(ref ch) = channel {
            inspect_text_clean(ch)?;
        }
        let actor = json_str(input, "actor", "actor")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("owner")
            .to_string();
        inspect_text_clean(&actor)?;

        let catalog_name = json_str(input, "name", "name")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&skill_id)
            .to_string();
        let catalog_desc = json_str(input, "description", "description")
            .map(ToString::to_string)
            .unwrap_or_default();
        let catalog_origin = json_str(input, "origin", "origin")
            .filter(|o| matches!(*o, "owner" | "imported" | "plugin"))
            .unwrap_or("owner")
            .to_string();
        let catalog_version = json_str(input, "version", "version").map(ToString::to_string);
        let instructions_bytes = json_i64(input, "instructionsBytes", "instructions_bytes")
            .filter(|v| (1..=32_768).contains(v))
            .unwrap_or(1);
        inspect_text_clean(&catalog_name)?;
        inspect_text_clean(&catalog_desc)?;
        if let Some(ref ver) = catalog_version {
            inspect_text_clean(ver)?;
        }
        let triggers_json = validate_string_array_field(input.get("triggers"), "triggers")?;
        let tools_json = validate_string_array_field(
            input
                .get("allowedTools")
                .or_else(|| input.get("allowed_tools")),
            "allowedTools",
        )?;
        let manifest_json = input
            .get("manifest")
            .map(serde_json::to_string)
            .transpose()?
            .unwrap_or_else(|| "[]".to_string());
        inspect_json_clean(&manifest_json)?;

        let bot = self.get_bot(bot_id)?;
        let resolved_bot_id = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        let expected_payload_sha = compute_skill_promote_binding_sha256(
            &resolved_bot_id,
            &skill_id,
            &manifest_sha256,
            &tree_sha256,
            &git_commit,
            expected_policy_epoch,
        );
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                check_estop_on_conn(tx)?;
                let (live_state, live_epoch): (String, i64) = tx
                    .query_row(
                        "SELECT state, policy_epoch FROM bots WHERE bot_id = ?1 LIMIT 1",
                        [&resolved_bot_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound {
                        code: "bot_not_found",
                        message: format!("Bot {resolved_bot_id} not found"),
                    })?;
                if live_state != "active" {
                    return Err(DbError::Conflict {
                        code: "bot_not_active",
                        message: format!("Bot {resolved_bot_id} is not active (state={live_state})"),
                    });
                }
                if live_epoch != expected_policy_epoch {
                    return Err(DbError::Conflict {
                        code: "policy_epoch_mismatch",
                        message: format!(
                            "Expected policyEpoch {expected_policy_epoch}, live policyEpoch {live_epoch}"
                        ),
                    });
                }

                struct StagingRow {
                    bot_id: String,
                    skill_uri: String,
                    manifest_sha256: String,
                    tree_sha256: String,
                    is_dynamic: bool,
                    files_json: String,
                    status: String,
                }
                let staging: Option<StagingRow> = tx
                    .query_row(
                        "SELECT bot_id, skill_uri, manifest_sha256, tree_sha256, is_dynamic, files_json, status \
                         FROM bot_skill_staging WHERE staging_id = ?1 LIMIT 1",
                        [&staging_id],
                        |r| {
                            Ok(StagingRow {
                                bot_id: r.get(0)?,
                                skill_uri: r.get(1)?,
                                manifest_sha256: r.get(2)?,
                                tree_sha256: r.get(3)?,
                                is_dynamic: r.get::<_, i64>(4)? != 0,
                                files_json: r.get(5)?,
                                status: r.get(6)?,
                            })
                        },
                    )
                    .optional()?;
                let Some(stg) = staging else {
                    return Err(DbError::NotFound {
                        code: "staging_not_found",
                        message: format!("Skill staging {staging_id} not found"),
                    });
                };
                if stg.bot_id != resolved_bot_id {
                    return Err(DbError::Conflict {
                        code: "staging_bot_mismatch",
                        message: "Skill staging belongs to another bot".to_string(),
                    });
                }
                if !matches!(stg.status.as_str(), "staged" | "verified") {
                    return Err(DbError::Conflict {
                        code: "invalid_staging_status",
                        message: format!("Staging status '{}' cannot be promoted", stg.status),
                    });
                }
                if stg.manifest_sha256 != manifest_sha256 || stg.tree_sha256 != tree_sha256 {
                    return Err(DbError::Conflict {
                        code: "staging_digest_mismatch",
                        message: "Staged manifestSha256 or treeSha256 does not match approval input"
                            .to_string(),
                    });
                }
                inspect_text_clean(&stg.skill_uri)?;
                inspect_text_clean(&stg.files_json)?;

                struct ApprovalRow {
                    bot_id: String,
                    action_class: String,
                    payload_sha256: String,
                    policy_epoch: i64,
                    status: String,
                    channel: Option<String>,
                }
                let appr: Option<ApprovalRow> = tx
                    .query_row(
                        "SELECT bot_id, action_class, payload_sha256, policy_epoch, status, channel \
                         FROM bot_approvals WHERE approval_id = ?1 LIMIT 1",
                        [&approval_id],
                        |r| {
                            Ok(ApprovalRow {
                                bot_id: r.get(0)?,
                                action_class: r.get(1)?,
                                payload_sha256: r.get(2)?,
                                policy_epoch: r.get(3)?,
                                status: r.get(4)?,
                                channel: r.get(5)?,
                            })
                        },
                    )
                    .optional()?;
                let Some(apr) = appr else {
                    return Err(DbError::NotFound {
                        code: "approval_not_found",
                        message: format!("Approval {approval_id} not found"),
                    });
                };
                if apr
                    .channel
                    .as_deref()
                    .is_some_and(|ch| ch.eq_ignore_ascii_case("email"))
                {
                    return Err(DbError::Forbidden {
                        code: "email_approval_channel_forbidden",
                        message: "Approvals over email channel are forbidden".to_string(),
                    });
                }
                if apr.bot_id != resolved_bot_id {
                    return Err(DbError::Conflict {
                        code: "approval_bot_mismatch",
                        message: "Approval belongs to another bot".to_string(),
                    });
                }
                if apr.action_class != "write_scoped" {
                    return Err(DbError::Conflict {
                        code: "approval_action_class_mismatch",
                        message: format!(
                            "Skill promotion requires write_scoped approval, got '{}'",
                            apr.action_class
                        ),
                    });
                }
                if apr.policy_epoch != expected_policy_epoch {
                    return Err(DbError::Conflict {
                        code: "approval_epoch_mismatch",
                        message: "Approval policyEpoch does not match expectedPolicyEpoch".to_string(),
                    });
                }
                if apr.payload_sha256 != expected_payload_sha {
                    return Err(DbError::Conflict {
                        code: "approval_payload_mismatch",
                        message: "Approval payloadSha256 does not match skill promotion binding"
                            .to_string(),
                    });
                }

                let changed = tx.execute(
                    "UPDATE bot_approvals \
                     SET status = 'consumed', approved_at = COALESCE(approved_at, ?1), consumed_at = ?1, approved_by = ?2 \
                     WHERE approval_id = ?3 AND bot_id = ?4 AND action_class = 'write_scoped' \
                     AND payload_sha256 = ?5 AND policy_epoch = ?6 \
                     AND status IN ('pending', 'approved') AND consumed_at IS NULL AND expires_at > ?1",
                    params![
                        now,
                        actor,
                        approval_id,
                        resolved_bot_id,
                        expected_payload_sha,
                        expected_policy_epoch
                    ],
                )?;
                if changed != 1 {
                    return Err(DbError::Conflict {
                        code: "approval_already_consumed_or_expired",
                        message: format!(
                            "Approval {approval_id} cannot be consumed (status={})",
                            apr.status
                        ),
                    });
                }

                let prev_pin: Option<(String, String)> = tx
                    .query_row(
                        "SELECT git_commit, tree_sha256 FROM bot_skills WHERE bot_id = ?1 AND skill_id = ?2 LIMIT 1",
                        params![resolved_bot_id, skill_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let prev_cat: Option<(String, String)> = tx
                    .query_row(
                        "SELECT git_commit, tree_sha256 FROM bot_skill_catalog WHERE bot_id = ?1 AND skill_id = ?2 LIMIT 1",
                        params![resolved_bot_id, skill_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                if prev_pin.is_none() && prev_cat.is_some() {
                    return Err(DbError::Conflict {
                        code: "skill_pin_conflict",
                        message: format!(
                            "Catalog entry exists without authoritative pin in bot_skills for ({resolved_bot_id}, {skill_id})"
                        ),
                    });
                }
                if let (Some((pc, pt)), Some((cc, ct))) = (&prev_pin, &prev_cat)
                    && (pc != cc || pt != ct)
                {
                    return Err(DbError::Conflict {
                        code: "skill_pin_conflict",
                        message: format!(
                            "Conflicting pins between bot_skills and bot_skill_catalog for ({resolved_bot_id}, {skill_id})"
                        ),
                    });
                }

                tx.execute(
                    "INSERT INTO bot_skills (bot_id, skill_id, git_commit, tree_sha256, pinned_by, pinned_at) \
                     VALUES (?1, ?2, ?3, ?4, 'owner', ?5) \
                     ON CONFLICT(bot_id, skill_id) DO UPDATE SET \
                     git_commit = excluded.git_commit, tree_sha256 = excluded.tree_sha256, \
                     pinned_by = 'owner', pinned_at = excluded.pinned_at",
                    params![resolved_bot_id, skill_id, git_commit, tree_sha256, now],
                )?;

                tx.execute(
                    "INSERT INTO bot_skill_catalog \
                     (bot_id, skill_id, git_commit, tree_sha256, name, description, triggers_json, \
                      allowed_tools_json, version, manifest_json, instructions_bytes, origin, pinned_by, pinned_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 'owner', ?13) \
                     ON CONFLICT(bot_id, skill_id) DO UPDATE SET \
                     git_commit = excluded.git_commit, tree_sha256 = excluded.tree_sha256, \
                     name = excluded.name, description = excluded.description, \
                     triggers_json = excluded.triggers_json, allowed_tools_json = excluded.allowed_tools_json, \
                     version = excluded.version, manifest_json = excluded.manifest_json, \
                     instructions_bytes = excluded.instructions_bytes, origin = excluded.origin, \
                     pinned_by = 'owner', pinned_at = excluded.pinned_at",
                    params![
                        resolved_bot_id,
                        skill_id,
                        git_commit,
                        tree_sha256,
                        catalog_name,
                        catalog_desc,
                        triggers_json,
                        tools_json,
                        catalog_version,
                        manifest_json,
                        instructions_bytes,
                        catalog_origin,
                        now
                    ],
                )?;

                if stg.is_dynamic
                    || prev_pin
                        .as_ref()
                        .is_some_and(|(_, old_tree)| old_tree != &tree_sha256)
                {
                    tx.execute(
                        "DELETE FROM bot_skill_script_approvals WHERE bot_id = ?1 AND skill_id = ?2",
                        params![resolved_bot_id, skill_id],
                    )?;
                }

                tx.execute(
                    "UPDATE bot_skill_staging SET status = 'promoted', approval_id = ?1, updated_at = ?2 \
                     WHERE staging_id = ?3",
                    params![approval_id, now, staging_id],
                )?;

                append_event_on_conn(
                    tx,
                    None,
                    "bot.skill.pinned",
                    &json!({
                        "botId": resolved_bot_id,
                        "skillId": skill_id,
                        "stagingId": staging_id,
                        "gitCommit": git_commit,
                        "treeSha256": tree_sha256,
                        "approvalId": approval_id
                    }),
                )?;

                Ok(json!({
                    "ok": true,
                    "botId": resolved_bot_id,
                    "skillId": skill_id,
                    "stagingId": staging_id,
                    "gitCommit": git_commit,
                    "treeSha256": tree_sha256,
                    "manifestSha256": manifest_sha256,
                    "approvalId": approval_id,
                    "payloadSha256": expected_payload_sha,
                    "policyEpoch": expected_policy_epoch,
                    "pinnedBy": "owner",
                    "pinnedAt": now
                }))
            })
        })
    }
}

pub struct ActivateBotSkillForSessionInput<'a> {
    pub data_dir: &'a Path,
    pub bot_id: &'a str,
    pub skill_id: &'a str,
    pub run_id: Option<&'a str>,
    pub script_approval_id: Option<&'a str>,
    pub scripts_in_scope: bool,
}

fn check_dir_component_no_symlink(path: &Path) -> Result<(), DbError> {
    let meta = fs::symlink_metadata(path).map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => DbError::InvalidInput {
            code: "invalid_skill_dir",
            message: "Installed skill directory not found".to_string(),
        },
        _ => DbError::InvalidInput {
            code: "invalid_skill_dir",
            message: "Installed skill directory could not be read".to_string(),
        },
    })?;
    if meta.file_type().is_symlink() {
        return Err(DbError::Forbidden {
            code: "symlink_rejected",
            message: "Symlink is forbidden in skill path".to_string(),
        });
    }
    if !meta.file_type().is_dir() {
        return Err(DbError::InvalidInput {
            code: "invalid_skill_dir",
            message: "Installed skill path is not a directory".to_string(),
        });
    }
    Ok(())
}

fn resolve_installed_skill_dir_no_symlink(
    data_dir: &Path,
    bot_id: &str,
    skill_id: &str,
) -> Result<PathBuf, DbError> {
    validate_safe_id(bot_id, "invalid_bot_id", "botId")?;
    validate_safe_id(skill_id, "invalid_skill_id", "skillId")?;
    let io_err = |err: std::io::Error| match err.kind() {
        std::io::ErrorKind::NotFound => DbError::InvalidInput {
            code: "invalid_skill_dir",
            message: "Installed skill directory not found".to_string(),
        },
        _ => DbError::InvalidInput {
            code: "invalid_skill_dir",
            message: "Installed skill directory could not be read".to_string(),
        },
    };
    let canon_root = fs::canonicalize(data_dir).map_err(io_err)?;
    check_dir_component_no_symlink(&canon_root)?;
    let bots_dir = canon_root.join("bots");
    check_dir_component_no_symlink(&bots_dir)?;
    let bot_dir = bots_dir.join(bot_id);
    check_dir_component_no_symlink(&bot_dir)?;
    let skills_dir = bot_dir.join("skills");
    check_dir_component_no_symlink(&skills_dir)?;
    let skill_dir = skills_dir.join(skill_id);
    check_dir_component_no_symlink(&skill_dir)?;
    let canon_skills = fs::canonicalize(&skills_dir).map_err(io_err)?;
    let canon_skill = fs::canonicalize(&skill_dir).map_err(io_err)?;
    if !canon_skills.starts_with(&canon_root)
        || !canon_skill.starts_with(&canon_skills)
        || canon_skill == canon_skills
    {
        return Err(DbError::Forbidden {
            code: "path_escape",
            message: "Skill path escapes allowed directory".to_string(),
        });
    }
    Ok(canon_skill)
}

fn sanitize_skill_io_error(err: DbError) -> DbError {
    match err {
        DbError::Io(_) => DbError::InvalidInput {
            code: "invalid_skill_dir",
            message: "Installed skill directory could not be read".to_string(),
        },
        other => other,
    }
}

fn insert_skill_activation_audit_run_on_tx(
    tx: &Connection,
    bot_id: &str,
    policy_epoch: i64,
    now: i64,
) -> Result<String, DbError> {
    let run_id = new_uuid();
    let chain_id = format!("skill-activate:{run_id}");
    tx.execute(
        "INSERT INTO bot_runs \
         (run_id, bot_id, domain, chain_id, routine_id, root_principal, taint, \
          authority_ceiling, policy_epoch, state, token_budget, tokens_used, \
          created_at, updated_at, finished_at) \
         VALUES (?1, ?2, 'custom', ?3, NULL, 'owner', 0, 0, ?4, 'QUIET_SKIP', 1, 0, ?5, ?5, ?5)",
        params![run_id, bot_id, chain_id, policy_epoch, now],
    )?;
    Ok(run_id)
}

impl BotsDb<'_> {
    pub fn activate_bot_skill_for_session(
        &self,
        input: &ActivateBotSkillForSessionInput<'_>,
    ) -> Result<SkillActivation, DbError> {
        let skill_id = validate_safe_id(input.skill_id, "invalid_skill_id", "skillId")?;
        let requested_run_id = match input.run_id {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(DbError::InvalidInput {
                        code: "invalid_run_id",
                        message: "runId must be a non-empty string".to_string(),
                    });
                }
                inspect_text_clean(trimmed)?;
                Some(trimmed.to_string())
            }
            None => None,
        };
        let script_approval_id = input
            .script_approval_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        if let Some(ref said) = script_approval_id {
            inspect_text_clean(said)?;
        }
        if !input.scripts_in_scope {
            return Err(DbError::Forbidden {
                code: "project_forbidden",
                message: "This session is not permitted to access this bot's project.".to_string(),
            });
        }

        let bot = self.get_bot(input.bot_id)?;
        let resolved_bot_id = validate_safe_id(
            bot.get("botId")
                .and_then(Value::as_str)
                .unwrap_or(input.bot_id),
            "invalid_bot_id",
            "botId",
        )?;
        let skill_dir =
            resolve_installed_skill_dir_no_symlink(input.data_dir, &resolved_bot_id, &skill_id)?;
        let (actual_tree_sha256, files) =
            compute_skill_tree_sha256(&skill_dir).map_err(sanitize_skill_io_error)?;
        if !files.iter().any(|f| f.rel_path == "SKILL.md") {
            return Err(DbError::InvalidInput {
                code: "missing_skill_md",
                message: "Skill directory must contain SKILL.md".to_string(),
            });
        }
        let (instructions_bytes, _) =
            validate_skill_md_file(&skill_dir).map_err(sanitize_skill_io_error)?;

        let script_files: Vec<&SkillTreeFile> = files.iter().filter(|f| f.executable).collect();

        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                check_estop_on_conn(tx)?;
                let (bot_state, live_epoch): (String, i64) = tx
                    .query_row(
                        "SELECT state, policy_epoch FROM bots WHERE bot_id = ?1 LIMIT 1",
                        [&resolved_bot_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound {
                        code: "bot_not_found",
                        message: format!("Bot {resolved_bot_id} not found"),
                    })?;
                if bot_state != "active" {
                    return Err(DbError::Conflict {
                        code: "bot_not_active",
                        message: format!("Bot {resolved_bot_id} is not active (state={bot_state})"),
                    });
                }

                if let Some(ref run_id) = requested_run_id {
                    let run_owner: Option<String> = tx
                        .query_row(
                            "SELECT bot_id FROM bot_runs WHERE run_id = ?1 LIMIT 1",
                            [run_id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    let Some(owner_bot) = run_owner else {
                        return Err(DbError::NotFound {
                            code: "run_not_found",
                            message: format!("Bot run {run_id} not found"),
                        });
                    };
                    if owner_bot != resolved_bot_id {
                        return Err(DbError::Conflict {
                            code: "run_bot_mismatch",
                            message: "Run belongs to another bot".to_string(),
                        });
                    }
                }

                let (git_commit, pinned_tree_sha256) =
                    validate_catalog_pin_consistency(tx, &resolved_bot_id, &skill_id)?;

                if actual_tree_sha256 != pinned_tree_sha256 {
                    return Err(DbError::Conflict {
                        code: "skill_tree_tampered",
                        message: format!(
                            "Skill {skill_id} tree sha256 mismatch: pinned {pinned_tree_sha256}, actual {actual_tree_sha256}"
                        ),
                    });
                }

                let catalog_manifest: Option<String> = tx
                    .query_row(
                        "SELECT manifest_json FROM bot_skill_catalog WHERE bot_id = ?1 AND skill_id = ?2 LIMIT 1",
                        params![resolved_bot_id, skill_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(ref raw_manifest) = catalog_manifest
                    && let Ok(Value::Array(entries)) = serde_json::from_str::<Value>(raw_manifest)
                    && !entries.is_empty()
                {
                    if entries.len() != files.len() {
                        return Err(DbError::Conflict {
                            code: "skill_manifest_mismatch",
                            message: format!(
                                "Skill {skill_id} file count {} does not match manifest {}",
                                files.len(),
                                entries.len()
                            ),
                        });
                    }
                    let actual_map: BTreeMap<&str, (&str, u64)> = files
                        .iter()
                        .map(|f| (f.rel_path.as_str(), (f.sha256.as_str(), f.bytes)))
                        .collect();
                    for item in &entries {
                        let rel = item.get("relPath").and_then(Value::as_str).unwrap_or("");
                        let exp_sha = item.get("sha256").and_then(Value::as_str).unwrap_or("");
                        let exp_bytes = item.get("bytes").and_then(Value::as_u64);
                        let Some(&(act_sha, act_bytes)) = actual_map.get(rel) else {
                            return Err(DbError::Conflict {
                                code: "skill_manifest_mismatch",
                                message: format!("Missing expected skill file: {rel}"),
                            });
                        };
                        if act_sha != exp_sha || exp_bytes.is_some_and(|b| b != act_bytes) {
                            return Err(DbError::Conflict {
                                code: "skill_tree_tampered",
                                message: format!("Manifest digest/size mismatch on {rel}"),
                            });
                        }
                    }
                }

                let mut kept_approval_id = None;
                if !script_files.is_empty() {
                    let scripts = SkillScripts {
                        bot_id: &resolved_bot_id,
                        run_id: requested_run_id.as_deref().unwrap_or(""),
                        skill_id: &skill_id,
                        tree_sha256: &pinned_tree_sha256,
                        policy_epoch: live_epoch,
                        files: &script_files,
                    };
                    let Some(kept) =
                        scripts.kept_approval_on_tx(tx, script_approval_id.as_deref())?
                    else {
                        return match script_approval_id {
                            Some(ref said) => Err(DbError::Conflict {
                                code: "script_approval_rejected",
                                message: format!(
                                    "Script approval {said} is not approved for this skill content and policy"
                                ),
                            }),
                            None => match requested_run_id.as_deref() {
                                Some(_) => Ok(SkillActivation::ApprovalRequired(
                                    scripts.request_approval_on_tx(tx, now)?,
                                )),
                                None => {
                                    if let Some(pending) = scripts.pending_approval_on_tx(tx, now)?
                                    {
                                        return Ok(SkillActivation::ApprovalRequired(pending));
                                    }
                                    let audit_run_id = insert_skill_activation_audit_run_on_tx(
                                        tx,
                                        &resolved_bot_id,
                                        live_epoch,
                                        now,
                                    )?;
                                    let audit_scripts = SkillScripts {
                                        run_id: &audit_run_id,
                                        ..scripts
                                    };
                                    Ok(SkillActivation::ApprovalRequired(
                                        audit_scripts.request_approval_on_tx(tx, now)?,
                                    ))
                                }
                            },
                        };
                    };
                    if catalog_manifest.is_some() {
                        for file in &script_files {
                            if file.rel_path.starts_with("scripts/") {
                                tx.execute(
                                    "INSERT INTO bot_skill_script_approvals \
                                     (bot_id, skill_id, rel_path, tree_sha256, script_sha256, approval_id, approved_by, approved_at) \
                                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'owner', ?7) \
                                     ON CONFLICT(bot_id, skill_id, rel_path) DO UPDATE SET \
                                     tree_sha256 = excluded.tree_sha256, script_sha256 = excluded.script_sha256, \
                                     approval_id = excluded.approval_id, approved_by = 'owner', approved_at = excluded.approved_at",
                                    params![
                                        resolved_bot_id,
                                        skill_id,
                                        file.rel_path,
                                        pinned_tree_sha256,
                                        file.sha256,
                                        kept.approval_id,
                                        kept.approved_at
                                    ],
                                )?;
                            }
                        }
                    }
                    kept_approval_id = Some(kept.approval_id);
                }

                let run_id = match requested_run_id {
                    Some(rid) => rid,
                    None => insert_skill_activation_audit_run_on_tx(
                        tx,
                        &resolved_bot_id,
                        live_epoch,
                        now,
                    )?,
                };

                let existing_act: Option<(i64, String, i64, i64)> = tx
                    .query_row(
                        "SELECT seq, tree_sha256, instructions_bytes, activated_at FROM bot_run_skill_activations \
                         WHERE run_id = ?1 AND bot_id = ?2 AND skill_id = ?3 LIMIT 1",
                        params![run_id, resolved_bot_id, skill_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()?;
                if let Some((seq, existing_tree, existing_bytes, activated_at)) = existing_act {
                    if existing_tree != pinned_tree_sha256 {
                        return Err(DbError::Conflict {
                            code: "skill_pin_conflict",
                            message: format!("Activated skill {skill_id} tree changed mid-run"),
                        });
                    }
                    return Ok(SkillActivation::Activated(json!({
                        "ok": true,
                        "alreadyActive": true,
                        "runId": run_id,
                        "botId": resolved_bot_id,
                        "skillId": skill_id,
                        "seq": seq,
                        "gitCommit": git_commit,
                        "treeSha256": pinned_tree_sha256,
                        "instructionsBytes": existing_bytes,
                        "activatedAt": activated_at,
                        "scriptsApproved": !script_files.is_empty(),
                        "scriptApprovalId": kept_approval_id,
                        "files": files
                    })));
                }

                let active_count: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM bot_run_skill_activations WHERE run_id = ?1 AND bot_id = ?2",
                    params![run_id, resolved_bot_id],
                    |r| r.get(0),
                )?;
                if active_count >= MAX_ACTIVE_SKILLS_PER_RUN as i64 {
                    return Err(DbError::Conflict {
                        code: "skill_max_active_exceeded",
                        message: format!("Run {run_id} reached max {MAX_ACTIVE_SKILLS_PER_RUN} active skills"),
                    });
                }

                let next_seq: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(seq), 0) + 1 FROM bot_run_skill_activations WHERE run_id = ?1 AND bot_id = ?2",
                    params![run_id, resolved_bot_id],
                    |r| r.get(0),
                )?;
                tx.execute(
                    "INSERT INTO bot_run_skill_activations \
                     (run_id, bot_id, seq, skill_id, tree_sha256, instructions_bytes, activated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        run_id,
                        resolved_bot_id,
                        next_seq,
                        skill_id,
                        pinned_tree_sha256,
                        instructions_bytes as i64,
                        now
                    ],
                )?;

                append_event_on_conn(
                    tx,
                    None,
                    "bot.skill.activated",
                    &json!({
                        "runId": run_id,
                        "botId": resolved_bot_id,
                        "skillId": skill_id,
                        "seq": next_seq,
                        "treeSha256": pinned_tree_sha256,
                        "scriptsApproved": !script_files.is_empty(),
                        "scriptApprovalId": kept_approval_id
                    }),
                )?;

                Ok(SkillActivation::Activated(json!({
                    "ok": true,
                    "alreadyActive": false,
                    "runId": run_id,
                    "botId": resolved_bot_id,
                    "skillId": skill_id,
                    "seq": next_seq,
                    "gitCommit": git_commit,
                    "treeSha256": pinned_tree_sha256,
                    "instructionsBytes": instructions_bytes,
                    "scriptsApproved": !script_files.is_empty(),
                    "scriptApprovalId": kept_approval_id,
                    "files": files
                })))
            })
        })
    }

    pub fn materialize_bot_home_views(
        &self,
        bot_id: &str,
        bots_root: &Path,
        session_dir: Option<&Path>,
        approved_skill_sources: &BTreeMap<String, PathBuf>,
        deduper: &mut dyn crate::BotMemoryDeduper,
    ) -> Result<Value, DbError> {
        let bot = self.get_bot(bot_id)?;
        let resolved_bot_id = validate_safe_id(
            bot.get("botId").and_then(Value::as_str).unwrap_or(bot_id),
            "invalid_bot_id",
            "botId",
        )?;
        let pinned_skills = self.list_bot_skills(&resolved_bot_id)?;
        let memory_pack = self.build_bot_memory_pack(&resolved_bot_id, None, None, deduper)?;

        let raw_soul: String =
            self.with_conn(|conn| {
                let flag_key = format!("bot_soul:{resolved_bot_id}");
                let stored: Option<String> = conn
                    .query_row(
                        "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                        [&flag_key],
                        |r| r.get(0),
                    )
                    .optional()?;
                Ok(stored
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    format!(
                        "# {}\n\n- botId: `{}`\n- role: `{}`\n- kind: `{}`\n- soulSha256: `{}`\n",
                        bot.get("displayName")
                            .and_then(Value::as_str)
                            .unwrap_or(&resolved_bot_id),
                        resolved_bot_id,
                        bot.get("role").and_then(Value::as_str).unwrap_or("assistant"),
                        bot.get("kind").and_then(Value::as_str).unwrap_or("specialist"),
                        bot.get("soulSha256").and_then(Value::as_str).unwrap_or("")
                    )
                }))
            })?;
        let redacted_soul = format!("{}\n", redact_for_projection(&raw_soul).trim_end());

        let raw_memory = memory_pack
            .get("renderedText")
            .and_then(Value::as_str)
            .unwrap_or("");
        let redacted_memory = if raw_memory.trim().is_empty() {
            "# Memory\n\n_No active memory notes selected for this turn._\n".to_string()
        } else {
            format!(
                "# Memory\n\n{}\n",
                redact_for_projection(raw_memory).trim_end()
            )
        };

        let mut pinned_map: BTreeMap<String, (String, String)> = BTreeMap::new();
        for skill in &pinned_skills {
            let sid = validate_safe_id(
                skill.get("skillId").and_then(Value::as_str).unwrap_or(""),
                "invalid_skill_id",
                "skillId",
            )?;
            let commit = skill
                .get("gitCommit")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let tree = skill
                .get("treeSha256")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            pinned_map.insert(sid, (commit, tree));
        }

        for extra_id in approved_skill_sources.keys() {
            let safe_extra = validate_safe_id(extra_id, "invalid_skill_id", "skillId")?;
            if !pinned_map.contains_key(&safe_extra) {
                return Err(DbError::Forbidden {
                    code: "unapproved_skill_source",
                    message: format!(
                        "Skill {safe_extra} is not authoritatively pinned in bot_skills for {resolved_bot_id}"
                    ),
                });
            }
        }

        let mut verified_sources: Vec<(String, String, String, PathBuf)> =
            Vec::with_capacity(pinned_map.len());
        for (sid, (commit, tree)) in &pinned_map {
            let Some(src_path) = approved_skill_sources.get(sid) else {
                return Err(DbError::NotFound {
                    code: "approved_skill_source_missing",
                    message: format!("Missing approved source directory for pinned skill {sid}"),
                });
            };
            let (actual_tree, files) = compute_skill_tree_sha256(src_path)?;
            if !files.iter().any(|f| f.rel_path == "SKILL.md") {
                return Err(DbError::InvalidInput {
                    code: "missing_skill_md",
                    message: format!("Skill {sid} is missing SKILL.md"),
                });
            }
            let _ = validate_skill_md_file(src_path)?;
            if &actual_tree != tree {
                return Err(DbError::Conflict {
                    code: "skill_tree_tampered",
                    message: format!(
                        "Skill {sid} source tree sha256 mismatch: pinned {tree}, actual {actual_tree}"
                    ),
                });
            }
            verified_sources.push((sid.clone(), commit.clone(), tree.clone(), src_path.clone()));
        }

        let canonical_bots_root = ensure_real_dir(bots_root)?;
        let bot_home = ensure_contained_subdir(&canonical_bots_root, &resolved_bot_id)?;
        let bot_skills_root = ensure_contained_subdir(&bot_home, "skills")?;

        let soul_path = write_text_file_atomic(&bot_home, "SOUL.md", &redacted_soul, false)?;
        let memory_path = write_text_file_atomic(&bot_home, "MEMORY.md", &redacted_memory, false)?;

        let pinned_ids: BTreeSet<String> = pinned_map.keys().cloned().collect();
        prune_unpinned_skill_dirs(&bot_skills_root, &pinned_ids)?;

        let mut installed_skills = Vec::with_capacity(verified_sources.len());
        for (sid, commit, tree, src_path) in &verified_sources {
            let (installed_dir, files) =
                install_verified_skill_atomic(&bot_skills_root, sid, src_path, tree)?;
            installed_skills.push(json!({
                "skillId": sid,
                "gitCommit": commit,
                "treeSha256": tree,
                "botSkillDir": installed_dir.display().to_string(),
                "fileCount": files.len(),
                "files": files
            }));
        }

        let session_projection = if let Some(sdir) = session_dir {
            let canonical_session = ensure_real_dir(sdir)?;
            let claude_root = ensure_contained_subdir(&canonical_session, ".claude")?;
            let claude_skills_root = ensure_contained_subdir(&claude_root, "skills")?;
            let agents_root = ensure_contained_subdir(&canonical_session, ".agents")?;
            let agents_skills_root = ensure_contained_subdir(&agents_root, "skills")?;

            prune_unpinned_skill_dirs(&claude_skills_root, &pinned_ids)?;
            prune_unpinned_skill_dirs(&agents_skills_root, &pinned_ids)?;

            let mut session_skills = Vec::with_capacity(verified_sources.len());
            for (sid, commit, tree, src_path) in &verified_sources {
                let (claude_dir, claude_files) =
                    install_verified_skill_atomic(&claude_skills_root, sid, src_path, tree)?;
                let (agents_dir, _) =
                    install_verified_skill_atomic(&agents_skills_root, sid, src_path, tree)?;
                session_skills.push(json!({
                    "skillId": sid,
                    "gitCommit": commit,
                    "treeSha256": tree,
                    "claudeSkillDir": claude_dir.display().to_string(),
                    "agentsSkillDir": agents_dir.display().to_string(),
                    "fileCount": claude_files.len()
                }));
            }

            let mut agents_md = String::new();
            agents_md.push_str(&redacted_soul);
            agents_md.push('\n');
            agents_md.push_str(&redacted_memory);
            agents_md.push_str("\n## Pinned Skills\n\n");
            if verified_sources.is_empty() {
                agents_md.push_str("_None_\n");
            } else {
                for (sid, commit, tree, _) in &verified_sources {
                    agents_md.push_str(&format!("- `{sid}` (commit `{commit}`, tree `{tree}`)\n"));
                }
            }
            let agents_md_path =
                write_text_file_atomic(&canonical_session, "AGENTS.md", &agents_md, false)?;
            let claude_md_path =
                write_text_file_atomic(&canonical_session, "CLAUDE.md", "@AGENTS.md\n", false)?;

            let bot_json_val = json!({
                "botId": resolved_bot_id,
                "slug": bot.get("slug").and_then(Value::as_str).unwrap_or(""),
                "displayName": bot.get("displayName").and_then(Value::as_str).unwrap_or(""),
                "kind": bot.get("kind").and_then(Value::as_str).unwrap_or(""),
                "role": bot.get("role").and_then(Value::as_str).unwrap_or(""),
                "policyEpoch": bot.get("policyEpoch").and_then(Value::as_i64).unwrap_or(1),
                "bindingGeneration": bot.get("bindingGeneration").and_then(Value::as_i64).unwrap_or(1),
                "memoryGeneration": bot.get("memoryGeneration").and_then(Value::as_i64).unwrap_or(1),
                "skills": verified_sources.iter().map(|(sid, commit, tree, _)| json!({
                    "skillId": sid,
                    "gitCommit": commit,
                    "treeSha256": tree
                })).collect::<Vec<_>>()
            });
            let bot_json_raw = serde_json::to_string_pretty(&bot_json_val)?;
            let bot_json_redacted = redact_text_secrets_untruncated_json(&bot_json_raw);
            let bot_json_path = write_text_file_atomic(
                &canonical_session,
                "bot.json",
                &format!("{bot_json_redacted}\n"),
                false,
            )?;

            json!({
                "sessionDir": canonical_session.display().to_string(),
                "agentsMdPath": agents_md_path.display().to_string(),
                "claudeMdPath": claude_md_path.display().to_string(),
                "botJsonPath": bot_json_path.display().to_string(),
                "claudeSkillsDir": claude_skills_root.display().to_string(),
                "agentsSkillsDir": agents_skills_root.display().to_string(),
                "skills": session_skills
            })
        } else {
            Value::Null
        };

        Ok(json!({
            "botId": resolved_bot_id,
            "botHome": bot_home.display().to_string(),
            "soulPath": soul_path.display().to_string(),
            "soulSha256": sha256_lower_hex(redacted_soul.as_bytes()),
            "memoryPath": memory_path.display().to_string(),
            "memorySha256": sha256_lower_hex(redacted_memory.as_bytes()),
            "memoryPackSha256": memory_pack.get("memoryPackSha256").cloned().unwrap_or(Value::Null),
            "skills": installed_skills,
            "sessionProjection": session_projection
        }))
    }
}
