use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::DbError;

pub const PROJECT_SLUG_LIMIT: usize = 40;
const LEGACY_SLUG_PREFIX: &str = "p--";

pub fn wire_slug(slug: &str) -> std::borrow::Cow<'_, str> {
    if !slug.is_empty()
        && slug.len() <= PROJECT_SLUG_LIMIT
        && !slug.starts_with('-')
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return slug.into();
    }
    let hash = format!("{:x}", Sha256::digest(slug.as_bytes()));
    format!(
        "{LEGACY_SLUG_PREFIX}{}",
        &hash[..PROJECT_SLUG_LIMIT - LEGACY_SLUG_PREFIX.len()]
    )
    .into()
}

fn serialize_project_slug<S: serde::Serializer>(
    slug: &str,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&wire_slug(slug))
}

fn serialize_factory_limits<S: serde::Serializer>(
    limits: &Option<Value>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match limits {
        Some(value) => {
            af_protocol::factory::filter_known_factory_limit_keys(value).serialize(serializer)
        }
        None => serializer.serialize_none(),
    }
}

impl ProjectRecord {
    pub fn matches_slug(&self, slug: &str) -> bool {
        self.slug == slug || (Self::is_slug_alias(slug) && wire_slug(&self.slug) == slug)
    }

    pub fn matches_normalized_target(&self, target: &str) -> bool {
        !target.is_empty()
            && (self.name.trim().to_lowercase() == target
                || self.slug.trim().to_lowercase() == target
                || self.matches_slug(target))
    }

    pub fn is_slug_alias(slug: &str) -> bool {
        slug.len() == PROJECT_SLUG_LIMIT
            && slug.strip_prefix(LEGACY_SLUG_PREFIX).is_some_and(|hash| {
                hash.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
    }
}

fn deserialize_bool_or_null<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<bool>::deserialize(deserializer)?.unwrap_or(false))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectExecution {
    pub backend: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ProjectMode {
    Coding,
    #[default]
    General,
    Mixed,
}

impl ProjectMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Coding => "coding",
            Self::General => "general",
            Self::Mixed => "mixed",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "coding" => Some(Self::Coding),
            "general" => Some(Self::General),
            "mixed" => Some(Self::Mixed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ParsedProjectModePatch {
    pub project_mode: Option<ProjectMode>,
    pub code_scope_globs: Option<Option<Vec<String>>>,
}

impl ParsedProjectModePatch {
    pub fn is_empty(&self) -> bool {
        self.project_mode.is_none() && self.code_scope_globs.is_none()
    }
}

pub const MAX_CODE_SCOPE_GLOBS: usize = 64;
pub const MAX_CODE_SCOPE_GLOB_LEN: usize = 256;

fn invalid_project_mode_err(message: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code: "invalid_request",
        message: message.into(),
    }
}

pub fn normalize_code_scope_glob(raw: &str) -> Result<String, DbError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(invalid_project_mode_err(
            "codeScopeGlobs entries must be non-empty relative glob strings",
        ));
    }
    if trimmed.len() > MAX_CODE_SCOPE_GLOB_LEN {
        return Err(invalid_project_mode_err(format!(
            "codeScopeGlobs entries must be at most {MAX_CODE_SCOPE_GLOB_LEN} bytes"
        )));
    }
    if trimmed.chars().any(|c| c.is_control() || c == '\0') {
        return Err(invalid_project_mode_err(
            "codeScopeGlobs entries must not contain control characters",
        ));
    }
    if trimmed.contains(['[', ']']) {
        return Err(invalid_project_mode_err(
            "codeScopeGlobs entries must not contain unsupported '[' or ']' character classes",
        ));
    }
    let slash_norm = trimmed.replace('\\', "/");
    if slash_norm.starts_with('/') {
        return Err(invalid_project_mode_err(
            "codeScopeGlobs entries must be relative paths",
        ));
    }
    if slash_norm.len() >= 2
        && slash_norm.as_bytes()[0].is_ascii_alphabetic()
        && slash_norm.as_bytes()[1] == b':'
    {
        return Err(invalid_project_mode_err(
            "codeScopeGlobs entries must be relative paths",
        ));
    }
    let mut parts = Vec::new();
    for seg in slash_norm.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(invalid_project_mode_err(
                "codeScopeGlobs entries must not contain '..' traversal segments",
            ));
        }
        if seg == "**" && parts.last().is_some_and(|last| last == "**") {
            continue;
        }
        parts.push(seg.to_string());
    }
    if parts.is_empty() {
        return Err(invalid_project_mode_err(
            "codeScopeGlobs entries must not be empty or '.'",
        ));
    }
    Ok(parts.join("/"))
}

