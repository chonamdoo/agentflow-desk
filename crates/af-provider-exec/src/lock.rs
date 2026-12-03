use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::time::SystemTime;

#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, PermissionsExt};

use crate::error::{self, ExecError, ExecResult};
use crate::json::{self, JsonRef, JsonValue};
use crate::sha256;

const MAX_LOCK_FILE_BYTES: usize = 1024 * 1024;

const FORBIDDEN_EXACT_SEGMENTS: &[&str] = &[
    ".claude",
    ".codex",
    ".gemini",
    ".cursor",
    ".grok",
    ".aws",
    ".ssh",
    ".gnupg",
    ".kube",
    ".docker",
    ".netrc",
    ".git-credentials",
    "auth.json",
    ".credentials",
    ".credentials.json",
    "credentials",
    "credentials.json",
    ".claude.json",
    "oauth_creds.json",
    "google_accounts.json",
    "mcp-auth.json",
    "opencode.db",
    ".env",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
    "id_dsa",
    ".npmrc",
    ".pypirc",
    "token.json",
    "secrets.json",
    "secrets.yaml",
    "secrets.yml",
    "service-account.json",
    "keychain",
];

const FORBIDDEN_PREFIXES: &[&str] = &[
    ".credentials",
    ".claude.json",
    "mcp-oauth-tokens",
    "id_rsa.",
    "id_ed25519.",
    "id_ecdsa.",
    "id_dsa.",
];

const FORBIDDEN_SUFFIXES: &[&str] = &[".pem", ".key", ".p12", ".pfx", ".keystore", ".jks"];

const SAFE_ENV_SUFFIXES: &[&str] = &[".example", ".sample", ".template", ".dist", ".defaults"];

#[derive(Debug, Clone)]
pub struct VerifyLockRequest {
    pub state_root: PathBuf,
    pub provider: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileIdentity {
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(unix)]
    ctime: i64,
    #[cfg(unix)]
    ctime_nsec: i64,
    #[cfg(unix)]
    mtime: i64,
    #[cfg(unix)]
    mtime_nsec: i64,
    len: u64,
    modified: Option<SystemTime>,
}

impl FileIdentity {
    pub fn from_metadata(meta: &fs::Metadata) -> Self {
        #[cfg(unix)]
        {
            Self {
                dev: meta.dev(),
                ino: meta.ino(),
                ctime: meta.ctime(),
                ctime_nsec: meta.ctime_nsec(),
                mtime: meta.mtime(),
                mtime_nsec: meta.mtime_nsec(),
                len: meta.size(),
                modified: meta.modified().ok(),
            }
        }
        #[cfg(not(unix))]
        {
            Self {
                len: meta.len(),
                modified: meta.modified().ok(),
            }
        }
    }
}

struct VerifiedExecutable {
    canonical_path: PathBuf,
    sha256: Option<String>,
}

pub fn has_control_chars(value: &str) -> bool {
    value.bytes().any(|byte| byte <= 0x1f || byte == 0x7f)
}

fn is_proc_environ_path(path: &Path) -> bool {
    let mut parts = [""; 5];
    let mut count = 0usize;
    let mut has_root = false;
    for component in path.components() {
        match component {
            Component::RootDir => has_root = true,
            Component::Normal(seg) => {
                if count >= parts.len() {
                    return false;
                }
                parts[count] = seg.to_str().unwrap_or("");
                count += 1;
            }
            _ => return false,
        }
    }
    if !has_root {
        return false;
    }
    match &parts[..count] {
        ["proc", pid, "environ"] => !pid.is_empty(),
        ["proc", pid, "task", tid, "environ"] => !pid.is_empty() && !tid.is_empty(),
        _ => false,
    }
}

fn is_forbidden_env_segment(lower: &str) -> bool {
    if lower == ".env" || lower.starts_with(".env.") {
        return !SAFE_ENV_SUFFIXES.iter().any(|s| lower.ends_with(s));
    }
    if lower.ends_with(".env") {
        let is_code_ident = matches!(lower, "process.env" | "deno.env" | "bun.env" | "meta.env")
            || lower.ends_with(".meta.env");
        if is_code_ident {
            return false;
        }
        return !lower.as_bytes().windows(7).any(|w| w == b"example");
    }
    false
}

fn push_login_dir(dirs: &mut Vec<PathBuf>, target: PathBuf) {
    if let Ok(canonical) = fs::canonicalize(&target)
        && canonical != target
    {
        dirs.push(canonical);
    }
    dirs.push(target);
}

