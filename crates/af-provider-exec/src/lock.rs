use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::time::SystemTime;

#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, PermissionsExt};

use crate::error::{ExecError, ExecResult};
use crate::json::{self, JsonValue};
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
    let mut parts: Vec<&str> = Vec::new();
    let mut has_root = false;
    for component in path.components() {
        match component {
            Component::RootDir => has_root = true,
            Component::Normal(seg) => parts.push(seg.to_str().unwrap_or("")),
            _ => return false,
        }
    }
    if !has_root {
        return false;
    }
    match parts.as_slice() {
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
        return !lower.contains("example");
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

    let mut prev_lower = String::new();
    let mut lower = String::new();
    for component in path.components() {
        let Component::Normal(segment) = component else {
            prev_lower.clear();
            continue;
        };
        lower.clear();
        for ch in segment.to_string_lossy().chars() {
            lower.push(ch.to_ascii_lowercase());
        }
        if FORBIDDEN_EXACT_SEGMENTS.contains(&lower.as_str()) {
            return true;
        }
        if !prev_lower.is_empty() && is_forbidden_folder_file(&prev_lower, &lower) {
            return true;
        }
        if is_forbidden_env_segment(&lower) {
            return true;
        }
        if FORBIDDEN_PREFIXES
            .iter()
            .any(|prefix| lower.starts_with(prefix))
        {
            return true;
        }
        if FORBIDDEN_SUFFIXES
            .iter()
            .any(|suffix| lower.ends_with(suffix))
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

fn validate_absolute_path(raw: &str, field: &str) -> ExecResult<PathBuf> {
    if raw.is_empty() || has_control_chars(raw) {
        return Err(ExecError::new(
            "invalid_lock",
            format!("{field} must be a valid non-empty path without control characters"),
            2,
        ));
    }
    let path = PathBuf::from(raw);
    if !path.is_absolute() {
        return Err(ExecError::new(
            "invalid_lock",
            format!("{field} must be an absolute path: '{raw}'"),
            2,
        ));
    }
    if is_forbidden_secret_path(&path) {
        return Err(ExecError::new(
            "forbidden_path",
            format!("{field} points to a forbidden secret or login path: '{raw}'"),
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
        return Err(ExecError::new(
            "forbidden_path",
            format!(
                "path points to a forbidden secret or login path: '{}'",
                path.display()
            ),
            2,
        ));
    }
    let canonical = fs::canonicalize(path).map_err(|err| {
        ExecError::new(
            not_found_code,
            format!("failed to canonicalize {}: {err}", path.display()),
            2,
        )
    })?;
    if canonical != path && is_forbidden_secret_path(&canonical) {
        return Err(ExecError::new(
            "forbidden_path",
            format!(
                "canonical target '{}' points to a forbidden secret or login path",
                canonical.display()
            ),
            2,
        ));
    }
    let pre_meta = fs::metadata(&canonical)
        .map_err(|err| ExecError::io(format!("failed to stat {}: {err}", canonical.display())))?;
    if !pre_meta.is_file() {
        return Err(ExecError::new(
            not_file_code,
            format!("{} is not a regular file", canonical.display()),
            2,
        ));
    }
    let pre_identity = FileIdentity::from_metadata(&pre_meta);

    let file = File::open(&canonical)
        .map_err(|err| ExecError::io(format!("failed to open {}: {err}", canonical.display())))?;
    let open_meta = file
        .metadata()
        .map_err(|err| ExecError::io(format!("failed to fstat {}: {err}", canonical.display())))?;
    if !open_meta.is_file() {
        return Err(ExecError::new(
            not_file_code,
            format!("{} is not a regular file", canonical.display()),
            2,
        ));
    }
    let open_identity = FileIdentity::from_metadata(&open_meta);
    if open_identity != pre_identity {
        return Err(ExecError::new(
            "file_changed",
            format!(
                "file identity changed while opening {}",
                canonical.display()
            ),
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
        ExecError::io(format!(
            "failed to fstat {}: {err}",
            canonical_path.display()
        ))
    })?;
    if FileIdentity::from_metadata(&fstat_meta) != *expected {
        return Err(ExecError::new(
            "file_changed",
            format!("file changed while reading {}", canonical_path.display()),
            2,
        ));
    }
    let path_meta = fs::metadata(canonical_path).map_err(|err| {
        ExecError::io(format!(
            "failed to stat {}: {err}",
            canonical_path.display()
        ))
    })?;
    if FileIdentity::from_metadata(&path_meta) != *expected {
        return Err(ExecError::new(
            "file_changed",
            format!("file replaced while reading {}", canonical_path.display()),
            2,
        ));
    }
    Ok(())
}

fn verify_executable_file(
    raw_path: &str,
    field: &str,
    expected_sha256: Option<&str>,
) -> ExecResult<VerifiedExecutable> {
    let declared_path = validate_absolute_path(raw_path, field)?;
    let (mut file, identity, canonical_path, open_meta) =
        open_verified_regular_file(&declared_path, "path_not_found", "not_a_file")?;
    if !exec_bit_present(&open_meta) {
        return Err(ExecError::new(
            "not_executable",
            format!(
                "{} does not have executable permission",
                canonical_path.display()
            ),
            2,
        ));
    }

    let computed_sha = match expected_sha256 {
        Some(expected) => {
            let actual = sha256::digest_reader(&mut file)?;
            if actual != expected.to_ascii_lowercase() {
                return Err(ExecError::new(
                    "sha256_mismatch",
                    format!(
                        "sha256 mismatch for '{field}': expected {}, computed {actual}",
                        expected.to_ascii_lowercase()
                    ),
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
            ExecError::io(format!("failed to stat {}: {err}", declared_path.display()))
        })?;
        if FileIdentity::from_metadata(&declared_meta) != identity {
            return Err(ExecError::new(
                "file_changed",
                format!(
                    "declared path {} changed during verification",
                    declared_path.display()
                ),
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
        return Err(ExecError::invalid_args(format!(
            "state-root must be an absolute path: '{}'",
            state_root.display()
        )));
    }
    if is_forbidden_secret_path(state_root) {
        return Err(ExecError::new(
            "forbidden_path",
            format!(
                "state-root points to a forbidden secret or login path: '{}'",
                state_root.display()
            ),
            2,
        ));
    }

    let canonical_root = fs::canonicalize(state_root).map_err(|err| {
        ExecError::new(
            "lock_not_found",
            format!(
                "failed to canonicalize state-root {}: {err}",
                state_root.display()
            ),
            2,
        )
    })?;
    if canonical_root != state_root && is_forbidden_secret_path(&canonical_root) {
        return Err(ExecError::new(
            "forbidden_path",
            format!(
                "canonical state-root '{}' points to a forbidden secret or login path",
                canonical_root.display()
            ),
            2,
        ));
    }
    let root_meta = fs::metadata(&canonical_root).map_err(|err| {
        ExecError::new(
            "lock_not_found",
            format!(
                "failed to stat state-root {}: {err}",
                canonical_root.display()
            ),
            2,
        )
    })?;
    if !root_meta.is_dir() {
        return Err(ExecError::new(
            "invalid_lock",
            format!("state-root {} is not a directory", canonical_root.display()),
            2,
        ));
    }

    let raw_lock_path = canonical_root.join("tools.lock.json");
    let (mut file, identity, canonical_lock_path, _) =
        open_verified_regular_file(&raw_lock_path, "lock_not_found", "invalid_lock")?;

    let mut bytes = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let count = file.read(&mut buf).map_err(|err| {
            ExecError::io(format!(
                "failed to read {}: {err}",
                canonical_lock_path.display()
            ))
        })?;
        if count == 0 {
            break;
        }
        if bytes.len() + count > MAX_LOCK_FILE_BYTES {
            return Err(ExecError::new(
                "invalid_lock",
                format!("tools.lock.json exceeds {MAX_LOCK_FILE_BYTES} bytes"),
                2,
            ));
        }
        bytes.extend_from_slice(&buf[..count]);
    }

    verify_open_file_identity(&file, &canonical_lock_path, &identity)?;

    String::from_utf8(bytes).map_err(|err| {
        ExecError::new(
            "invalid_lock",
            format!("tools.lock.json is not utf-8: {err}"),
            2,
        )
    })
}

pub fn verify_lock(request: &VerifyLockRequest) -> ExecResult<JsonValue> {
    if request.provider.trim().is_empty() {
        return Err(ExecError::invalid_args("provider must not be empty"));
    }

    let raw_lock = read_lock_file(&request.state_root)?;
    let root_value = json::parse(&raw_lock)?;
    let root = root_value.as_object().ok_or_else(|| {
        ExecError::new(
            "invalid_lock",
            "tools.lock.json root must be a json object",
            2,
        )
    })?;

    let schema = root
        .get("schema")
        .and_then(JsonValue::as_u64)
        .ok_or_else(|| ExecError::new("invalid_lock", "missing integer 'schema' field", 2))?;
    if schema != 1 {
        return Err(ExecError::new(
            "invalid_schema",
            format!("unsupported tools.lock.json schema '{schema}', expected 1"),
            2,
        ));
    }

    let af_obj = root
        .get("af")
        .and_then(JsonValue::as_object)
        .ok_or_else(|| ExecError::new("invalid_lock", "missing 'af' object", 2))?;
    let af_path_str = af_obj
        .get("path")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| ExecError::new("invalid_lock", "missing 'af.path' string", 2))?;
    let af_verified = verify_executable_file(af_path_str, "af.path", None)?;

    let providers_obj = root
        .get("providers")
        .and_then(JsonValue::as_object)
        .ok_or_else(|| ExecError::new("invalid_lock", "missing 'providers' object", 2))?;
    let provider_obj = providers_obj
        .get(&request.provider)
        .and_then(JsonValue::as_object)
        .ok_or_else(|| {
            ExecError::new(
                "provider_not_locked",
                format!(
                    "provider '{}' not found in tools.lock.json",
                    request.provider
                ),
                2,
            )
        })?;

    let declared_path_str = provider_obj
        .get("path")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| {
            ExecError::new(
                "invalid_lock",
                format!("missing 'providers.{}.path' string", request.provider),
                2,
            )
        })?;

    let expected_sha = provider_obj
        .get("sha256")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| {
            ExecError::new(
                "invalid_lock",
                format!("missing 'providers.{}.sha256' string", request.provider),
                2,
            )
        })?;
    if !is_valid_sha256_hex(expected_sha) {
        return Err(ExecError::new(
            "invalid_lock",
            format!(
                "providers.{}.sha256 must be exactly 64 hex characters",
                request.provider
            ),
            2,
        ));
    }

    let provider_field = format!("providers.{}.path", request.provider);
    let provider_verified =
        verify_executable_file(declared_path_str, &provider_field, Some(expected_sha))?;

    let mut receipt = BTreeMap::new();
    receipt.insert("ok".to_string(), JsonValue::Bool(true));
    receipt.insert("schema".to_string(), JsonValue::u64(schema));
    receipt.insert("provider".to_string(), JsonValue::string(&request.provider));
    receipt.insert("af_path".to_string(), JsonValue::string(af_path_str));
    receipt.insert(
        "af_canonical_path".to_string(),
        JsonValue::string(af_verified.canonical_path.to_string_lossy().into_owned()),
    );
    receipt.insert(
        "declared_path".to_string(),
        JsonValue::string(declared_path_str),
    );
    receipt.insert(
        "canonical_path".to_string(),
        JsonValue::string(
            provider_verified
                .canonical_path
                .to_string_lossy()
                .into_owned(),
        ),
    );
    receipt.insert(
        "sha256".to_string(),
        JsonValue::string(provider_verified.sha256.unwrap_or_default()),
    );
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
    }
}
