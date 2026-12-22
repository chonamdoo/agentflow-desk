use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use af_desk_db::{DeskDb, ProjectionReader};
use serde_json::Value;
#[cfg(any(test, feature = "test-support"))]
use serde_json::json;
use thiserror::Error;
use tokio::process::Command;

/// Environment variable pointing to the publish-only Git credential file.
pub const CODEDEN_GIT_CREDENTIAL_FILE_ENV: &str = "CODEDEN_GIT_CREDENTIAL_FILE";

/// Environment variable specifying the data volume root forbidden for publish credentials.
pub const AFDESK_DATA_VOLUME_ROOT_ENV: &str = "AFDESK_DATA_VOLUME_ROOT";

/// Default data volume root forbidden for publish credentials.
pub const DEFAULT_DATA_VOLUME_ROOT: &str = "/data";

/// Default Git credential scope when none is explicitly configured.
pub const DEFAULT_PUBLISH_GIT_SCOPE: &str = "https://github.com";

/// Default Git username paired with the publish token.
pub const DEFAULT_PUBLISH_GIT_USERNAME: &str = "x-access-token";

/// Child-only environment variable carrying the Git username for the inline credential helper.
pub const PUBLISH_GIT_USERNAME_ENV: &str = "AF_PUBLISH_GIT_USERNAME";

/// Child-only environment variable carrying the Git password for the inline credential helper.
pub const PUBLISH_GIT_PASSWORD_ENV: &str = "AF_PUBLISH_GIT_PASSWORD";

/// Replacement marker used when redacting the loaded publish credential from output or logs.
pub const PUBLISH_CREDENTIAL_REDACTION: &str = "[REDACTED]";

const INLINE_CREDENTIAL_HELPER: &str = r#"!f() { test "$1" = get || exit 0; printf 'username=%s\npassword=%s\n' "$AF_PUBLISH_GIT_USERNAME" "$AF_PUBLISH_GIT_PASSWORD"; }; f"#;

const ALWAYS_STRIPPED_PUBLISH_ENV_KEYS: [&str; 3] = [
    CODEDEN_GIT_CREDENTIAL_FILE_ENV,
    PUBLISH_GIT_USERNAME_ENV,
    PUBLISH_GIT_PASSWORD_ENV,
];

/// Machine-readable error codes for publish credential validation and loading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublishCredentialErrorCode {
    InvalidPath,
    Unreadable,
    PermissionsTooOpen,
    ForbiddenPath,
    InvalidContent,
}

impl PublishCredentialErrorCode {
    /// Returns the stable wire/spec error code string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidPath => "publish_credential_invalid_path",
            Self::Unreadable => "publish_credential_unreadable",
            Self::PermissionsTooOpen => "publish_credential_permissions_too_open",
            Self::ForbiddenPath => "publish_credential_forbidden_path",
            Self::InvalidContent => "publish_credential_invalid_content",
        }
    }
}

/// Fail-fast error returned when a configured publish credential violates safety constraints.
#[derive(Debug, Error)]
#[error("{message}")]
pub struct PublishCredentialError {
    pub code: PublishCredentialErrorCode,
    pub message: String,
    #[source]
    pub source: Option<std::io::Error>,
}

impl PublishCredentialError {
    pub(crate) fn unreadable(message: impl Into<String>) -> Self {
        Self::new(PublishCredentialErrorCode::Unreadable, message)
    }

    fn new(code: PublishCredentialErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            source: None,
        }
    }

    fn with_source(
        code: PublishCredentialErrorCode,
        message: impl Into<String>,
        source: std::io::Error,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            source: Some(source),
        }
    }
}

/// Configuration for loading and validating a publish-only Git credential file.
#[derive(Debug, Clone, Default)]
pub struct PublishCredentialOptions {
    pub file: Option<PathBuf>,
    pub data_volume_root: Option<PathBuf>,
    pub forbidden_roots: Vec<PathBuf>,
    pub scope: Option<String>,
    pub username: Option<String>,
    pub env_override: Option<BTreeMap<String, String>>,
}

/// Canonicalized path record produced after static validation of a credential file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedPublishCredentialPath {
    pub configured_path: PathBuf,
    pub lexical_path: PathBuf,
    pub resolved_path: PathBuf,
}