fn collect_env_login_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for (var, sub) in [
        ("CLAUDE_CONFIG_DIR", None),
        ("CODEX_HOME", None),
        ("GEMINI_CLI_HOME", Some(".gemini")),
        ("GROK_HOME", None),
        ("XAI_HOME", None),
        ("GH_CONFIG_DIR", None),
        ("CURSOR_CONFIG_DIR", None),
        ("XDG_CONFIG_HOME", Some("gh")),
        ("XDG_CONFIG_HOME", Some("cursor")),
        ("XDG_DATA_HOME", Some("opencode")),
    ] {
        let Some(raw) = std::env::var_os(var) else {
            continue;
        };
        let raw_str = raw.to_string_lossy();
        let trimmed = raw_str.trim();
        if trimmed.is_empty() {
            continue;
        }
        let base = PathBuf::from(trimmed);
        if !base.is_absolute() {
            continue;
        }
        let target = match sub {
            Some(child) => base.join(child),
            None => base,
        };
        push_login_dir(&mut dirs, target);
    }
    if let Some(home_raw) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        let home_str = home_raw.to_string_lossy();
        let home_trimmed = home_str.trim();
        if !home_trimmed.is_empty() {
            let home = PathBuf::from(home_trimmed);
            if home.is_absolute() {
                for rel in [
                    ".config/gh",
                    ".config/cursor",
                    ".local/share/opencode",
                    ".grok",
                    ".cursor",
                ] {
                    push_login_dir(&mut dirs, home.join(rel));
                }
            }
        }
    }
    dirs
}

fn is_forbidden_folder_file(folder: &str, file: &str) -> bool {
    match folder {
        "gh" | "github cli" => matches!(file, "hosts.yml" | "hosts.yaml"),
        "opencode" => {
            matches!(file, "auth.json" | "mcp-auth.json") || file.starts_with("opencode.db")
        }
        "cursor" => file == "auth.json",
        _ => false,
    }
}

enum LowerBuf {
    Empty,
    Stack([u8; 128], usize),
    Heap(String),
}

impl LowerBuf {
    fn as_str(&self) -> &str {
        match self {
            Self::Empty => "",
            Self::Stack(buf, len) => std::str::from_utf8(&buf[..*len]).unwrap_or(""),
            Self::Heap(s) => s.as_str(),
        }
    }

    fn set_segment(&mut self, segment: &std::ffi::OsStr) {
        if let Some(text) = segment.to_str() {
            let bytes = text.as_bytes();
            if bytes.len() <= 128 {
                let mut buf = [0u8; 128];
                for (dst, &src) in buf[..bytes.len()].iter_mut().zip(bytes) {
                    *dst = src.to_ascii_lowercase();
                }
                if std::str::from_utf8(&buf[..bytes.len()]).is_ok() {
                    *self = Self::Stack(buf, bytes.len());
                    return;
                }
            }
        }
        let lossy = segment.to_string_lossy();
        let mut s = match std::mem::replace(self, Self::Empty) {
            Self::Heap(mut existing) => {
                existing.clear();
                existing
            }
            _ => String::with_capacity(lossy.len()),
        };
        for ch in lossy.chars() {
            s.push(ch.to_ascii_lowercase());
        }
        *self = Self::Heap(s);
    }

    fn clear(&mut self) {
        match self {
            Self::Heap(s) => s.clear(),
            _ => *self = Self::Empty,
        }
    }
}

pub fn is_forbidden_secret_path_with_login_dirs(path: &Path, login_dirs: &[PathBuf]) -> bool {
    if let Some(raw) = path.to_str()
        && has_control_chars(raw)
    {
        return true;
    }
    if is_proc_environ_path(path) {
        return true;
    }
    for login_dir in login_dirs {
        if path.starts_with(login_dir) {
            return true;
        }
    }

    let mut prev_lower = LowerBuf::Empty;
    let mut lower = LowerBuf::Empty;
    for component in path.components() {
        let Component::Normal(segment) = component else {
            prev_lower.clear();
            continue;
        };
        lower.set_segment(segment);
        let cur = lower.as_str();
        if FORBIDDEN_EXACT_SEGMENTS.contains(&cur) {
            return true;
        }
        let prev = prev_lower.as_str();
        if !prev.is_empty() && is_forbidden_folder_file(prev, cur) {
            return true;
        }
        if is_forbidden_env_segment(cur) {
            return true;
        }
        if FORBIDDEN_PREFIXES
            .iter()
            .any(|prefix| cur.starts_with(prefix))
        {
            return true;
        }
        if FORBIDDEN_SUFFIXES
            .iter()
            .any(|suffix| cur.ends_with(suffix))
        {
            return true;
        }
        std::mem::swap(&mut prev_lower, &mut lower);
    }
    false
}