fn has_glob_meta(segment: &str) -> bool {
    segment.contains(['*', '?'])
}

fn check_glob_prefix_inside_root(project_root: &Path, normalized: &str) -> Result<(), DbError> {
    let canonical_root = std::fs::canonicalize(project_root).map_err(|_| {
        invalid_project_mode_err("Project root directory could not be resolved for codeScopeGlobs")
    })?;
    let mut current = project_root.to_path_buf();
    for seg in normalized.split('/') {
        if has_glob_meta(seg) {
            break;
        }
        current.push(seg);
        if std::fs::symlink_metadata(&current).is_err() {
            break;
        }
        let resolved = std::fs::canonicalize(&current).map_err(|_| {
            invalid_project_mode_err(format!(
                "codeScopeGlobs entry '{normalized}' contains an unreadable or escaping symlink"
            ))
        })?;
        if !resolved.starts_with(&canonical_root) {
            return Err(invalid_project_mode_err(format!(
                "codeScopeGlobs entry '{normalized}' escapes the project root via symlink"
            )));
        }
    }
    Ok(())
}

pub fn validate_code_scope_globs(
    raw_globs: &[String],
    project_root: Option<&Path>,
) -> Result<Vec<String>, DbError> {
    if raw_globs.is_empty() {
        return Err(invalid_project_mode_err(
            "projectMode 'mixed' requires a non-empty codeScopeGlobs array",
        ));
    }
    if raw_globs.len() > MAX_CODE_SCOPE_GLOBS {
        return Err(invalid_project_mode_err(format!(
            "codeScopeGlobs must contain at most {MAX_CODE_SCOPE_GLOBS} entries"
        )));
    }
    let mut out = Vec::with_capacity(raw_globs.len());
    for raw in raw_globs {
        let norm = normalize_code_scope_glob(raw)?;
        if let Some(root) = project_root {
            check_glob_prefix_inside_root(root, &norm)?;
        }
        if !out.contains(&norm) {
            out.push(norm);
        }
    }
    Ok(out)
}

pub fn parse_project_mode_patch(obj: &Value) -> Result<ParsedProjectModePatch, DbError> {
    let project_mode = match obj.get("projectMode") {
        None => None,
        Some(Value::String(raw)) => {
            let mode = ProjectMode::parse(raw).ok_or_else(|| {
                invalid_project_mode_err(
                    "Field 'projectMode' must be 'coding', 'general', or 'mixed'",
                )
            })?;
            Some(mode)
        }
        Some(_) => {
            return Err(invalid_project_mode_err(
                "Field 'projectMode' must be 'coding', 'general', or 'mixed'",
            ));
        }
    };
    let code_scope_globs = match obj.get("codeScopeGlobs") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::Array(items)) => {
            let mut raw_list = Vec::with_capacity(items.len());
            for item in items {
                let s = item.as_str().ok_or_else(|| {
                    invalid_project_mode_err("codeScopeGlobs entries must be strings")
                })?;
                raw_list.push(s.to_string());
            }
            Some(Some(raw_list))
        }
        Some(_) => {
            return Err(invalid_project_mode_err(
                "Field 'codeScopeGlobs' must be a string array or null",
            ));
        }
    };
    Ok(ParsedProjectModePatch {
        project_mode,
        code_scope_globs,
    })
}

pub fn resolve_project_mode_value(
    current_mode: ProjectMode,
    current_globs: Option<&[String]>,
    patch: &ParsedProjectModePatch,
    project_root: Option<&Path>,
) -> Result<(ProjectMode, Option<Vec<String>>), DbError> {
    let next_mode = patch.project_mode.unwrap_or(current_mode);
    match next_mode {
        ProjectMode::Mixed => {
            let raw_globs = match &patch.code_scope_globs {
                Some(Some(list)) => list.as_slice(),
                Some(None) => {
                    return Err(invalid_project_mode_err(
                        "projectMode 'mixed' requires a non-empty codeScopeGlobs array",
                    ));
                }
                None => current_globs.ok_or_else(|| {
                    invalid_project_mode_err(
                        "projectMode 'mixed' requires a non-empty codeScopeGlobs array",
                    )
                })?,
            };
            let validated = validate_code_scope_globs(raw_globs, project_root)?;
            Ok((ProjectMode::Mixed, Some(validated)))
        }
        ProjectMode::Coding | ProjectMode::General => {
            if matches!(&patch.code_scope_globs, Some(Some(_))) {
                return Err(invalid_project_mode_err(
                    "codeScopeGlobs must be omitted or null unless projectMode is 'mixed'",
                ));
            }
            Ok((next_mode, None))
        }
    }
}