/// In-memory handle to a validated publish-only Git credential.
///
/// The secret token is never exposed via `Debug`, `Display`, or metadata serialization,
/// and is injected solely into child environments for `af publish` invocations.
#[derive(Clone)]
pub struct PublishCredentialHandle {
    token: String,
    encoded_token: String,
    encoded_token_lower: String,
    configured_path: PathBuf,
    lexical_path: PathBuf,
    resolved_path: PathBuf,
    scope: String,
    username: String,
}

impl fmt::Debug for PublishCredentialHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[PublishCredentialHandle]")
    }
}

impl fmt::Display for PublishCredentialHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[PublishCredentialHandle]")
    }
}

impl PublishCredentialHandle {
    /// Returns the canonicalized file path from which the credential was loaded.
    pub fn source_path(&self) -> &Path {
        &self.resolved_path
    }

    /// Returns the Git credential scope (for example, `https://github.com`).
    pub fn scope(&self) -> &str {
        &self.scope
    }

    /// Returns safe, non-secret metadata suitable for diagnostics or JSON responses.
    #[cfg(any(test, feature = "test-support"))]
    pub fn to_metadata_json(&self) -> Value {
        json!({
            "configured": true,
            "sourcePath": self.resolved_path.display().to_string(),
            "scope": self.scope,
        })
    }

    /// Re-verifies that the credential file path does not lie within any newly discovered forbidden roots.
    pub fn assert_paths_allowed(
        &self,
        forbidden_roots: &[PathBuf],
    ) -> Result<(), PublishCredentialError> {
        assert_paths_not_forbidden(
            &self.configured_path,
            &self.lexical_path,
            &self.resolved_path,
            forbidden_roots,
        )
    }

    /// Produces a child environment map with scoped publish credentials injected.
    #[cfg(any(test, feature = "test-support"))]
    pub fn apply_to_env_map(
        &self,
        base_env: &BTreeMap<String, String>,
    ) -> BTreeMap<String, String> {
        let mut next = base_env.clone();
        next.remove(CODEDEN_GIT_CREDENTIAL_FILE_ENV);
        af_vault::scrub_vault_env_map(&mut next);
        next.insert("GH_TOKEN".to_string(), self.token.clone());
        next.insert("GIT_TERMINAL_PROMPT".to_string(), "0".to_string());
        next.insert(PUBLISH_GIT_USERNAME_ENV.to_string(), self.username.clone());
        next.insert(PUBLISH_GIT_PASSWORD_ENV.to_string(), self.token.clone());

        let start_idx = next
            .get("GIT_CONFIG_COUNT")
            .and_then(|raw| raw.trim().parse::<usize>().ok())
            .unwrap_or(0);
        append_git_config_entries(&mut next, start_idx, &self.scope);
        next
    }

    /// Applies scoped publish credentials exclusively to an `af publish` child `Command`.
    pub fn apply_to_command(&self, cmd: &mut Command) {
        let start_idx = std::env::var("GIT_CONFIG_COUNT")
            .ok()
            .and_then(|raw| raw.trim().parse::<usize>().ok())
            .unwrap_or(0);
        let mut overrides = BTreeMap::new();
        append_git_config_entries(&mut overrides, start_idx, &self.scope);

        cmd.env_remove(CODEDEN_GIT_CREDENTIAL_FILE_ENV)
            .env_remove(af_vault::AFDESK_VAULT_KEY_ENV)
            .env("GH_TOKEN", &self.token)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env(PUBLISH_GIT_USERNAME_ENV, &self.username)
            .env(PUBLISH_GIT_PASSWORD_ENV, &self.token);
        for (key, value) in overrides {
            cmd.env(key, value);
        }
    }

    /// Replaces any raw or URL-encoded occurrences of the credential token with `[REDACTED]`.
    pub fn redact(&self, text: &str) -> String {
        if text.is_empty() {
            return String::new();
        }
        let mut out = text.replace(&self.token, PUBLISH_CREDENTIAL_REDACTION);
        if !self.encoded_token.is_empty() && self.encoded_token != self.token {
            out = out.replace(&self.encoded_token, PUBLISH_CREDENTIAL_REDACTION);
        }
        if !self.encoded_token_lower.is_empty()
            && self.encoded_token_lower != self.token
            && self.encoded_token_lower != self.encoded_token
        {
            out = out.replace(&self.encoded_token_lower, PUBLISH_CREDENTIAL_REDACTION);
        }
        out
    }
}