static ENV_LOGIN_DIRS: OnceLock<Vec<PathBuf>> = OnceLock::new();

pub fn is_forbidden_secret_path(path: &Path) -> bool {
    let login_dirs = ENV_LOGIN_DIRS.get_or_init(collect_env_login_dirs);
    is_forbidden_secret_path_with_login_dirs(path, login_dirs)
}

fn is_valid_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn validate_absolute_path(
    raw: &str,
    field_prefix: &str,
    field_mid: &str,
    field_suffix: &str,
) -> ExecResult<PathBuf> {
    if raw.is_empty() || has_control_chars(raw) {
        return Err(ExecError::new(
            "invalid_lock",
            error::concat_parts(&[
                field_prefix,
                field_mid,
                field_suffix,
                " must be a valid non-empty path without control characters",
            ]),
            2,
        ));
    }
    let path = PathBuf::from(raw);
    if !path.is_absolute() {
        return Err(ExecError::new(
            "invalid_lock",
            error::concat_parts(&[
                field_prefix,
                field_mid,
                field_suffix,
                " must be an absolute path: '",
                raw,
                "'",
            ]),
            2,
        ));
    }
    if is_forbidden_secret_path(&path) {
        return Err(ExecError::new(
            "forbidden_path",
            error::concat_parts(&[
                field_prefix,
                field_mid,
                field_suffix,
                " points to a forbidden secret or login path: '",
                raw,
                "'",
            ]),
            2,
        ));
    }
    Ok(path)
}