pub fn validate_normalized_relative_path(rel_path: &str) -> Result<(), DbError> {
    if rel_path.is_empty()
        || rel_path.starts_with('/')
        || rel_path.ends_with('/')
        || rel_path.contains('\\')
        || rel_path.chars().any(|c| c.is_control() || c == '\0')
    {
        return Err(invalid_project_mode_err("Invalid relative target path"));
    }
    if rel_path.len() >= 2
        && rel_path.as_bytes()[0].is_ascii_alphabetic()
        && rel_path.as_bytes()[1] == b':'
    {
        return Err(invalid_project_mode_err(
            "Target path must be relative to the project root",
        ));
    }
    for seg in rel_path.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(DbError::Forbidden {
                code: "path_escape",
                message: "Target path escapes the project root".to_string(),
            });
        }
    }
    Ok(())
}

pub fn resolve_real_project_relative_path(
    project_root: &Path,
    target: &str,
) -> Result<(PathBuf, String), DbError> {
    let trimmed = target.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c == '\0') {
        return Err(invalid_project_mode_err("Invalid target path"));
    }
    let target_path = Path::new(trimmed);
    if target_path.is_absolute() {
        return Err(invalid_project_mode_err(
            "Target path must be relative to the project root",
        ));
    }
    let slash_norm = trimmed.replace('\\', "/");
    if slash_norm.len() >= 2
        && slash_norm.as_bytes()[0].is_ascii_alphabetic()
        && slash_norm.as_bytes()[1] == b':'
    {
        return Err(invalid_project_mode_err(
            "Target path must be relative to the project root",
        ));
    }
    let canonical_root = std::fs::canonicalize(project_root).map_err(|_| DbError::NotFound {
        code: "project_path_unavailable",
        message: "Project root directory is unavailable".to_string(),
    })?;
    let mut candidate = canonical_root.clone();
    for component in Path::new(&slash_norm).components() {
        match component {
            Component::Normal(seg) => candidate.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(DbError::Forbidden {
                    code: "path_escape",
                    message: "Target path escapes the project root".to_string(),
                });
            }
        }
    }
    let resolved = if std::fs::symlink_metadata(&candidate).is_ok() {
        std::fs::canonicalize(&candidate).map_err(|_| DbError::Forbidden {
            code: "path_escape",
            message: "Target path could not be resolved safely".to_string(),
        })?
    } else {
        let mut ancestor = candidate.as_path();
        let mut tail = Vec::new();
        while !ancestor.exists() && std::fs::symlink_metadata(ancestor).is_err() {
            if let Some(name) = ancestor.file_name() {
                tail.push(name.to_os_string());
            } else {
                break;
            }
            let Some(parent) = ancestor.parent() else {
                break;
            };
            ancestor = parent;
        }
        let mut resolved = std::fs::canonicalize(ancestor).map_err(|_| DbError::Forbidden {
            code: "path_escape",
            message: "Target path ancestor could not be resolved safely".to_string(),
        })?;
        for seg in tail.into_iter().rev() {
            resolved.push(seg);
        }
        resolved
    };
    if !resolved.starts_with(&canonical_root) {
        return Err(DbError::Forbidden {
            code: "path_escape",
            message: "Target path escapes the project root".to_string(),
        });
    }
    let rel = resolved
        .strip_prefix(&canonical_root)
        .map_err(|_| DbError::Forbidden {
            code: "path_escape",
            message: "Target path escapes the project root".to_string(),
        })?;
    let mut rel_parts = Vec::new();
    for component in rel.components() {
        match component {
            Component::Normal(s) => {
                let text = s.to_str().ok_or_else(|| DbError::Forbidden {
                    code: "path_escape",
                    message: "Target path contains non-UTF-8 segments".to_string(),
                })?;
                rel_parts.push(text);
            }
            _ => {
                return Err(DbError::Forbidden {
                    code: "path_escape",
                    message: "Target path contains invalid segments".to_string(),
                });
            }
        }
    }
    let rel_str = rel_parts.join("/");
    if rel_str.is_empty() {
        return Err(invalid_project_mode_err(
            "Target path must point to a file inside the project root",
        ));
    }
    Ok((resolved, rel_str))
}