fn is_publish_credential_env_active() -> bool {
    std::env::var_os(CODEDEN_GIT_CREDENTIAL_FILE_ENV).is_some_and(|raw| {
        raw.to_str()
            .map_or(!raw.is_empty(), |text| !text.trim().is_empty())
    })
}

#[cfg(any(test, feature = "test-support"))]
pub fn always_stripped_publish_env_keys() -> &'static [&'static str] {
    &ALWAYS_STRIPPED_PUBLISH_ENV_KEYS
}

pub fn is_publish_credential_isolation_active_in_env(entries: &[(String, String)]) -> bool {
    let cred_file_key = ALWAYS_STRIPPED_PUBLISH_ENV_KEYS[0];
    entries
        .iter()
        .any(|(key, val)| key == cred_file_key && !val.trim().is_empty())
}

pub fn is_stripped_publish_credential_env_key(key: &str, isolation_active: bool) -> bool {
    ALWAYS_STRIPPED_PUBLISH_ENV_KEYS.contains(&key) || (isolation_active && key == "GH_TOKEN")
}

/// Strips publish-credential environment variables from non-publish child commands.
///
/// Always removes `CODEDEN_GIT_CREDENTIAL_FILE`, `AF_PUBLISH_GIT_USERNAME`, and
/// `AF_PUBLISH_GIT_PASSWORD`. Removes `GH_TOKEN` only when publish credential
/// isolation is active (`CODEDEN_GIT_CREDENTIAL_FILE` is configured), preserving
/// ambient `GH_TOKEN` in local non-isolated mode.
pub fn strip_publish_credential_env(cmd: &mut Command) {
    strip_publish_credential_env_with_isolation(cmd, is_publish_credential_env_active());
}

/// Strips publish-credential environment variables from a non-publish `tokio::process::Command`,
/// additionally stripping `GH_TOKEN` when `isolation_active` is `true` or `CODEDEN_GIT_CREDENTIAL_FILE` is set.
pub fn strip_publish_credential_env_with_isolation(cmd: &mut Command, isolation_active: bool) {
    for key in ALWAYS_STRIPPED_PUBLISH_ENV_KEYS {
        cmd.env_remove(key);
    }
    crate::vault::scrub_child_command_env(cmd);
    if isolation_active || is_publish_credential_env_active() {
        cmd.env_remove("GH_TOKEN");
    }
}

/// Strips publish-credential environment variables from a non-publish `std::process::Command`.
pub fn strip_publish_credential_std_env(cmd: &mut std::process::Command) {
    for key in ALWAYS_STRIPPED_PUBLISH_ENV_KEYS {
        cmd.env_remove(key);
    }
    crate::vault::scrub_std_command_env(cmd);
    if is_publish_credential_env_active() {
        cmd.env_remove("GH_TOKEN");
    }
}

/// Resolves the configured publish credential file path from explicit options or `CODEDEN_GIT_CREDENTIAL_FILE`.
pub fn resolve_publish_credential_file_path(
    explicit: Option<&Path>,
    env_override: Option<&BTreeMap<String, String>>,
) -> Option<PathBuf> {
    if let Some(path) = explicit
        && let Some(trimmed) = trimmed_non_empty_path(path)
    {
        return Some(trimmed);
    }
    lookup_env_trimmed(CODEDEN_GIT_CREDENTIAL_FILE_ENV, env_override).map(PathBuf::from)
}