#[cfg(unix)]
pub fn exec_bit_present(metadata: &fs::Metadata) -> bool {
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
pub fn exec_bit_present(_metadata: &fs::Metadata) -> bool {
    true
}

pub fn open_verified_regular_file(
    path: &Path,
    not_found_code: &'static str,
    not_file_code: &'static str,
) -> ExecResult<(File, FileIdentity, PathBuf, fs::Metadata)> {
    if is_forbidden_secret_path(path) {
        let shown = path.to_string_lossy();
        return Err(ExecError::new(
            "forbidden_path",
            error::concat_parts(&[
                "path points to a forbidden secret or login path: '",
                &shown,
                "'",
            ]),
            2,
        ));
    }
    let canonical = fs::canonicalize(path).map_err(|err| {
        let shown = path.to_string_lossy();
        ExecError::new(
            not_found_code,
            error::io_err_msg("failed to canonicalize ", &shown, &err),
            2,
        )
    })?;
    if canonical != path && is_forbidden_secret_path(&canonical) {
        let shown = canonical.to_string_lossy();
        return Err(ExecError::new(
            "forbidden_path",
            error::concat_parts(&[
                "canonical target '",
                &shown,
                "' points to a forbidden secret or login path",
            ]),
            2,
        ));
    }
    let pre_meta = fs::metadata(&canonical).map_err(|err| {
        let shown = canonical.to_string_lossy();
        ExecError::io(error::io_err_msg("failed to stat ", &shown, &err))
    })?;
    if !pre_meta.is_file() {
        let shown = canonical.to_string_lossy();
        return Err(ExecError::new(
            not_file_code,
            error::concat_parts(&[&shown, " is not a regular file"]),
            2,
        ));
    }
    let pre_identity = FileIdentity::from_metadata(&pre_meta);

    let file = File::open(&canonical).map_err(|err| {
        let shown = canonical.to_string_lossy();
        ExecError::io(error::io_err_msg("failed to open ", &shown, &err))
    })?;
    let open_meta = file.metadata().map_err(|err| {
        let shown = canonical.to_string_lossy();
        ExecError::io(error::io_err_msg("failed to fstat ", &shown, &err))
    })?;
    if !open_meta.is_file() {
        let shown = canonical.to_string_lossy();
        return Err(ExecError::new(
            not_file_code,
            error::concat_parts(&[&shown, " is not a regular file"]),
            2,
        ));
    }
    let open_identity = FileIdentity::from_metadata(&open_meta);
    if open_identity != pre_identity {
        let shown = canonical.to_string_lossy();
        return Err(ExecError::new(
            "file_changed",
            error::concat_parts(&["file identity changed while opening ", &shown]),
            2,
        ));
    }
    Ok((file, open_identity, canonical, open_meta))
}

pub fn verify_open_file_identity(
    file: &File,
    canonical_path: &Path,
    expected: &FileIdentity,
) -> ExecResult<()> {
    let fstat_meta = file.metadata().map_err(|err| {
        let shown = canonical_path.to_string_lossy();
        ExecError::io(error::io_err_msg("failed to fstat ", &shown, &err))
    })?;
    if FileIdentity::from_metadata(&fstat_meta) != *expected {
        let shown = canonical_path.to_string_lossy();
        return Err(ExecError::new(
            "file_changed",
            error::concat_parts(&["file changed while reading ", &shown]),
            2,
        ));
    }
    let path_meta = fs::metadata(canonical_path).map_err(|err| {
        let shown = canonical_path.to_string_lossy();
        ExecError::io(error::io_err_msg("failed to stat ", &shown, &err))
    })?;
    if FileIdentity::from_metadata(&path_meta) != *expected {
        let shown = canonical_path.to_string_lossy();
        return Err(ExecError::new(
            "file_changed",
            error::concat_parts(&["file replaced while reading ", &shown]),
            2,
        ));
    }
    Ok(())
}

fn verify_executable_file(
    raw_path: &str,
    field_prefix: &str,
    field_mid: &str,
    field_suffix: &str,
    expected_sha256: Option<&str>,
) -> ExecResult<VerifiedExecutable> {
    let declared_path = validate_absolute_path(raw_path, field_prefix, field_mid, field_suffix)?;
    let (mut file, identity, canonical_path, open_meta) =
        open_verified_regular_file(&declared_path, "path_not_found", "not_a_file")?;
    if !exec_bit_present(&open_meta) {
        let shown = canonical_path.to_string_lossy();
        return Err(ExecError::new(
            "not_executable",
            error::concat_parts(&[&shown, " does not have executable permission"]),
            2,
        ));
    }

    let computed_sha = match expected_sha256 {
        Some(expected) => {
            let actual = sha256::digest_reader(&mut file)?;
            if !actual.eq_ignore_ascii_case(expected) {
                let lower_expected = expected.to_ascii_lowercase();
                return Err(ExecError::new(
                    "sha256_mismatch",
                    error::concat_parts(&[
                        "sha256 mismatch for '",
                        field_prefix,
                        field_mid,
                        field_suffix,
                        "': expected ",
                        &lower_expected,
                        ", computed ",
                        &actual,
                    ]),
                    2,
                ));
            }
            Some(actual)
        }
        None => None,
    };

    verify_open_file_identity(&file, &canonical_path, &identity)?;
    if declared_path != canonical_path {
        let declared_meta = fs::metadata(&declared_path).map_err(|err| {
            let shown = declared_path.to_string_lossy();
            ExecError::io(error::io_err_msg("failed to stat ", &shown, &err))
        })?;
        if FileIdentity::from_metadata(&declared_meta) != identity {
            let shown = declared_path.to_string_lossy();
            return Err(ExecError::new(
                "file_changed",
                error::concat_parts(&["declared path ", &shown, " changed during verification"]),
                2,
            ));
        }
    }

    Ok(VerifiedExecutable {
        canonical_path,
        sha256: computed_sha,
    })
}

fn read_lock_file(state_root: &Path) -> ExecResult<String> {
    let raw_state_root = state_root
        .to_str()
        .ok_or_else(|| ExecError::invalid_args("state-root must be valid utf-8"))?;
    if raw_state_root.is_empty() || has_control_chars(raw_state_root) {
        return Err(ExecError::invalid_args(
            "state-root must be a non-empty path without control characters",
        ));
    }
    if !state_root.is_absolute() {
        return Err(ExecError::invalid_args(error::concat_parts(&[
            "state-root must be an absolute path: '",
            raw_state_root,
            "'",
        ])));
    }
    if is_forbidden_secret_path(state_root) {
        return Err(ExecError::new(
            "forbidden_path",
            error::concat_parts(&[
                "state-root points to a forbidden secret or login path: '",
                raw_state_root,
                "'",
            ]),
            2,
        ));
    }

    let canonical_root = fs::canonicalize(state_root).map_err(|err| {
        ExecError::new(
            "lock_not_found",
            error::io_err_msg("failed to canonicalize state-root ", raw_state_root, &err),
            2,
        )
    })?;
    if canonical_root != state_root && is_forbidden_secret_path(&canonical_root) {
        let shown = canonical_root.to_string_lossy();
        return Err(ExecError::new(
            "forbidden_path",
            error::concat_parts(&[
                "canonical state-root '",
                &shown,
                "' points to a forbidden secret or login path",
            ]),
            2,
        ));
    }
    let root_meta = fs::metadata(&canonical_root).map_err(|err| {
        let shown = canonical_root.to_string_lossy();
        ExecError::new(
            "lock_not_found",
            error::io_err_msg("failed to stat state-root ", &shown, &err),
            2,
        )
    })?;
    if !root_meta.is_dir() {
        let shown = canonical_root.to_string_lossy();
        return Err(ExecError::new(
            "invalid_lock",
            error::concat_parts(&["state-root ", &shown, " is not a directory"]),
            2,
        ));
    }

    let raw_lock_path = canonical_root.join("tools.lock.json");
    let (mut file, identity, canonical_lock_path, lock_meta) =
        open_verified_regular_file(&raw_lock_path, "lock_not_found", "invalid_lock")?;

    let initial_cap = (lock_meta.len() as usize).min(MAX_LOCK_FILE_BYTES);
    let mut bytes = Vec::with_capacity(initial_cap);
    let mut buf = [0u8; 8192];
    loop {
        let count = file.read(&mut buf).map_err(|err| {
            let shown = canonical_lock_path.to_string_lossy();
            ExecError::io(error::io_err_msg("failed to read ", &shown, &err))
        })?;
        if count == 0 {
            break;
        }
        if bytes.len() + count > MAX_LOCK_FILE_BYTES {
            return Err(ExecError::new(
                "invalid_lock",
                error::msg_with_u64(
                    "tools.lock.json exceeds ",
                    MAX_LOCK_FILE_BYTES as u64,
                    " bytes",
                ),
                2,
            ));
        }
        bytes.extend_from_slice(&buf[..count]);
    }

    verify_open_file_identity(&file, &canonical_lock_path, &identity)?;

    String::from_utf8(bytes)
        .map_err(|_| ExecError::new("invalid_lock", "tools.lock.json is not utf-8", 2))
}

struct VerifiedLockParts {
    schema: u64,
    af_path: String,
    af_canonical_path: String,
    declared_path: String,
    canonical_path: String,
    sha256: String,
}

fn verify_lock_parts(request: &VerifyLockRequest) -> ExecResult<VerifiedLockParts> {
    if request.provider.trim().is_empty() {
        return Err(ExecError::invalid_args("provider must not be empty"));
    }

    let raw_lock = read_lock_file(&request.state_root)?;
    let root_value = json::parse_borrowed(&raw_lock)?;
    let root = root_value.as_object().ok_or_else(|| {
        ExecError::new(
            "invalid_lock",
            "tools.lock.json root must be a json object",
            2,
        )
    })?;

    let schema = json::obj_get(root, "schema")
        .and_then(JsonRef::as_u64)
        .ok_or_else(|| ExecError::new("invalid_lock", "missing integer 'schema' field", 2))?;
    if schema != 1 {
        return Err(ExecError::new(
            "invalid_schema",
            error::msg_with_u64(
                "unsupported tools.lock.json schema '",
                schema,
                "', expected 1",
            ),
            2,
        ));
    }

    let af_obj = json::obj_get(root, "af")
        .and_then(JsonRef::as_object)
        .ok_or_else(|| ExecError::new("invalid_lock", "missing 'af' object", 2))?;
    let af_path_str = json::obj_get(af_obj, "path")
        .and_then(JsonRef::as_str)
        .ok_or_else(|| ExecError::new("invalid_lock", "missing 'af.path' string", 2))?;
    let af_verified = verify_executable_file(af_path_str, "af.path", "", "", None)?;

    let providers_obj = json::obj_get(root, "providers")
        .and_then(JsonRef::as_object)
        .ok_or_else(|| ExecError::new("invalid_lock", "missing 'providers' object", 2))?;
    let provider_obj = json::obj_get(providers_obj, &request.provider)
        .and_then(JsonRef::as_object)
        .ok_or_else(|| {
            ExecError::new(
                "provider_not_locked",
                error::concat_parts(&[
                    "provider '",
                    &request.provider,
                    "' not found in tools.lock.json",
                ]),
                2,
            )
        })?;

    let declared_path_str = json::obj_get(provider_obj, "path")
        .and_then(JsonRef::as_str)
        .ok_or_else(|| {
            ExecError::new(
                "invalid_lock",
                error::concat_parts(&["missing 'providers.", &request.provider, ".path' string"]),
                2,
            )
        })?;

    let expected_sha = json::obj_get(provider_obj, "sha256")
        .and_then(JsonRef::as_str)
        .ok_or_else(|| {
            ExecError::new(
                "invalid_lock",
                error::concat_parts(&["missing 'providers.", &request.provider, ".sha256' string"]),
                2,
            )
        })?;
    if !is_valid_sha256_hex(expected_sha) {
        return Err(ExecError::new(
            "invalid_lock",
            error::concat_parts(&[
                "providers.",
                &request.provider,
                ".sha256 must be exactly 64 hex characters",
            ]),
            2,
        ));
    }

    let provider_verified = verify_executable_file(
        declared_path_str,
        "providers.",
        &request.provider,
        ".path",
        Some(expected_sha),
    )?;

    Ok(VerifiedLockParts {
        schema,
        af_path: af_path_str.to_string(),
        af_canonical_path: af_verified.canonical_path.to_string_lossy().into_owned(),
        declared_path: declared_path_str.to_string(),
        canonical_path: provider_verified
            .canonical_path
            .to_string_lossy()
            .into_owned(),
        sha256: provider_verified.sha256.unwrap_or_default(),
    })
}

pub fn verify_lock_write_json(request: &VerifyLockRequest, out: &mut String) -> ExecResult<()> {
    let parts = verify_lock_parts(request)?;
    out.push_str(r#"{"af_canonical_path":"#);
    json::write_escaped_string(&parts.af_canonical_path, out);
    out.push_str(r#","af_path":"#);
    json::write_escaped_string(&parts.af_path, out);
    out.push_str(r#","canonical_path":"#);
    json::write_escaped_string(&parts.canonical_path, out);
    out.push_str(r#","declared_path":"#);
    json::write_escaped_string(&parts.declared_path, out);
    out.push_str(r#","ok":true,"provider":"#);
    json::write_escaped_string(&request.provider, out);
    out.push_str(r#","schema":"#);
    error::push_u64(out, parts.schema);
    out.push_str(r#","sha256":"#);
    json::write_escaped_string(&parts.sha256, out);
    out.push_str(r#","verified":true}"#);
    Ok(())
}

pub fn verify_lock(request: &VerifyLockRequest) -> ExecResult<JsonValue> {
    let parts = verify_lock_parts(request)?;
    let mut receipt = BTreeMap::new();
    receipt.insert("ok".to_string(), JsonValue::Bool(true));
    receipt.insert("schema".to_string(), JsonValue::u64(parts.schema));
    receipt.insert("provider".to_string(), JsonValue::string(&request.provider));
    receipt.insert("af_path".to_string(), JsonValue::string(parts.af_path));
    receipt.insert(
        "af_canonical_path".to_string(),
        JsonValue::string(parts.af_canonical_path),
    );
    receipt.insert(
        "declared_path".to_string(),
        JsonValue::string(parts.declared_path),
    );
    receipt.insert(
        "canonical_path".to_string(),
        JsonValue::string(parts.canonical_path),
    );
    receipt.insert("sha256".to_string(), JsonValue::string(parts.sha256));
    receipt.insert("verified".to_string(), JsonValue::Bool(true));
    Ok(JsonValue::Object(receipt))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "af-provider-exec-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn write_executable(path: &Path, content: &[u8]) {
        fs::write(path, content).expect("write file");
        #[cfg(unix)]
        {
            let mut perms = fs::metadata(path).expect("meta").permissions();
            perms.set_mode(0o755);
            fs::set_permissions(path, perms).expect("chmod");
        }
    }

    #[test]
    fn verifies_valid_lock_with_symlinked_af_and_provider() {
        let dir = make_temp_dir("verify-ok");
        let af_real = dir.join("af-real");
        write_executable(&af_real, b"#!/bin/sh\nexit 0\n");
        let af_link = dir.join("af-link");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&af_real, &af_link).expect("af symlink");
        #[cfg(not(unix))]
        write_executable(&af_link, b"#!/bin/sh\nexit 0\n");

        let bin_path = dir.join("claude-real");
        let payload = b"#!/bin/sh\necho ok\n";
        write_executable(&bin_path, payload);
        let digest = sha256::digest_hex(payload);

        let link_path = dir.join("claude-link");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&bin_path, &link_path).expect("symlink");
        #[cfg(not(unix))]
        write_executable(&link_path, payload);

        let lock_json = format!(
            r#"{{"schema":1,"af":{{"path":"{}"}},"providers":{{"claude":{{"path":"{}","sha256":"{}"}}}}}}"#,
            af_link.display(),
            link_path.display(),
            digest
        );
        fs::write(dir.join("tools.lock.json"), lock_json).expect("write lock");

        let receipt = verify_lock(&VerifyLockRequest {
            state_root: dir.clone(),
            provider: "claude".to_string(),
        })
        .expect("lock should verify");

        let obj = receipt.as_object().expect("object");
        assert_eq!(obj.get("verified"), Some(&JsonValue::Bool(true)));
        assert_eq!(
            obj.get("sha256").and_then(JsonValue::as_str),
            Some(digest.as_str())
        );
        assert_eq!(
            obj.get("af_canonical_path").and_then(JsonValue::as_str),
            Some(
                fs::canonicalize(&af_real)
                    .expect("canon")
                    .to_string_lossy()
                    .as_ref()
            )
        );
        assert!(!obj.contains_key("af_version"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_relative_state_root_and_symlinked_secret_lock_and_af() {
        let err = verify_lock(&VerifyLockRequest {
            state_root: PathBuf::from("relative/state"),
            provider: "claude".to_string(),
        })
        .expect_err("relative state_root must fail");
        assert_eq!(err.code, "invalid_args");

        #[cfg(unix)]
        {
            let dir = make_temp_dir("secret-lock-and-af");
            let secret_dir = dir.join(".claude");
            fs::create_dir_all(&secret_dir).expect("secret dir");
            let secret_cred = secret_dir.join(".credentials.json");
            fs::write(&secret_cred, br#"{"token":"secret"}"#).expect("write cred");

            let lock_dir = dir.join("state");
            fs::create_dir_all(&lock_dir).expect("state dir");
            std::os::unix::fs::symlink(&secret_cred, lock_dir.join("tools.lock.json"))
                .expect("symlink lock");

            let lock_err = verify_lock(&VerifyLockRequest {
                state_root: lock_dir.clone(),
                provider: "claude".to_string(),
            })
            .expect_err("symlinked secret tools.lock.json must fail");
            assert_eq!(lock_err.code, "forbidden_path");

            let af_real = dir.join("af-real");
            write_executable(&af_real, b"#!/bin/sh\nexit 0\n");
            let af_secret_link = dir.join("af-innocent");
            let secret_exec = secret_dir.join("auth.json");
            write_executable(&secret_exec, b"#!/bin/sh\nexit 0\n");
            std::os::unix::fs::symlink(&secret_exec, &af_secret_link).expect("af symlink");

            let bin_path = dir.join("claude-real");
            let payload = b"#!/bin/sh\necho ok\n";
            write_executable(&bin_path, payload);
            let digest = sha256::digest_hex(payload);

            let lock_json = format!(
                r#"{{"schema":1,"af":{{"path":"{}"}},"providers":{{"claude":{{"path":"{}","sha256":"{}"}}}}}}"#,
                af_secret_link.display(),
                bin_path.display(),
                digest
            );
            let state2 = dir.join("state2");
            fs::create_dir_all(&state2).expect("state2");
            fs::write(state2.join("tools.lock.json"), lock_json).expect("write lock2");

            let af_err = verify_lock(&VerifyLockRequest {
                state_root: state2,
                provider: "claude".to_string(),
            })
            .expect_err("secret af symlink must fail");
            assert_eq!(af_err.code, "forbidden_path");

            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn rejects_schema_2_and_63_hex_and_non_exec_af() {
        let dir = make_temp_dir("lock-bounds");
        let af_bin = dir.join("af");
        write_executable(&af_bin, b"#!/bin/sh\nexit 0\n");
        let claude_bin = dir.join("claude");
        let payload = b"#!/bin/sh\nexit 0\n";
        write_executable(&claude_bin, payload);
        let digest = sha256::digest_hex(payload);

        let schema2 = format!(
            r#"{{"schema":2,"af":{{"path":"{}"}},"providers":{{"claude":{{"path":"{}","sha256":"{}"}}}}}}"#,
            af_bin.display(),
            claude_bin.display(),
            digest
        );
        fs::write(dir.join("tools.lock.json"), schema2).expect("write");
        let err_schema = verify_lock(&VerifyLockRequest {
            state_root: dir.clone(),
            provider: "claude".to_string(),
        })
        .expect_err("schema 2 must fail");
        assert_eq!(err_schema.code, "invalid_schema");

        let short_hex = &digest[..63];
        let bad_hex_lock = format!(
            r#"{{"schema":1,"af":{{"path":"{}"}},"providers":{{"claude":{{"path":"{}","sha256":"{}"}}}}}}"#,
            af_bin.display(),
            claude_bin.display(),
            short_hex
        );
        fs::write(dir.join("tools.lock.json"), bad_hex_lock).expect("write");
        let err_hex = verify_lock(&VerifyLockRequest {
            state_root: dir.clone(),
            provider: "claude".to_string(),
        })
        .expect_err("63 hex must fail");
        assert_eq!(err_hex.code, "invalid_lock");

        #[cfg(unix)]
        {
            let mut perms = fs::metadata(&af_bin).expect("meta").permissions();
            perms.set_mode(0o644);
            fs::set_permissions(&af_bin, perms).expect("chmod");
            let valid_lock = format!(
                r#"{{"schema":1,"af":{{"path":"{}"}},"providers":{{"claude":{{"path":"{}","sha256":"{}"}}}}}}"#,
                af_bin.display(),
                claude_bin.display(),
                digest
            );
            fs::write(dir.join("tools.lock.json"), valid_lock).expect("write");
            let err_af = verify_lock(&VerifyLockRequest {
                state_root: dir.clone(),
                provider: "claude".to_string(),
            })
            .expect_err("non-executable af must fail");
            assert_eq!(err_af.code, "not_executable");
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn detects_forbidden_secret_paths_and_env_login_dirs() {
        let forbidden = [
            "/home/user/.claude/bin",
            "/home/user/.codex/tool",
            "/home/user/.gemini/cli",
            "/home/user/.grok/session.json",
            "/home/user/.cursor/cli-token",
            "/home/user/.config/gh/hosts.yml",
            "/home/user/GitHub CLI/hosts.yaml",
            "/home/user/.local/share/opencode/opencode.db-wal",
            "/home/user/.git-credentials",
            "/proc/self/environ",
            "/proc/42/environ",
            "/proc/42/task/99/environ",
            "/tmp/auth.json",
            "/tmp/.credentials",
            "/tmp/.credentials.json",
            "/tmp/.env",
            "/tmp/.env.local",
            "/tmp/prod.env",
            "/home/user/.ssh/id_rsa",
            "/home/user/.ssh/id_ecdsa.pem",
            "/tmp/id_ecdsa.custom",
            "/tmp/id_dsa.key",
            "/tmp/id_dsa.priv",
        ];
        for sample in forbidden {
            assert!(
                is_forbidden_secret_path_with_login_dirs(Path::new(sample), &[]),
                "expected forbidden: {sample}"
            );
        }

        let allowed = [
            "/usr/local/bin/claude",
            "/tmp/.env.example",
            "/repo/process.env",
            "/repo/import.meta.env",
        ];
        for sample in allowed {
            assert!(
                !is_forbidden_secret_path_with_login_dirs(Path::new(sample), &[]),
                "expected allowed: {sample}"
            );
        }

        let login_dirs = vec![
            PathBuf::from("/custom/claude-dir"),
            PathBuf::from("/custom/codex-dir"),
            PathBuf::from("/custom/gemini-home/.gemini"),
        ];
        assert!(is_forbidden_secret_path_with_login_dirs(
            Path::new("/custom/claude-dir/settings"),
            &login_dirs
        ));
        assert!(is_forbidden_secret_path_with_login_dirs(
            Path::new("/custom/codex-dir/state"),
            &login_dirs
        ));
        assert!(is_forbidden_secret_path_with_login_dirs(
            Path::new("/custom/gemini-home/.gemini/creds"),
            &login_dirs
        ));
        assert!(!is_forbidden_secret_path_with_login_dirs(
            Path::new("/custom/gemini-home/bin/tool"),
            &login_dirs
        ));

        let long_dir = "A".repeat(150);
        let long_forbidden = format!("/{long_dir}/.ENV");
        assert!(is_forbidden_secret_path_with_login_dirs(
            Path::new(&long_forbidden),
            &[]
        ));
        let long_allowed = format!("/{long_dir}/bin/tool");
        assert!(!is_forbidden_secret_path_with_login_dirs(
            Path::new(&long_allowed),
            &[]
        ));
    }
}