fn match_segment(pattern: &[char], text: &[char]) -> bool {
    let mut pi = 0usize;
    let mut ti = 0usize;
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;
    while ti < text.len() {
        if pi < pattern.len() && (pattern[pi] == '?' || pattern[pi] == text[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pattern.len() && pattern[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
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

pub fn glob_matches_relative_path(pattern: &str, rel_path: &str) -> bool {
    let pat_segs: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let path_segs: Vec<&str> = rel_path.split('/').filter(|s| !s.is_empty()).collect();
    let m = pat_segs.len();
    let n = path_segs.len();
    let mut dp = vec![vec![false; n + 1]; m + 1];
    dp[m][n] = true;
    for i in (0..m).rev() {
        if pat_segs[i] == "**" {
            dp[i][n] = dp[i + 1][n];
        }
        let pat_chars: Option<Vec<char>> = if pat_segs[i] == "**" {
            None
        } else {
            Some(pat_segs[i].chars().collect())
        };
        for j in (0..n).rev() {
            dp[i][j] = match pat_chars.as_deref() {
                None => dp[i + 1][j] || dp[i][j + 1],
                Some(pc) => {
                    let tc: Vec<char> = path_segs[j].chars().collect();
                    match_segment(pc, &tc) && dp[i + 1][j + 1]
                }
            };
        }
    }
    dp[0][0]
}

pub fn path_matches_any_code_scope_glob(rel_path: &str, globs: &[String]) -> bool {
    globs
        .iter()
        .any(|glob| glob_matches_relative_path(glob, rel_path))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRecord {
    pub id: String,
    pub kind: String,
    pub name: String,
    #[serde(serialize_with = "serialize_project_slug")]
    pub slug: String,
    pub path: String,
    pub is_git_repo: bool,
    pub project_mode: ProjectMode,
    pub code_scope_globs: Option<Vec<String>>,
    pub default_branch: Option<String>,
    pub default_provider: Option<String>,
    pub default_model: Option<String>,
    pub default_effort: Option<String>,
    #[serde(default)]
    pub default_accounts: BTreeMap<String, String>,
    pub autonomy: Option<String>,
    pub autonomy_mode: String,
    pub vision_path: String,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "serialize_factory_limits"
    )]
    pub factory_limits: Option<Value>,
    pub kill_switch: bool,
    pub timezone: Option<String>,
    pub agent_ci_env: bool,
    #[serde(default, deserialize_with = "deserialize_bool_or_null")]
    pub no_comment_policy: bool,
    pub execution: ProjectExecution,
    pub pinned: bool,
    pub sort_order: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub github: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_warning: Option<Value>,
    pub created_at: String,
    pub updated_at: String,
    pub archived_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionWireRole {
    Orchestrator,
    Pm,
    Agent,
    Worker,
}

impl SessionWireRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Orchestrator => "orchestrator",
            Self::Pm => "pm",
            Self::Agent => "agent",
            Self::Worker => "worker",
        }
    }
}

pub fn classify_session_wire_role(role: &str) -> Option<SessionWireRole> {
    match role.trim() {
        "orchestrator" => Some(SessionWireRole::Orchestrator),
        "pm" => Some(SessionWireRole::Pm),
        "agent" => Some(SessionWireRole::Agent),
        "worker" => Some(SessionWireRole::Worker),
        _ => None,
    }
}

pub fn session_wire_role(role: &str) -> Option<&'static str> {
    classify_session_wire_role(role).map(SessionWireRole::as_str)
}

pub fn validate_session_role(role: &str) -> Result<SessionWireRole, crate::DbError> {
    classify_session_wire_role(role).ok_or_else(|| crate::DbError::InvalidInput {
        code: "invalid_session_role",
        message: "Unsupported session role".to_string(),
    })
}

pub fn serialize_session_record_value(session: &SessionRecord) -> Result<Value, crate::DbError> {
    validate_session_role(&session.role)?;
    serde_json::to_value(session).map_err(|e| crate::DbError::InvalidInput {
        code: "invalid_session_role",
        message: e.to_string(),
    })
}

pub fn normalize_session_event_payload(event_type: &str, payload: &mut Value) -> bool {
    let is_session_lifecycle = matches!(
        event_type,
        "session.created" | "session.updated" | "session.archived"
    );
    let Some(session_obj) = payload.get_mut("session").and_then(Value::as_object_mut) else {
        return !is_session_lifecycle || payload.get("session").is_none();
    };
    let Some(raw_role) = session_obj.get("role").and_then(Value::as_str) else {
        return false;
    };
    let Some(wire_role) = session_wire_role(raw_role) else {
        return false;
    };
    session_obj.insert("role".to_string(), Value::String(wire_role.to_string()));
    true
}

fn serialize_shown_checks<S: serde::Serializer>(
    checks: &Option<Value>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    checks
        .as_ref()
        .filter(|checks| {
            checks["commands"]
                .as_array()
                .is_some_and(|commands| !commands.is_empty())
        })
        .serialize(serializer)
}

fn serialize_session_role<S: serde::Serializer>(
    role: &str,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match session_wire_role(role) {
        Some(wire) => serializer.serialize_str(wire),
        None => Err(serde::ser::Error::custom("Unsupported session role")),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRecord {
    pub id: String,
    pub project_id: Option<String>,
    #[serde(serialize_with = "serialize_session_role")]
    pub role: String,
    pub parent_session_id: Option<String>,
    pub started_by: Value,
    pub purpose: String,
    pub work_key: String,
    pub scope: Value,
    pub progress: Option<Value>,
    pub title: Option<String>,
    pub provider: String,
    pub account_id: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    #[serde(default)]
    pub service_tier: Option<String>,
    pub autonomy: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_autonomy: Option<String>,
    pub plan_mode: bool,
    #[serde(serialize_with = "serialize_shown_checks")]
    pub checks: Option<Value>,
    pub status: String,
    pub cwd: String,
    pub worktree_path: Option<String>,
    pub branch: Option<String>,
    pub base_branch: Option<String>,
    pub issue: Option<Value>,
    pub pr: Option<Value>,
    pub resume_token: Option<String>,
    pub runner_id: Option<String>,
    pub automation_run_id: Option<String>,
    pub root_thread_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub ended_at: Option<String>,
    pub archived_at: Option<String>,
    #[serde(default)]
    pub pinned_at: Option<String>,
    pub worktree_removed_at: Option<String>,
    pub forked_from: Option<Value>,
    pub af_run: Option<String>,
    pub af_task: Option<String>,
    pub af_attempt: Option<i64>,
    pub result: Option<Value>,
    pub start_error: Option<Value>,
    pub mcp_servers: Option<Value>,
    #[serde(rename = "af_run", skip_serializing_if = "Option::is_none")]
    pub af_run_compat: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub af_scope: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_mode: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lens: Option<Value>,
    #[serde(default, skip_serializing)]
    pub start_meta: Option<Value>,
}

pub const AF_SESSION_ID_PREFIX: &str = "af:";

pub fn is_read_only_chat(forked_from: Option<&Value>) -> bool {
    matches!(
        forked_from
            .and_then(|origin| origin.get("kind"))
            .and_then(Value::as_str),
        Some("review" | "side_chat")
    )
}

impl SessionRecord {
    pub fn wire_role(&self) -> Option<SessionWireRole> {
        classify_session_wire_role(&self.role)
    }

    pub fn validate_wire_role(&self) -> Result<SessionWireRole, crate::DbError> {
        validate_session_role(&self.role)
    }

    pub fn is_af_bound(&self) -> bool {
        self.af_run.as_deref().is_some_and(|v| !v.trim().is_empty())
            || self.id.starts_with(AF_SESSION_ID_PREFIX)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadRecord {
    pub session_id: String,
    pub id: String,
    pub parent_thread_id: Option<String>,
    pub parent_item_id: Option<String>,
    pub title: Option<String>,
    pub agent_type: Option<String>,
    pub created_at: String,
}

fn serialize_turn_kind<S: serde::Serializer>(
    kind: &Option<String>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match kind.as_deref() {
        Some("pm_team_command") => serializer.serialize_str("messages"),
        _ => kind.serialize(serializer),
    }
}

pub const TURN_STOP_REASON_USER_STOP: &str = "user_stop";
pub const TURN_STOP_REASON_SERVER_RESTART: &str = "server_restart";
pub const TURN_STOP_REASON_POLICY_STOP: &str = "policy_stop";
pub const TURN_STOP_REASON_SYSTEM_INTERRUPTED: &str = "system_interrupted";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnRecord {
    pub session_id: String,
    pub id: String,
    pub thread_id: String,
    pub status: String,
    pub started_at: String,
    pub completed_at: Option<String>,
    pub error: Option<Value>,
    pub fork_point: Option<String>,
    #[serde(serialize_with = "serialize_turn_kind")]
    pub kind: Option<String>,
    #[serde(default)]
    pub stop_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemRecord {
    pub session_id: String,
    pub thread_id: String,
    pub turn_id: String,
    pub position: i64,
    pub item: Value,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptPage {
    pub threads: Vec<ThreadRecord>,
    pub turns: Vec<TurnRecord>,
    pub items: Vec<ItemRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionDetail {
    pub session: SessionRecord,
    pub threads: Vec<ThreadRecord>,
    pub turns: Vec<TurnRecord>,
    pub items: Vec<ItemRecord>,
    pub queued_messages: Vec<QueuedMessageRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSnapshotResponse {
    pub seq: i64,
    pub session: SessionRecord,
    #[serde(default)]
    pub project_archived: bool,
    pub threads: Vec<ThreadRecord>,
    pub turns: Vec<TurnRecord>,
    pub items: Vec<ItemRecord>,
    #[serde(default)]
    pub work_items: Vec<crate::work_item_record::SessionWorkItemRecord>,
    #[serde(default)]
    pub active_todo_plan: Option<af_protocol::session_todos::ActiveTodoPlanSnapshot>,
    pub earlier_turns: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_more_turns: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focused: Option<TranscriptPage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadItemsPage {
    pub items: Vec<ItemRecord>,
    pub total: i64,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchivedSessionsPage {
    pub sessions: Vec<SessionRecord>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumableSessionItem {
    pub id: String,
    pub project_id: Option<String>,
    pub title: Option<String>,
    #[serde(serialize_with = "serialize_session_role")]
    pub role: String,
    pub status: String,
    pub provider: String,
    pub account_id: Option<String>,
    pub updated_at: String,
    pub reason: String,
}

impl ResumableSessionItem {
    pub fn validate_wire_role(&self) -> Result<SessionWireRole, crate::DbError> {
        validate_session_role(&self.role)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedMessageRecord {
    pub id: String,
    pub session_id: String,
    pub input: Value,
    pub sender: Option<String>,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_reason: Option<String>,
    #[serde(default, skip)]
    pub device_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxItemRecord {
    pub id: String,
    pub kind: String,
    pub status: String,
    pub priority: String,
    pub notify: String,
    pub title: String,
    pub body: Option<String>,
    pub project_id: Option<String>,
    pub session_id: Option<String>,
    pub thread_id: Option<String>,
    pub item_id: Option<String>,
    pub request_id: Option<String>,
    pub issue: Option<Value>,
    pub pr: Option<Value>,
    pub automation_run_id: Option<String>,
    pub attempts: i64,
    pub created_at: String,
    pub updated_at: String,
    pub resolved_at: Option<String>,
    pub resolution: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub questions: Option<Vec<Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxCounts {
    pub open: i64,
    pub needs_you: i64,
    pub total: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationRecord {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub enabled: bool,
    pub source: String,
    pub template_id: Option<String>,
    pub trigger: Value,
    pub action: Value,
    pub target: Value,
    pub guards: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approved_autonomy: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationRunRecord {
    pub id: String,
    pub automation_id: String,
    pub project_id: Option<String>,
    pub status: String,
    pub triggered_by: String,
    pub started_by: Value,
    pub purpose: String,
    pub work_key: String,
    pub scope: Value,
    pub progress: Option<Value>,
    pub skip_reason: Option<String>,
    pub session_id: Option<String>,
    pub issue_number: Option<i64>,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub error: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactRecord {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub media_type: String,
    pub path: String,
    pub size_bytes: i64,
    pub sha256: Option<String>,
    pub project_id: Option<String>,
    pub session_id: Option<String>,
    pub thread_id: Option<String>,
    pub item_id: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunnerRecord {
    pub id: String,
    pub backend: String,
    #[serde(rename = "home")]
    pub is_home: bool,
    pub runner_id: Option<String>,
    pub sandbox_ref: Option<String>,
    pub project_id: Option<String>,
    pub session_id: Option<String>,
    pub state: String,
    pub version: Option<String>,
    pub image_version: Option<String>,
    pub created_at: String,
    pub last_seen_at: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivitySummary {
    pub active: i64,
    pub running: i64,
    pub waiting: i64,
    pub inbox: i64,
}

#[derive(Default)]
pub struct TranscriptSearchScope<'a> {
    pub project_id: Option<&'a str>,
    pub session_id: Option<&'a str>,
    pub role: Option<&'a str>,
    pub exclude_archived: bool,
    pub restricted_scope: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptSearchHit {
    pub session_id: String,
    pub thread_id: String,
    pub item_id: String,
    pub anchor_item_id: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_kind: Option<String>,
    pub snippet: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptSearchResponse {
    pub query: String,
    pub hits: Vec<TranscriptSearchHit>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenCountsSummary {
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub reasoning_tokens: i64,
    #[serde(default)]
    pub display_output_tokens: i64,
    pub total_tokens: i64,
    #[serde(default)]
    pub unknown_token_turns: i64,
    pub cost_usd: f64,
    #[serde(default)]
    pub resolved_cost_usd: Option<f64>,
    #[serde(default)]
    pub cost_status: String,
    #[serde(default)]
    pub usage_status: String,
    #[serde(default)]
    pub estimated_cost_usd: f64,
    #[serde(default)]
    pub unpriced_turns: i64,
    pub turns: i64,
    #[serde(default)]
    pub sessions: i64,
    #[serde(default)]
    pub cache_hit_rate: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageBucket {
    pub key: String,
    pub label: String,
    pub totals: TokenCountsSummary,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageAccountBucket {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
    pub provider: String,
    pub account_id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_source: Option<String>,
    pub totals: TokenCountsSummary,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageDailyAccountRow {
    pub date: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
    pub provider: String,
    pub account_id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_source: Option<String>,
    pub totals: TokenCountsSummary,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageQueryEcho {
    pub from: String,
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSeriesRecord {
    pub key: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_source: Option<String>,
    pub cost_usd: f64,
    #[serde(default)]
    pub resolved_cost_usd: Option<f64>,
    #[serde(default)]
    pub cost_status: String,
    pub estimated_cost_usd: f64,
    #[serde(default)]
    pub unpriced_turns: i64,
    pub tokens: i64,
    #[serde(default)]
    pub unknown_token_turns: i64,
    pub turns: i64,
    pub sessions: i64,
    pub daily_cost_usd: Vec<f64>,
    #[serde(default)]
    pub daily_resolved_cost_usd: Vec<Option<f64>>,
    pub daily_tokens: Vec<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSessionRowRecord {
    pub session_id: String,
    pub title: String,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    pub model: String,
    pub role: String,
    pub source: String,
    pub cost_usd: f64,
    #[serde(default)]
    pub resolved_cost_usd: Option<f64>,
    #[serde(default)]
    pub cost_status: String,
    #[serde(default)]
    pub unpriced_turns: i64,
    pub estimated: bool,
    pub tokens: i64,
    #[serde(default)]
    pub unknown_token_turns: i64,
    pub turns: i64,
    pub last_at: String,
    pub pr: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationSpendRecord {
    pub automation_id: String,
    pub name: String,
    pub cost_usd: f64,
    #[serde(default)]
    pub resolved_cost_usd: Option<f64>,
    #[serde(default)]
    pub cost_status: String,
    #[serde(default)]
    pub unpriced_turns: i64,
    pub sessions: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageAutomationsSummary {
    pub manual_cost_usd: f64,
    #[serde(default)]
    pub manual_resolved_cost_usd: Option<f64>,
    #[serde(default)]
    pub manual_unpriced_turns: i64,
    pub automation_cost_usd: f64,
    #[serde(default)]
    pub automation_resolved_cost_usd: Option<f64>,
    #[serde(default)]
    pub automation_unpriced_turns: i64,
    pub factory_cost_usd: f64,
    #[serde(default)]
    pub factory_resolved_cost_usd: Option<f64>,
    #[serde(default)]
    pub factory_unpriced_turns: i64,
    pub by_automation: Vec<AutomationSpendRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageAveragesSummary {
    pub per_session_usd: Option<f64>,
    pub per_merged_pr_usd: Option<f64>,
    pub merged_prs: i64,
    #[serde(default)]
    pub unpriced_turns: i64,
    #[serde(default)]
    pub cost_status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageReportResponse {
    pub from: String,
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
    pub query: UsageQueryEcho,
    pub timezone: String,
    pub days: Vec<String>,
    pub totals: TokenCountsSummary,
    pub previous_totals: TokenCountsSummary,
    pub series: BTreeMap<String, Vec<UsageSeriesRecord>>,
    #[serde(default)]
    pub account_series: Vec<UsageSeriesRecord>,
    pub top_sessions: Vec<UsageSessionRowRecord>,
    pub automations: UsageAutomationsSummary,
    pub averages: UsageAveragesSummary,
    pub billing: BTreeMap<String, String>,
    pub by_day: Vec<UsageBucket>,
    pub by_provider: Vec<UsageBucket>,
    #[serde(default)]
    pub by_account: Vec<UsageAccountBucket>,
    #[serde(default)]
    pub daily_by_account: Vec<UsageDailyAccountRow>,
    pub by_model: Vec<UsageBucket>,
    pub by_project: Vec<UsageBucket>,
    pub by_initiator_kind: Vec<UsageBucket>,
}

pub use af_protocol::{
    AfRunUsageBreakdown, AfRunUsageRow, AfRunUsageSummary, AfTaskUsageRow,
    SessionCompactionPolicySummary, SessionContextUsageSummary,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSessionSummary {
    pub session_id: String,
    pub totals: TokenCountsSummary,
    pub turns: i64,
    pub usage_complete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_turn_context_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_usage: Option<SessionContextUsageSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_checks: Option<SessionCheckUsageSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCheckUsageSummary {
    pub turns: i64,
    pub unknown_turns: i64,
    pub usage_status: String,
    pub totals: Option<TokenCountsSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageProjectSummary {
    pub project_id: String,
    pub totals: TokenCountsSummary,
    pub turns: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RateLimitWindowRecord {
    pub account_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_label: Option<String>,
    pub provider: String,
    pub window_id: String,
    pub label: String,
    pub status: String,
    pub used_percent: Option<f64>,
    pub used_percent_at: Option<String>,
    pub resets_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_minutes: Option<i64>,
    pub observed_at: String,
    pub stale: bool,
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RateLimitsResponse {
    pub windows: Vec<RateLimitWindowRecord>,
    pub warn_percent: i64,
    pub billing: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageBudgetsResponse {
    pub budgets: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSettingsResponse {
    pub settings: Value,
    pub bundled_prices: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventRecord {
    pub seq: i64,
    pub session_id: Option<String>,
    #[serde(rename = "type")]
    pub event_type: String,
    pub payload: Value,
    pub ts: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SessionLatestUsage {
    pub last_context_tokens: i64,
    pub peak_context_tokens: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_alias_requires_exactly_37_lowercase_hex_digits() {
        let prefix = format!("p--{}", "a".repeat(36));
        assert!(ProjectRecord::is_slug_alias(&format!("{prefix}0")));
        assert!(ProjectRecord::is_slug_alias(&format!("{prefix}f")));
        for suffix in ["", "00", "F", "g", "-"] {
            assert!(!ProjectRecord::is_slug_alias(&format!("{prefix}{suffix}")));
        }
    }

    fn stub_session(id: &str, af_run: Option<&str>, af_run_compat: Option<&str>) -> SessionRecord {
        SessionRecord {
            id: id.to_string(),
            project_id: None,
            role: "worker".to_string(),
            parent_session_id: None,
            started_by: Value::Null,
            purpose: String::new(),
            work_key: String::new(),
            scope: Value::Null,
            progress: None,
            title: None,
            provider: "claude".to_string(),
            account_id: None,
            model: None,
            effort: None,
            service_tier: None,
            autonomy: "auto".to_string(),
            effective_autonomy: None,
            plan_mode: false,
            checks: None,
            status: "idle".to_string(),
            cwd: "/tmp".to_string(),
            worktree_path: None,
            branch: None,
            base_branch: None,
            issue: None,
            pr: None,
            resume_token: None,
            runner_id: None,
            automation_run_id: None,
            root_thread_id: None,
            created_at: "2026-01-01T00:00:00Z".to_string(),
            updated_at: "2026-01-01T00:00:00Z".to_string(),
            ended_at: None,
            archived_at: None,
            pinned_at: None,
            worktree_removed_at: None,
            forked_from: None,
            af_run: af_run.map(ToString::to_string),
            af_task: None,
            af_attempt: None,
            result: None,
            start_error: None,
            mcp_servers: None,
            af_run_compat: af_run_compat.map(ToString::to_string),
            af_scope: None,
            session_mode: None,
            lens: None,
            start_meta: None,
        }
    }

    #[test]
    fn is_af_bound_uses_only_trusted_column_or_af_id_prefix() {
        assert!(stub_session("s1", Some("run-123"), None).is_af_bound());
        assert!(stub_session("af:proj:card:kind", None, None).is_af_bound());
        assert!(!stub_session("s2", None, Some("spoofed")).is_af_bound());
        assert!(!stub_session("s3", Some(""), Some("spoofed")).is_af_bound());
        assert!(!stub_session("s4", Some("   "), Some("spoofed")).is_af_bound());
        assert!(!stub_session("s5", None, None).is_af_bound());
    }
}