/// Validates that `file_path` is an absolute regular file outside forbidden roots and git repositories.
pub fn validate_publish_credential_path(
    file_path: &Path,
    opts: &PublishCredentialOptions,
) -> Result<ValidatedPublishCredentialPath, PublishCredentialError> {
    let trimmed = trimmed_non_empty_path(file_path).ok_or_else(|| {
        PublishCredentialError::new(
            PublishCredentialErrorCode::InvalidPath,
            format!(
                "Publish credential file path must be an absolute path: \"{}\".",
                file_path.display()
            ),
        )
    })?;
    if !trimmed.is_absolute() {
        return Err(PublishCredentialError::new(
            PublishCredentialErrorCode::InvalidPath,
            format!(
                "Publish credential file path must be an absolute path: \"{}\".",
                file_path.display()
            ),
        ));
    }

    fs::symlink_metadata(&trimmed).map_err(|err| {
        PublishCredentialError::with_source(
            PublishCredentialErrorCode::Unreadable,
            format!(
                "Publish credential file \"{}\" is not accessible: {err}",
                trimmed.display()
            ),
            err,
        )
    })?;

    let resolved_path = fs::canonicalize(&trimmed).map_err(|err| {
        PublishCredentialError::with_source(
            PublishCredentialErrorCode::Unreadable,
            format!(
                "Failed to resolve publish credential file \"{}\": {err}",
                trimmed.display()
            ),
            err,
        )
    })?;

    let stat = fs::metadata(&resolved_path).map_err(|err| {
        PublishCredentialError::with_source(
            PublishCredentialErrorCode::Unreadable,
            format!(
                "Failed to stat publish credential file \"{}\": {err}",
                resolved_path.display()
            ),
            err,
        )
    })?;
    if !stat.is_file() {
        return Err(PublishCredentialError::new(
            PublishCredentialErrorCode::Unreadable,
            format!(
                "Publish credential path \"{}\" must be a regular file.",
                resolved_path.display()
            ),
        ));
    }

    let lexical_path = lexical_canonical_path(&trimmed);
    let all_forbidden = collect_static_forbidden_roots(opts);
    assert_paths_not_forbidden(&trimmed, &lexical_path, &resolved_path, &all_forbidden)?;

    if let Some(parent) = lexical_path.parent()
        && let Some(git_root) = find_git_ancestor(parent)
    {
        return Err(PublishCredentialError::new(
            PublishCredentialErrorCode::ForbiddenPath,
            format!(
                "Refusing publish credential file \"{}\" inside git repository \"{}\".",
                trimmed.display(),
                git_root.display()
            ),
        ));
    }
    if let Some(parent) = resolved_path.parent()
        && let Some(git_root) = find_git_ancestor(parent)
    {
        return Err(PublishCredentialError::new(
            PublishCredentialErrorCode::ForbiddenPath,
            format!(
                "Refusing publish credential file \"{}\" inside git repository \"{}\".",
                resolved_path.display(),
                git_root.display()
            ),
        ));
    }

    Ok(ValidatedPublishCredentialPath {
        configured_path: trimmed,
        lexical_path,
        resolved_path,
    })
}

/// Validates and loads the configured publish credential into memory without touching `std::env`.
pub fn load_publish_credential(
    opts: &PublishCredentialOptions,
) -> Result<Option<PublishCredentialHandle>, PublishCredentialError> {
    let Some(file_path) =
        resolve_publish_credential_file_path(opts.file.as_deref(), opts.env_override.as_ref())
    else {
        return Ok(None);
    };

    let validated = validate_publish_credential_path(&file_path, opts)?;

    let mut open_opts = OpenOptions::new();
    open_opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open_opts.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = open_opts.open(&validated.resolved_path).map_err(|err| {
        PublishCredentialError::with_source(
            PublishCredentialErrorCode::Unreadable,
            format!(
                "Failed to read publish credential file \"{}\": {err}",
                validated.resolved_path.display()
            ),
            err,
        )
    })?;

    let meta = file.metadata().map_err(|err| {
        PublishCredentialError::with_source(
            PublishCredentialErrorCode::Unreadable,
            format!(
                "Failed to stat publish credential file \"{}\": {err}",
                validated.resolved_path.display()
            ),
            err,
        )
    })?;
    if !meta.is_file() {
        return Err(PublishCredentialError::new(
            PublishCredentialErrorCode::Unreadable,
            format!(
                "Publish credential path \"{}\" must be a regular file.",
                validated.resolved_path.display()
            ),
        ));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode() & 0o777;
        if (mode & 0o077) != 0 {
            return Err(PublishCredentialError::new(
                PublishCredentialErrorCode::PermissionsTooOpen,
                format!(
                    "Publish credential file \"{}\" has mode 0{mode:o}; group/world access is forbidden (expected 0400 or 0600).",
                    validated.resolved_path.display()
                ),
            ));
        }
    }

    let mut raw = String::new();
    file.read_to_string(&mut raw).map_err(|err| {
        PublishCredentialError::with_source(
            PublishCredentialErrorCode::Unreadable,
            format!(
                "Failed to read publish credential file \"{}\": {err}",
                validated.resolved_path.display()
            ),
            err,
        )
    })?;

    let token = raw
        .strip_suffix("\r\n")
        .or_else(|| raw.strip_suffix('\n'))
        .unwrap_or(&raw);
    if token.is_empty() || token.chars().any(|ch| ch.is_whitespace() || ch == '\0') {
        return Err(PublishCredentialError::new(
            PublishCredentialErrorCode::InvalidContent,
            format!(
                "Publish credential file \"{}\" must contain a single non-empty token without whitespace.",
                validated.resolved_path.display()
            ),
        ));
    }

    let scope = opts
        .scope
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_PUBLISH_GIT_SCOPE)
        .to_string();
    let username = opts
        .username
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_PUBLISH_GIT_USERNAME)
        .to_string();
    let encoded_token = encode_uri_component(token);
    let encoded_token_lower = lowercase_percent_escapes(&encoded_token);

    Ok(Some(PublishCredentialHandle {
        token: token.to_string(),
        encoded_token,
        encoded_token_lower,
        configured_path: validated.configured_path,
        lexical_path: validated.lexical_path,
        resolved_path: validated.resolved_path,
        scope,
        username,
    }))
}

