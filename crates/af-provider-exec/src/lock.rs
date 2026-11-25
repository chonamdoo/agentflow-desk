use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use crate::error::{ExecError, ExecResult};
use crate::json::{self, JsonValue};
use crate::sha256;

const MAX_LOCK_FILE_BYTES: usize = 1024 * 1024;

const FORBIDDEN_EXACT_SEGMENTS: &[&str] = &[
    ".claude",
    ".codex",
    ".gemini",
    ".aws",
    ".ssh",
    ".gnupg",
    ".kube",
    ".docker",
    ".netrc",
    "auth.json",
    ".credentials",
    "credentials",
    "credentials.json",
    ".env",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
    "id_dsa",
    ".npmrc",
    ".pypirc",
    "token.json",
    "secrets.json",
    "keychain",
];

const FORBIDDEN_PREFIXES: &[&str] = &[".env.", ".credentials", "id_rsa.", "id_ed25519."];

const FORBIDDEN_SUFFIXES: &[&str] = &[".pem", ".key", ".p12", ".pfx"];

#[derive(Debug, Clone)]
pub struct VerifyLockRequest {
    pub state_root: PathBuf,
    pub provider: String,
    pub min_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PreIdent {
    Numeric(u64),
    AlphaNum(String),
}

impl Ord for PreIdent {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Numeric(a), Self::Numeric(b)) => a.cmp(b),
            (Self::Numeric(_), Self::AlphaNum(_)) => Ordering::Less,
            (Self::AlphaNum(_), Self::Numeric(_)) => Ordering::Greater,
            (Self::AlphaNum(a), Self::AlphaNum(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PreIdent {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Vec<PreIdent>,
}

impl SemVer {
    pub fn parse(raw: &str) -> ExecResult<Self> {
        let trimmed = raw.trim().strip_prefix('v').unwrap_or(raw.trim());
        let core_and_pre = trimmed.split('+').next().unwrap_or(trimmed);
        let (core, pre_raw) = match core_and_pre.split_once('-') {
            Some((left, right)) => (left, Some(right)),
            None => (core_and_pre, None),
        };
        let mut parts = core.split('.');
        let major = parse_numeric_part(parts.next(), raw)?;
        let minor = parse_numeric_part(parts.next(), raw)?;
        let patch = parse_numeric_part(parts.next(), raw)?;
        if parts.next().is_some() {
            return Err(ExecError::new(
                "invalid_version",
                format!("invalid semver '{raw}'"),
                2,
            ));
        }

        let mut pre = Vec::new();
        if let Some(pre_str) = pre_raw {
            if pre_str.is_empty() {
                return Err(ExecError::new(
                    "invalid_version",
                    format!("empty prerelease in semver '{raw}'"),
                    2,
                ));
            }
            for segment in pre_str.split('.') {
                if segment.is_empty()
                    || !segment
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                {
                    return Err(ExecError::new(
                        "invalid_version",
                        format!("invalid prerelease segment in semver '{raw}'"),
                        2,
                    ));
                }
                if segment.bytes().all(|b| b.is_ascii_digit()) {
                    let value = segment.parse::<u64>().map_err(|_| {
                        ExecError::new("invalid_version", format!("invalid semver '{raw}'"), 2)
                    })?;
                    pre.push(PreIdent::Numeric(value));
                } else {
                    pre.push(PreIdent::AlphaNum(segment.to_string()));
                }
            }
        }

        Ok(Self {
            major,
            minor,
            patch,
            pre,
        })
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => self.pre.cmp(&other.pre),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn parse_numeric_part(part: Option<&str>, raw: &str) -> ExecResult<u64> {
    let text = part
        .ok_or_else(|| ExecError::new("invalid_version", format!("invalid semver '{raw}'"), 2))?;
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ExecError::new(
            "invalid_version",
            format!("invalid semver '{raw}'"),
            2,
        ));
    }
    text.parse::<u64>()
        .map_err(|_| ExecError::new("invalid_version", format!("invalid semver '{raw}'"), 2))
}

pub fn has_control_chars(value: &str) -> bool {
    value.bytes().any(|byte| byte <= 0x1f || byte == 0x7f)
}

pub fn is_forbidden_secret_path(path: &Path) -> bool {
    if let Some(raw) = path.to_str()
        && has_control_chars(raw)
    {
        return true;
    }

    for component in path.components() {
        let Component::Normal(segment) = component else {
            continue;
        };
        let lower = segment.to_string_lossy().to_ascii_lowercase();
        if FORBIDDEN_EXACT_SEGMENTS.contains(&lower.as_str()) {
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
    }
    false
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

fn read_lock_file(path: &Path) -> ExecResult<String> {
    let mut file = File::open(path).map_err(|err| {
        ExecError::new(
            "lock_not_found",
            format!("failed to open {}: {err}", path.display()),
            2,
        )
    })?;
    let mut bytes = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let count = file
            .read(&mut buf)
            .map_err(|err| ExecError::io(format!("failed to read {}: {err}", path.display())))?;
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
    String::from_utf8(bytes).map_err(|err| {
        ExecError::new(
            "invalid_lock",
            format!("tools.lock.json is not utf-8: {err}"),
            2,
        )
    })
}

#[cfg(unix)]
fn is_executable(metadata: &fs::Metadata) -> bool {
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_metadata: &fs::Metadata) -> bool {
    true
}

pub fn verify_lock(request: &VerifyLockRequest) -> ExecResult<JsonValue> {
    if request.provider.trim().is_empty() {
        return Err(ExecError::invalid_args("provider must not be empty"));
    }

    let lock_path = request.state_root.join("tools.lock.json");
    let raw_lock = read_lock_file(&lock_path)?;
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
    let _af_path = validate_absolute_path(af_path_str, "af.path")?;

    let af_version = af_obj.get("version").and_then(JsonValue::as_str);
    if let Some(min_version_raw) = request.min_version.as_deref() {
        let min_ver = SemVer::parse(min_version_raw)?;
        let actual_raw = af_version.ok_or_else(|| {
            ExecError::new(
                "invalid_version",
                "tools.lock.json is missing 'af.version' required by --min-version",
                2,
            )
        })?;
        let actual_ver = SemVer::parse(actual_raw)?;
        if actual_ver < min_ver {
            return Err(ExecError::new(
                "version_too_old",
                format!("af.version '{actual_raw}' is older than required '{min_version_raw}'"),
                2,
            ));
        }
    }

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
    let declared_path = validate_absolute_path(
        declared_path_str,
        &format!("providers.{}.path", request.provider),
    )?;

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

    let canonical_path = fs::canonicalize(&declared_path).map_err(|err| {
        ExecError::new(
            "path_not_found",
            format!("failed to canonicalize {}: {err}", declared_path.display()),
            2,
        )
    })?;
    if is_forbidden_secret_path(&canonical_path) {
        return Err(ExecError::new(
            "forbidden_path",
            format!(
                "canonical target '{}' points to a forbidden secret or login path",
                canonical_path.display()
            ),
            2,
        ));
    }

    let metadata = fs::metadata(&canonical_path).map_err(|err| {
        ExecError::io(format!(
            "failed to stat {}: {err}",
            canonical_path.display()
        ))
    })?;
    if !metadata.is_file() {
        return Err(ExecError::new(
            "not_a_file",
            format!("{} is not a regular file", canonical_path.display()),
            2,
        ));
    }
    if !is_executable(&metadata) {
        return Err(ExecError::new(
            "not_executable",
            format!(
                "{} does not have executable permission",
                canonical_path.display()
            ),
            2,
        ));
    }

    let actual_sha = sha256::digest_file(&canonical_path)?;
    if actual_sha != expected_sha.to_ascii_lowercase() {
        return Err(ExecError::new(
            "sha256_mismatch",
            format!(
                "sha256 mismatch for '{}': expected {}, computed {}",
                request.provider,
                expected_sha.to_ascii_lowercase(),
                actual_sha
            ),
            2,
        ));
    }

    let mut receipt = BTreeMap::new();
    receipt.insert("ok".to_string(), JsonValue::Bool(true));
    receipt.insert("schema".to_string(), JsonValue::u64(schema));
    receipt.insert("provider".to_string(), JsonValue::string(&request.provider));
    receipt.insert("af_path".to_string(), JsonValue::string(af_path_str));
    receipt.insert(
        "af_version".to_string(),
        match af_version {
            Some(ver) => JsonValue::string(ver),
            None => JsonValue::Null,
        },
    );
    receipt.insert(
        "declared_path".to_string(),
        JsonValue::string(declared_path_str),
    );
    receipt.insert(
        "canonical_path".to_string(),
        JsonValue::string(canonical_path.to_string_lossy().into_owned()),
    );
    receipt.insert("sha256".to_string(), JsonValue::string(actual_sha));
    receipt.insert("verified".to_string(), JsonValue::Bool(true));
    Ok(JsonValue::Object(receipt))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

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
    fn verifies_valid_lock_and_symlink_and_min_version() {
        let dir = make_temp_dir("verify-ok");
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
            r#"{{"schema":1,"af":{{"path":"/usr/local/bin/af","version":"2.1.0"}},"providers":{{"claude":{{"path":"{}","sha256":"{}"}}}}}}"#,
            link_path.display(),
            digest
        );
        fs::write(dir.join("tools.lock.json"), lock_json).expect("write lock");

        let receipt = verify_lock(&VerifyLockRequest {
            state_root: dir.clone(),
            provider: "claude".to_string(),
            min_version: Some("2.0.0".to_string()),
        })
        .expect("lock should verify");

        let obj = receipt.as_object().expect("object");
        assert_eq!(obj.get("verified"), Some(&JsonValue::Bool(true)));
        assert_eq!(
            obj.get("sha256").and_then(JsonValue::as_str),
            Some(digest.as_str())
        );

        let too_old = verify_lock(&VerifyLockRequest {
            state_root: dir.clone(),
            provider: "claude".to_string(),
            min_version: Some("3.0.0".to_string()),
        })
        .expect_err("older version must fail");
        assert_eq!(too_old.code, "version_too_old");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_symlink_escaping_to_secret_path() {
        let dir = make_temp_dir("secret-link");
        let secret_dir = dir.join(".claude");
        fs::create_dir_all(&secret_dir).expect("secret dir");
        let secret_file = secret_dir.join("auth.json");
        let payload = b"secret";
        write_executable(&secret_file, payload);
        let digest = sha256::digest_hex(payload);

        let innocent_link = dir.join("claude-bin");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&secret_file, &innocent_link).expect("symlink");
        #[cfg(not(unix))]
        write_executable(&innocent_link, payload);

        let lock_json = format!(
            r#"{{"schema":1,"af":{{"path":"/usr/local/bin/af"}},"providers":{{"claude":{{"path":"{}","sha256":"{}"}}}}}}"#,
            innocent_link.display(),
            digest
        );
        fs::write(dir.join("tools.lock.json"), lock_json).expect("write lock");

        #[cfg(unix)]
        {
            let err = verify_lock(&VerifyLockRequest {
                state_root: dir.clone(),
                provider: "claude".to_string(),
                min_version: None,
            })
            .expect_err("secret symlink target must be rejected");
            assert_eq!(err.code, "forbidden_path");
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn detects_forbidden_secret_paths() {
        let forbidden = [
            "/home/user/.claude/bin",
            "/home/user/.codex/tool",
            "/home/user/.gemini/cli",
            "/tmp/auth.json",
            "/tmp/.credentials",
            "/tmp/.env",
            "/tmp/.env.local",
            "/home/user/.ssh/id_rsa",
        ];
        for sample in forbidden {
            assert!(
                is_forbidden_secret_path(Path::new(sample)),
                "expected forbidden: {sample}"
            );
        }
        assert!(!is_forbidden_secret_path(Path::new(
            "/usr/local/bin/claude"
        )));
    }

    #[test]
    fn compares_semver_with_prerelease_correctly() {
        let alpha0 = SemVer::parse("2.0.0-alpha.0").expect("semver");
        let alpha1 = SemVer::parse("2.0.0-alpha.1").expect("semver");
        let release = SemVer::parse("2.0.0").expect("semver");
        assert!(alpha0 < alpha1);
        assert!(alpha1 < release);
    }
}