/// Collects registered project paths and session worktree paths from `DeskDb` as forbidden roots.
///
/// Fails closed if project or session records cannot be read.
pub fn collect_db_forbidden_roots(db: &DeskDb) -> Result<Vec<PathBuf>, PublishCredentialError> {
    let mut roots = Vec::new();
    let projects = db.list_projects(true).map_err(|err| {
        PublishCredentialError::new(
            PublishCredentialErrorCode::Unreadable,
            format!("Failed to list registered projects for publish credential validation: {err}"),
        )
    })?;
    for project in projects {
        if let Some(p) = trimmed_non_empty_str(&project.path) {
            roots.push(PathBuf::from(p));
        }
    }
    let sessions = db.list_sessions(None, None, None, true).map_err(|err| {
        PublishCredentialError::new(
            PublishCredentialErrorCode::Unreadable,
            format!("Failed to list sessions for publish credential validation: {err}"),
        )
    })?;
    for session in sessions {
        if let Some(wt) = session
            .worktree_path
            .as_deref()
            .and_then(trimmed_non_empty_str)
        {
            roots.push(PathBuf::from(wt));
        }
    }
    Ok(roots)
}

/// Collects projected project paths and run worktree paths from `projection.db` as forbidden roots.
///
/// Allows only a missing `projection.db`; fails closed if the database exists but cannot be opened or queried.
pub fn collect_projection_forbidden_roots(
    data_dir: &Path,
) -> Result<Vec<PathBuf>, PublishCredentialError> {
    let db_path = data_dir.join("projection.db");
    match fs::symlink_metadata(&db_path) {
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => {
            return Err(PublishCredentialError::with_source(
                PublishCredentialErrorCode::Unreadable,
                format!(
                    "Failed to inspect projection database \"{}\" for publish credential validation: {err}",
                    db_path.display()
                ),
                err,
            ));
        }
    }

    let reader = ProjectionReader::for_data_dir(data_dir);
    let conn = reader.open_readonly().ok_or_else(|| {
        PublishCredentialError::new(
            PublishCredentialErrorCode::Unreadable,
            format!(
                "Failed to open projection database \"{}\" for publish credential validation.",
                db_path.display()
            ),
        )
    })?;

    let quick_check: String = conn
        .query_row("PRAGMA quick_check(1);", [], |row| row.get(0))
        .map_err(|err| {
            PublishCredentialError::new(
                PublishCredentialErrorCode::Unreadable,
                format!(
                    "Failed integrity check on projection database \"{}\": {err}",
                    db_path.display()
                ),
            )
        })?;
    if quick_check != "ok" {
        return Err(PublishCredentialError::new(
            PublishCredentialErrorCode::Unreadable,
            format!(
                "Projection database \"{}\" failed integrity check: {quick_check}",
                db_path.display()
            ),
        ));
    }

    let table_exists = |table_name: &str| -> Result<bool, PublishCredentialError> {
        let mut stmt = conn
            .prepare("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1")
            .map_err(|err| {
                PublishCredentialError::new(
                    PublishCredentialErrorCode::Unreadable,
                    format!(
                        "Failed to inspect projection database \"{}\" schema: {err}",
                        db_path.display()
                    ),
                )
            })?;
        stmt.exists([table_name]).map_err(|err| {
            PublishCredentialError::new(
                PublishCredentialErrorCode::Unreadable,
                format!(
                    "Failed to inspect projection database \"{}\" schema: {err}",
                    db_path.display()
                ),
            )
        })
    };

    let mut roots = Vec::new();
    if table_exists("projects")? {
        let mut stmt = conn.prepare("SELECT path FROM projects").map_err(|err| {
            PublishCredentialError::new(
                PublishCredentialErrorCode::Unreadable,
                format!(
                    "Failed to query projected projects in \"{}\": {err}",
                    db_path.display()
                ),
            )
        })?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|err| {
                PublishCredentialError::new(
                    PublishCredentialErrorCode::Unreadable,
                    format!(
                        "Failed to iterate projected projects in \"{}\": {err}",
                        db_path.display()
                    ),
                )
            })?;
        for row in rows {
            let path = row.map_err(|err| {
                PublishCredentialError::new(
                    PublishCredentialErrorCode::Unreadable,
                    format!(
                        "Failed to read projected project path in \"{}\": {err}",
                        db_path.display()
                    ),
                )
            })?;
            if let Some(trimmed) = trimmed_non_empty_str(&path) {
                roots.push(PathBuf::from(trimmed));
            }
        }
    }

    if table_exists("runs")? {
        let mut stmt = conn.prepare("SELECT row_json FROM runs").map_err(|err| {
            PublishCredentialError::new(
                PublishCredentialErrorCode::Unreadable,
                format!(
                    "Failed to query projected runs in \"{}\": {err}",
                    db_path.display()
                ),
            )
        })?;
        let rows = stmt
            .query_map([], |row| row.get::<_, Option<String>>(0))
            .map_err(|err| {
                PublishCredentialError::new(
                    PublishCredentialErrorCode::Unreadable,
                    format!(
                        "Failed to iterate projected runs in \"{}\": {err}",
                        db_path.display()
                    ),
                )
            })?;
        for row in rows {
            let Some(raw_json) = row.map_err(|err| {
                PublishCredentialError::new(
                    PublishCredentialErrorCode::Unreadable,
                    format!(
                        "Failed to read projected run row in \"{}\": {err}",
                        db_path.display()
                    ),
                )
            })?
            else {
                continue;
            };
            let val: Value = serde_json::from_str(&raw_json).map_err(|err| {
                PublishCredentialError::new(
                    PublishCredentialErrorCode::Unreadable,
                    format!(
                        "Failed to parse projected run JSON in \"{}\": {err}",
                        db_path.display()
                    ),
                )
            })?;
            if let Some(wt) = val
                .get("worktree")
                .and_then(Value::as_str)
                .and_then(trimmed_non_empty_str)
            {
                roots.push(PathBuf::from(wt));
            }
        }
    }

    Ok(roots)
}

fn append_git_config_entries(target: &mut BTreeMap<String, String>, start_idx: usize, scope: &str) {
    let entries = [
        ("credential.helper".to_string(), String::new()),
        (
            format!("credential.{scope}.helper"),
            INLINE_CREDENTIAL_HELPER.to_string(),
        ),
    ];
    let mut idx = start_idx;
    for (key, value) in entries {
        target.insert(format!("GIT_CONFIG_KEY_{idx}"), key);
        target.insert(format!("GIT_CONFIG_VALUE_{idx}"), value);
        idx += 1;
    }
    target.insert("GIT_CONFIG_COUNT".to_string(), idx.to_string());
}

fn collect_static_forbidden_roots(opts: &PublishCredentialOptions) -> Vec<PathBuf> {
    let mut roots = vec![PathBuf::from(DEFAULT_DATA_VOLUME_ROOT)];
    if let Some(root) = opts
        .data_volume_root
        .as_deref()
        .and_then(trimmed_non_empty_path)
    {
        roots.push(root);
    }
    for env_key in [
        AFDESK_DATA_VOLUME_ROOT_ENV,
        "AGENT_FLOW_STATE_ROOT",
        crate::config::DATA_DIR_ENV_VAR,
    ] {
        if let Some(val) = lookup_env_trimmed(env_key, opts.env_override.as_ref()) {
            roots.push(PathBuf::from(val));
        }
    }
    for root in &opts.forbidden_roots {
        if let Some(trimmed) = trimmed_non_empty_path(root) {
            roots.push(trimmed);
        }
    }
    roots
}

fn assert_paths_not_forbidden(
    configured_path: &Path,
    lexical_path: &Path,
    resolved_path: &Path,
    forbidden_roots: &[PathBuf],
) -> Result<(), PublishCredentialError> {
    let raw_configured = normalize_lexical(configured_path);
    for raw_root in forbidden_roots {
        let Some(trimmed_root) = trimmed_non_empty_path(raw_root) else {
            continue;
        };
        let normalized_root = normalize_lexical(&trimmed_root);
        let canon_root = canonical_path_lossy(&trimmed_root);
        if is_within_root(&normalized_root, &raw_configured)
            || is_within_root(&canon_root, lexical_path)
            || is_within_root(&canon_root, resolved_path)
            || is_within_root(&normalized_root, lexical_path)
            || is_within_root(&normalized_root, resolved_path)
        {
            return Err(PublishCredentialError::new(
                PublishCredentialErrorCode::ForbiddenPath,
                format!(
                    "Refusing publish credential file \"{}\" because it resolves inside forbidden root \"{}\".",
                    resolved_path.display(),
                    trimmed_root.display()
                ),
            ));
        }
    }
    Ok(())
}

fn is_within_root(root: &Path, candidate: &Path) -> bool {
    if cfg!(windows) {
        let root_comps: Vec<String> = root
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
            .collect();
        let cand_comps: Vec<String> = candidate
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
            .collect();
        return cand_comps.len() >= root_comps.len()
            && cand_comps[..root_comps.len()] == root_comps[..];
    }
    candidate.starts_with(root)
}

fn find_git_ancestor(start_dir: &Path) -> Option<PathBuf> {
    let mut current = canonical_path_lossy(start_dir);
    loop {
        if fs::symlink_metadata(current.join(".git")).is_ok() {
            return Some(current);
        }
        let parent = current.parent()?;
        if parent == current {
            return None;
        }
        current = parent.to_path_buf();
    }
}

fn lexical_canonical_path(file_path: &Path) -> PathBuf {
    let normalized = normalize_lexical(file_path);
    match (normalized.parent(), normalized.file_name()) {
        (Some(parent), Some(name)) => canonical_path_lossy(parent).join(name),
        _ => canonical_path_lossy(&normalized),
    }
}

fn canonical_path_lossy(target: &Path) -> PathBuf {
    let normalized = normalize_lexical(target);
    let mut tail: Vec<OsString> = Vec::new();
    let mut current = normalized;
    while !current.exists() {
        let Some(name) = current.file_name() else {
            break;
        };
        let Some(parent) = current.parent() else {
            break;
        };
        if parent == current {
            break;
        }
        tail.push(name.to_os_string());
        current = parent.to_path_buf();
    }
    let mut real_base = fs::canonicalize(&current).unwrap_or(current);
    for segment in tail.into_iter().rev() {
        real_base.push(segment);
    }
    real_base
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let abs = if path.is_relative() {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    };
    let mut stack: Vec<Component<'_>> = Vec::new();
    for comp in abs.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(stack.last(), Some(Component::Normal(_))) {
                    stack.pop();
                } else if !matches!(
                    stack.last(),
                    Some(Component::RootDir | Component::Prefix(_))
                ) {
                    stack.push(comp);
                }
            }
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {
                stack.push(comp);
            }
        }
    }
    if stack.is_empty() {
        return PathBuf::from(".");
    }
    let mut out = PathBuf::new();
    for comp in stack {
        out.push(comp.as_os_str());
    }
    out
}

fn trimmed_non_empty_str(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn trimmed_non_empty_path(path: &Path) -> Option<PathBuf> {
    match path.to_str() {
        Some(raw) => trimmed_non_empty_str(raw).map(PathBuf::from),
        None if !path.as_os_str().is_empty() => Some(path.to_path_buf()),
        None => None,
    }
}

fn lookup_env_trimmed(
    key: &str,
    env_override: Option<&BTreeMap<String, String>>,
) -> Option<String> {
    if let Some(map) = env_override {
        return map
            .get(key)
            .and_then(|v| trimmed_non_empty_str(v))
            .map(ToString::to_string);
    }
    std::env::var(key)
        .ok()
        .and_then(|v| trimmed_non_empty_str(&v).map(ToString::to_string))
}

fn encode_uri_component(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        let unescaped = byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            );
        if unescaped {
            out.push(*byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    out
}

fn lowercase_percent_escapes(encoded: &str) -> String {
    let bytes = encoded.as_bytes();
    let mut out = String::with_capacity(encoded.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            out.push('%');
            out.push((bytes[i + 1] as char).to_ascii_lowercase());
            out.push((bytes[i + 2] as char).to_ascii_lowercase());
            i += 3;
        } else {
            out.push(bytes[i] as char);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_uri_component_matches_ecma_rules() {
        assert_eq!(
            encode_uri_component("ghp_Token+With/Chars=123!"),
            "ghp_Token%2BWith%2FChars%3D123!"
        );
        assert_eq!(
            lowercase_percent_escapes("ghp_Token%2BWith%2FChars%3D123!"),
            "ghp_Token%2bWith%2fChars%3d123!"
        );
    }

    #[test]
    fn apply_to_env_map_preserves_existing_git_config_count() {
        let handle = PublishCredentialHandle {
            token: "ghp_SyntheticUnitToken+123=".to_string(),
            encoded_token: encode_uri_component("ghp_SyntheticUnitToken+123="),
            encoded_token_lower: lowercase_percent_escapes(&encode_uri_component(
                "ghp_SyntheticUnitToken+123=",
            )),
            configured_path: PathBuf::from("/etc/afdesk/git-credential"),
            lexical_path: PathBuf::from("/etc/afdesk/git-credential"),
            resolved_path: PathBuf::from("/etc/afdesk/git-credential"),
            scope: DEFAULT_PUBLISH_GIT_SCOPE.to_string(),
            username: DEFAULT_PUBLISH_GIT_USERNAME.to_string(),
        };

        let mut base = BTreeMap::new();
        base.insert(
            CODEDEN_GIT_CREDENTIAL_FILE_ENV.to_string(),
            "/etc/afdesk/git-credential".to_string(),
        );
        base.insert("GIT_CONFIG_COUNT".to_string(), "1".to_string());
        base.insert("GIT_CONFIG_KEY_0".to_string(), "core.autocrlf".to_string());
        base.insert("GIT_CONFIG_VALUE_0".to_string(), "false".to_string());

        let next = handle.apply_to_env_map(&base);
        assert!(!next.contains_key(CODEDEN_GIT_CREDENTIAL_FILE_ENV));
        assert_eq!(
            next.get("GH_TOKEN").map(String::as_str),
            Some("ghp_SyntheticUnitToken+123=")
        );
        assert_eq!(
            next.get("GIT_TERMINAL_PROMPT").map(String::as_str),
            Some("0")
        );
        assert_eq!(next.get("GIT_CONFIG_COUNT").map(String::as_str), Some("3"));
        assert_eq!(
            next.get("GIT_CONFIG_KEY_0").map(String::as_str),
            Some("core.autocrlf")
        );
        assert_eq!(
            next.get("GIT_CONFIG_KEY_1").map(String::as_str),
            Some("credential.helper")
        );
        assert_eq!(next.get("GIT_CONFIG_VALUE_1").map(String::as_str), Some(""));
        assert_eq!(
            next.get("GIT_CONFIG_KEY_2").map(String::as_str),
            Some("credential.https://github.com.helper")
        );
        assert!(
            !next
                .get("GIT_CONFIG_VALUE_2")
                .is_some_and(|v| v.contains("ghp_SyntheticUnitToken+123="))
        );

        let redacted = handle.redact(
            "raw=ghp_SyntheticUnitToken+123= upper=ghp_SyntheticUnitToken%2B123%3D lower=ghp_SyntheticUnitToken%2b123%3d",
        );
        assert!(!redacted.contains("ghp_SyntheticUnitToken"));
        assert_eq!(redacted, "raw=[REDACTED] upper=[REDACTED] lower=[REDACTED]");
        assert!(!format!("{handle:?}").contains("ghp_SyntheticUnitToken"));
        assert!(!format!("{handle}").contains("ghp_SyntheticUnitToken"));
        assert!(
            !handle
                .to_metadata_json()
                .to_string()
                .contains("ghp_SyntheticUnitToken")
        );
    }
}
