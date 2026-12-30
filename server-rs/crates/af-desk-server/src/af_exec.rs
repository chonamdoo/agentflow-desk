use std::collections::{BTreeMap, HashMap};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{LazyLock, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use af_redact::{
    SecretVerdict, inspect_text_for_persistence, is_sensitive_json_key,
    redact_text_secrets_untruncated_json, redacted_marker,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use crate::publish_credential::{
    PublishCredentialHandle, strip_publish_credential_env_with_isolation,
};

pub const AF_READ_TIMEOUT: Duration = Duration::from_secs(10);
const AF_WRITE_TIMEOUT: Duration = Duration::from_secs(60);
const AF_LONG_WRITE_TIMEOUT: Duration = Duration::from_secs(600);
const STATE_ROOT_PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const STATE_ROOT_PROBE_MAX_OUTPUT_BYTES: usize = 64 * 1024;
const AF_KILL_GRACE: Duration = Duration::from_secs(2);
const AF_CALLS_LOG_MAX_BYTES: u64 = 10 * 1024 * 1024;

pub struct AfAuditLogState {
    last_seq: u64,
    last_len: u64,
}

pub static AF_CALLS_LOG_STATE: OnceLock<Mutex<HashMap<PathBuf, AfAuditLogState>>> = OnceLock::new();

#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Debug)]
pub struct TestAfExecEnv {
    pub home_dir: PathBuf,
    pub state_root: PathBuf,
    pub path: PathBuf,
    pub tmp_dir: PathBuf,
}

#[cfg(any(test, feature = "test-support"))]
static TEST_AF_EXEC_ENV: OnceLock<Mutex<HashMap<PathBuf, TestAfExecEnv>>> = OnceLock::new();

#[cfg(any(test, feature = "test-support"))]
pub fn set_test_af_exec_env(data_dir: PathBuf, env: Option<TestAfExecEnv>) {
    let map = TEST_AF_EXEC_ENV.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().unwrap_or_else(PoisonError::into_inner);
    match env {
        Some(value) => {
            guard.insert(data_dir, value);
        }
        None => {
            guard.remove(&data_dir);
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
fn test_af_state_root_env(home_dir: &Path) -> Option<String> {
    TEST_AF_EXEC_ENV.get().and_then(|map| {
        map.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(home_dir)
            .map(|env| env.state_root.display().to_string())
    })
}

#[cfg(any(test, feature = "test-support"))]
pub fn apply_test_af_exec_env(cmd: &mut Command, data_dir: Option<&Path>) {
    let Some(data_dir) = data_dir else {
        return;
    };
    let env = TEST_AF_EXEC_ENV.get().and_then(|map| {
        map.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(data_dir)
            .cloned()
    });
    if let Some(env) = env {
        cmd.env_clear()
            .env("HOME", &env.home_dir)
            .env("XDG_STATE_HOME", env.home_dir.join(".local/state"))
            .env("AGENT_FLOW_STATE_ROOT", &env.state_root)
            .env("TMPDIR", &env.tmp_dir)
            .env("PATH", &env.path)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ALLOW_PROTOCOL", "file")
            .env("GIT_TERMINAL_PROMPT", "0");
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfCallKind {
    Read,
    Write,
}

impl AfCallKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AfInvokeOptions<'a> {
    pub home_dir: &'a Path,
    pub cwd: &'a Path,
    pub argv: &'a [String],
    pub kind: AfCallKind,
    pub human: bool,
    pub timeout_override: Option<Duration>,
    pub kill_grace_override: Option<Duration>,
    pub state_root_override: Option<&'a Path>,
    pub publish_credential: Option<&'a PublishCredentialHandle>,
}

#[derive(Debug, Clone)]
pub struct AfInvokeResult {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub exe: String,
}

#[derive(Debug, Clone)]
pub struct AfInvokeError {
    pub code: &'static str,
    pub message: String,
}

fn resolve_af_verb(argv: &[String]) -> Option<&str> {
    let mut i = 0usize;
    while i < argv.len() {
        let tok = argv[i].as_str();
        if tok.is_empty() || tok == "--" {
            return None;
        }
        if tok == "--project" {
            i += 2;
            continue;
        }
        if tok.starts_with('-') {
            i += 1;
            continue;
        }
        return Some(tok);
    }
    None
}

pub fn is_publish_af_call(kind: AfCallKind, argv: &[String]) -> bool {
    kind == AfCallKind::Write && resolve_af_verb(argv) == Some("publish")
}

pub fn default_af_timeout(kind: AfCallKind, argv: &[String]) -> Duration {
    if kind == AfCallKind::Read {
        return AF_READ_TIMEOUT;
    }
    let verb = resolve_af_verb(argv);
    if matches!(verb, Some("start") | Some("hold-global")) {
        return AF_LONG_WRITE_TIMEOUT;
    }
    let dash_idx = argv.iter().position(|a| a == "--").unwrap_or(argv.len());
    let flag_args = &argv[..dash_idx];
    if verb == Some("hold") && flag_args.iter().any(|a| a == "--global") {
        return AF_LONG_WRITE_TIMEOUT;
    }
    AF_WRITE_TIMEOUT
}

pub fn verify_locked_executable(path: &Path) -> Result<(), AfInvokeError> {
    if !path.is_absolute() {
        return Err(AfInvokeError {
            code: "tools_lock_invalid",
            message: format!("Locked af path must be absolute: {}", path.display()),
        });
    }
    let lstat = fs::symlink_metadata(path).map_err(|_| AfInvokeError {
        code: "af_not_executable",
        message: format!("Locked af executable missing: {}", path.display()),
    })?;
    if lstat.file_type().is_symlink() {
        return Err(AfInvokeError {
            code: "tools_lock_invalid",
            message: format!("Locked af path must not be a symlink: {}", path.display()),
        });
    }
    if let Some(parent) = path.parent()
        && parent.file_name().and_then(|s| s.to_str()) == Some("current")
        && let Ok(pmeta) = fs::symlink_metadata(parent)
        && pmeta.file_type().is_symlink()
    {
        return Err(AfInvokeError {
            code: "tools_lock_invalid",
            message: format!(
                "Locked af parent 'current' must not be a symlink: {}",
                parent.display()
            ),
        });
    }
    let meta = fs::metadata(path).map_err(|_| AfInvokeError {
        code: "af_not_executable",
        message: format!("Locked af executable not accessible: {}", path.display()),
    })?;
    if !meta.is_file() {
        return Err(AfInvokeError {
            code: "af_not_executable",
            message: format!("Locked af path is not a regular file: {}", path.display()),
        });
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return Err(AfInvokeError {
                code: "af_not_executable",
                message: format!("Locked af path is not executable: {}", path.display()),
            });
        }
    }
    Ok(())
}

fn read_tools_lock_af_path(lock_file: &Path) -> Result<PathBuf, AfInvokeError> {
    let raw = fs::read_to_string(lock_file).map_err(|err| AfInvokeError {
        code: if err.kind() == std::io::ErrorKind::NotFound {
            "tools_lock_missing"
        } else {
            "tools_lock_invalid"
        },
        message: format!("Failed to read {}: {err}", lock_file.display()),
    })?;
    let val: Value = serde_json::from_str(&raw).map_err(|err| AfInvokeError {
        code: "tools_lock_invalid",
        message: format!("Invalid JSON in {}: {err}", lock_file.display()),
    })?;
    if val.get("schema").and_then(Value::as_i64) != Some(1) {
        return Err(AfInvokeError {
            code: "tools_lock_invalid",
            message: format!(
                "tools.lock.json schema must equal 1 in {}",
                lock_file.display()
            ),
        });
    }
    let af_path_str = val
        .get("af")
        .and_then(|a| a.get("path"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AfInvokeError {
            code: "tools_lock_invalid",
            message: format!("Missing af.path in {}", lock_file.display()),
        })?;
    let af_path = PathBuf::from(af_path_str);
    verify_locked_executable(&af_path)?;
    Ok(af_path)
}

pub fn read_env_var_opt(
    name: &str,
    err_code: &'static str,
) -> Result<Option<String>, AfInvokeError> {
    match std::env::var(name) {
        Ok(val) => Ok(Some(val)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(AfInvokeError {
            code: err_code,
            message: format!("{name} contains invalid Unicode"),
        }),
    }
}

fn validate_state_root_path(raw: &str, label: &str) -> Result<PathBuf, AfInvokeError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AfInvokeError {
            code: "state_root_resolution_failed",
            message: format!("{label} must not be empty"),
        });
    }
    let p = PathBuf::from(trimmed);
    if !p.is_absolute() {
        return Err(AfInvokeError {
            code: "state_root_resolution_failed",
            message: format!("{label} must be an absolute path: {trimmed}"),
        });
    }
    Ok(p)
}

pub fn resolve_explicit_state_root_with_env(
    override_root: Option<&Path>,
    state_root_env: Option<&str>,
) -> Result<Option<PathBuf>, AfInvokeError> {
    if let Some(p) = override_root {
        let raw = p.to_str().ok_or_else(|| AfInvokeError {
            code: "state_root_resolution_failed",
            message: "stateRoot override must be valid UTF-8".to_string(),
        })?;
        return validate_state_root_path(raw, "stateRoot").map(Some);
    }
    if let Some(raw) = state_root_env {
        return validate_state_root_path(raw, "AGENT_FLOW_STATE_ROOT").map(Some);
    }
    Ok(None)
}

fn read_lockfile_if_present(
    home_dir: &Path,
    state_root_hint: Option<&Path>,
) -> Result<Option<PathBuf>, AfInvokeError> {
    let home_lock = home_dir.join("tools.lock.json");
    if fs::symlink_metadata(&home_lock).is_ok() {
        return read_tools_lock_af_path(&home_lock).map(Some);
    }
    if let Some(root) = state_root_hint {
        let root_lock = root.join("tools.lock.json");
        if fs::symlink_metadata(&root_lock).is_ok() {
            return read_tools_lock_af_path(&root_lock).map(Some);
        }
    }
    Ok(None)
}

pub fn resolve_af_executable_with_env(
    home_dir: &Path,
    state_root_hint: Option<&Path>,
    af_bin_env: Option<&str>,
    state_root_env: Option<&str>,
) -> Result<PathBuf, AfInvokeError> {
    let explicit_root = resolve_explicit_state_root_with_env(state_root_hint, state_root_env)?;
    let locked_exe = read_lockfile_if_present(home_dir, explicit_root.as_deref())?;
    if let Some(raw) = af_bin_env {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(AfInvokeError {
                code: "tools_lock_invalid",
                message: "AF_BIN must not be empty".to_string(),
            });
        }
        let candidate = PathBuf::from(trimmed);
        verify_locked_executable(&candidate)?;
        if let Some(ref locked) = locked_exe
            && &candidate != locked
        {
            return Err(AfInvokeError {
                code: "tools_lock_invalid",
                message: format!(
                    "AF_BIN ({}) does not match tools.lock.json ({})",
                    candidate.display(),
                    locked.display()
                ),
            });
        }
        return Ok(candidate);
    }
    if let Some(locked) = locked_exe {
        return Ok(locked);
    }
    Err(AfInvokeError {
        code: "tools_lock_missing",
        message: format!(
            "Missing tools.lock.json at {} and AF_BIN is not set",
            home_dir.join("tools.lock.json").display()
        ),
    })
}

pub fn resolve_af_executable(
    home_dir: &Path,
    state_root_hint: Option<&Path>,
) -> Result<PathBuf, AfInvokeError> {
    #[cfg(any(test, feature = "test-support"))]
    if state_root_hint.is_none()
        && let Some(test_root) = test_af_state_root_env(home_dir)
    {
        return resolve_af_executable_with_env(home_dir, state_root_hint, None, Some(&test_root));
    }
    let af_bin_env = read_env_var_opt("AF_BIN", "tools_lock_invalid")?;
    let state_root_env = read_env_var_opt("AGENT_FLOW_STATE_ROOT", "state_root_resolution_failed")?;
    resolve_af_executable_with_env(
        home_dir,
        state_root_hint,
        af_bin_env.as_deref(),
        state_root_env.as_deref(),
    )
}

async fn kill_and_reap_state_root_probe(child: &mut tokio::process::Child, pgid: Option<u32>) {
    #[cfg(unix)]
    if let Some(pgid) = pgid {
        let _ = crate::process_group::signal_process_group(pgid, "KILL");
    }
    #[cfg(not(unix))]
    let _ = pgid;
    let _ = child.start_kill();
    let _ = child.wait().await;
}

async fn read_state_root_stdout_bounded<R: tokio::io::AsyncRead + Unpin>(
    mut reader: R,
    max_bytes: usize,
) -> Result<(Vec<u8>, bool), std::io::Error> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = reader.read(&mut chunk).await?;
        if n == 0 {
            return Ok((buf, false));
        }
        let remaining = max_bytes.saturating_sub(buf.len());
        if n > remaining {
            buf.extend_from_slice(&chunk[..remaining]);
            return Ok((buf, true));
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

async fn probe_state_root_once(
    #[cfg(any(test, feature = "test-support"))] home_dir: &Path,
    af_exe: &Path,
    cwd: &Path,
    isolation_active: bool,
    timeout: Duration,
) -> Result<PathBuf, AfInvokeError> {
    let unresolved = |reason: String| AfInvokeError {
        code: "state_root_resolution_failed",
        message: format!(
            "Nara가 상태 저장 위치를 확인하지 못해 실행을 멈췄습니다. 까닭: {reason}. 잠시 뒤 다시 시도해 주세요."
        ),
    };
    let mut cmd = Command::new(af_exe);
    #[cfg(any(test, feature = "test-support"))]
    apply_test_af_exec_env(&mut cmd, Some(home_dir));
    cmd.arg("state-root")
        .current_dir(cwd)
        .env_remove("AF_HUMAN_SURFACE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    strip_publish_credential_env_with_isolation(&mut cmd, isolation_active);
    let mut child = cmd.spawn().map_err(|err| AfInvokeError {
        code: "af_invoke_failed",
        message: format!("Failed to invoke {}: {err}", af_exe.display()),
    })?;
    let pgid = child.id();
    let Some(stdout) = child.stdout.take() else {
        kill_and_reap_state_root_probe(&mut child, pgid).await;
        return Err(unresolved(
            "af state-root 표준 출력 파이프 열기 실패".to_string(),
        ));
    };
    let deadline = tokio::time::Instant::now() + timeout;
    let (stdout_bytes, truncated) = match tokio::time::timeout_at(
        deadline,
        read_state_root_stdout_bounded(stdout, STATE_ROOT_PROBE_MAX_OUTPUT_BYTES),
    )
    .await
    {
        Ok(Ok(pair)) => pair,
        Ok(Err(err)) => {
            kill_and_reap_state_root_probe(&mut child, pgid).await;
            return Err(unresolved(format!(
                "af state-root 실행 결과 읽기 실패({err})"
            )));
        }
        Err(_) => {
            kill_and_reap_state_root_probe(&mut child, pgid).await;
            return Err(unresolved(format!(
                "af state-root 응답 시간 초과({}초)",
                timeout.as_secs()
            )));
        }
    };
    if truncated {
        kill_and_reap_state_root_probe(&mut child, pgid).await;
        return Err(unresolved(format!(
            "af state-root 출력 크기 상한 초과({STATE_ROOT_PROBE_MAX_OUTPUT_BYTES}바이트)"
        )));
    }
    let status = match tokio::time::timeout_at(deadline, child.wait()).await {
        Ok(Ok(status)) => status,
        Ok(Err(err)) => {
            kill_and_reap_state_root_probe(&mut child, pgid).await;
            return Err(unresolved(format!(
                "af state-root 종료 상태 확인 실패({err})"
            )));
        }
        Err(_) => {
            kill_and_reap_state_root_probe(&mut child, pgid).await;
            return Err(unresolved(format!(
                "af state-root 응답 시간 초과({}초)",
                timeout.as_secs()
            )));
        }
    };
    if !status.success() {
        let reason = match status.code() {
            Some(code) => format!("종료 코드 {code}"),
            None => "신호로 종료됨".to_string(),
        };
        return Err(unresolved(format!("af state-root 실패({reason})")));
    }
    let text = String::from_utf8_lossy(&stdout_bytes);
    let val: Value = serde_json::from_str(text.trim())
        .map_err(|_| unresolved("af state-root 출력 JSON 해석 실패".to_string()))?;
    let resolved = val
        .get("resolved")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| unresolved("af state-root 출력에 resolved 경로 없음".to_string()))?;
    let p = PathBuf::from(resolved);
    if p.is_absolute() {
        Ok(p)
    } else {
        Err(unresolved(
            "af state-root가 절대 경로를 돌려주지 않음".to_string(),
        ))
    }
}

async fn probe_state_root_from_af(
    home_dir: &Path,
    cwd: &Path,
    af_bin_env: Option<&str>,
    state_root_env: Option<&str>,
    first_exe: &Path,
    isolation_active: bool,
) -> Result<PathBuf, AfInvokeError> {
    if let Ok(path) = probe_state_root_once(
        #[cfg(any(test, feature = "test-support"))]
        home_dir,
        first_exe,
        cwd,
        isolation_active,
        STATE_ROOT_PROBE_TIMEOUT,
    )
    .await
    {
        return Ok(path);
    }
    let retry_exe = resolve_af_executable_with_env(home_dir, None, af_bin_env, state_root_env)?;
    probe_state_root_once(
        #[cfg(any(test, feature = "test-support"))]
        home_dir,
        &retry_exe,
        cwd,
        isolation_active,
        STATE_ROOT_PROBE_TIMEOUT * 4,
    )
    .await
}

pub fn is_secret_start_refusal(code: Option<i32>, stdout: &str) -> bool {
    if code != Some(2) {
        return false;
    }
    serde_json::from_str::<Value>(stdout.trim())
        .ok()
        .and_then(|v| {
            v.get("refused")
                .and_then(Value::as_str)
                .map(ToString::to_string)
        })
        .as_deref()
        == Some("secret_shaped")
}

fn is_sensitive_cli_flag(flag: &str) -> bool {
    let lower = flag.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "--token"
            | "--auth-token"
            | "--api-key"
            | "--apikey"
            | "--secret"
            | "--password"
            | "--passwd"
            | "--passphrase"
            | "--credential"
    )
}

fn redact_cli_arg(arg: &str, prev_was_secret_flag: bool) -> String {
    if prev_was_secret_flag {
        return redacted_marker(arg);
    }
    if let Some((flag, val)) = arg.split_once('=')
        && flag.starts_with('-')
    {
        let key_name = flag.trim_start_matches('-').replace('-', "_");
        if is_sensitive_cli_flag(flag) || is_sensitive_json_key(&key_name) {
            return format!("{flag}={}", redacted_marker(val));
        }
    }
    let redacted = redact_text_secrets_untruncated_json(arg);
    if inspect_text_for_persistence(&redacted) != SecretVerdict::Clean {
        return redacted_marker(arg);
    }
    redacted
}

fn redact_cli_argv(
    argv: &[String],
    code: Option<i32>,
    stdout: &str,
    publish_credential: Option<&PublishCredentialHandle>,
) -> Vec<String> {
    if resolve_af_verb(argv) == Some("start") && is_secret_start_refusal(code, stdout) {
        return vec!["start".to_string(), "[redacted]".to_string()];
    }
    let mut out = Vec::with_capacity(argv.len());
    let mut prev_secret_flag = false;
    for arg in argv {
        let redacted = redact_cli_arg(arg, prev_secret_flag);
        out.push(match publish_credential {
            Some(cred) => cred.redact(&redacted),
            None => redacted,
        });
        prev_secret_flag = is_sensitive_cli_flag(arg);
    }
    out
}

pub fn append_af_call_audit(
    opts: &AfInvokeOptions<'_>,
    exe: &str,
    code: Option<i32>,
    stdout: &str,
) -> Result<(), AfInvokeError> {
    append_af_call_audit_with_limit(opts, exe, code, stdout, AF_CALLS_LOG_MAX_BYTES)
}

fn read_existing_audit_last_seq(log_path: &Path) -> Result<u64, AfInvokeError> {
    let raw = fs::read_to_string(log_path).map_err(|err| AfInvokeError {
        code: "af_audit_log_failed",
        message: format!("Failed to read {}: {err}", log_path.display()),
    })?;
    let mut line_count = 0u64;
    let mut max_seq = 0u64;
    for line in raw.lines().filter(|l| !l.trim().is_empty()) {
        line_count += 1;
        if let Ok(val) = serde_json::from_str::<Value>(line)
            && let Some(seq) = val.get("seq").and_then(Value::as_u64)
            && seq > max_seq
        {
            max_seq = seq;
        }
    }
    Ok(max_seq.max(line_count))
}

pub fn append_af_call_audit_with_limit(
    opts: &AfInvokeOptions<'_>,
    exe: &str,
    code: Option<i32>,
    stdout: &str,
    max_bytes: u64,
) -> Result<(), AfInvokeError> {
    let state_lock = AF_CALLS_LOG_STATE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut states = state_lock.lock().map_err(|_| AfInvokeError {
        code: "af_audit_log_failed",
        message: "af-calls.jsonl mutex poisoned".to_string(),
    })?;
    let log_path = opts.home_dir.join("af-calls.jsonl");
    if let Some(parent) = log_path.parent() {
        fs::create_dir_all(parent).map_err(|err| AfInvokeError {
            code: "af_audit_log_failed",
            message: format!("Failed to create {}: {err}", parent.display()),
        })?;
    }
    let (mut current_len, last_seq) = match fs::metadata(&log_path) {
        Ok(meta) => {
            if meta.is_dir() {
                return Err(AfInvokeError {
                    code: "af_audit_log_failed",
                    message: format!("{} is a directory", log_path.display()),
                });
            }
            let len = meta.len();
            let seq = match states.get(&log_path) {
                Some(cached) if cached.last_len == len => cached.last_seq,
                _ => read_existing_audit_last_seq(&log_path)?,
            };
            (len, seq)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let rotated = opts.home_dir.join("af-calls.jsonl.1");
            let backup_seq = match fs::metadata(&rotated) {
                Ok(meta) if meta.is_file() => read_existing_audit_last_seq(&rotated)?,
                _ => 0,
            };
            (0, backup_seq)
        }
        Err(err) => {
            return Err(AfInvokeError {
                code: "af_audit_log_failed",
                message: format!("Failed to stat {}: {err}", log_path.display()),
            });
        }
    };
    let seq = last_seq + 1;
    let redacted_argv = redact_cli_argv(opts.argv, code, stdout, opts.publish_credential);
    let mut redacted_exe = redact_text_secrets_untruncated_json(exe);
    if inspect_text_for_persistence(&redacted_exe) != SecretVerdict::Clean {
        redacted_exe = redacted_marker(exe);
    }
    if let Some(cred) = opts.publish_credential {
        redacted_exe = cred.redact(&redacted_exe);
    }
    let entry = json!({
        "seq": seq,
        "kind": opts.kind.as_str(),
        "argv": redacted_argv,
        "exe": redacted_exe,
        "code": code,
        "human": opts.human,
    });
    let mut line = serde_json::to_string(&entry).map_err(|err| AfInvokeError {
        code: "af_audit_log_failed",
        message: format!("Failed to serialize af-calls.jsonl entry: {err}"),
    })?;
    line.push('\n');
    let line_len = line.len() as u64;
    if current_len > 0 && max_bytes > 0 && current_len.saturating_add(line_len) > max_bytes {
        let rotated = opts.home_dir.join("af-calls.jsonl.1");
        fs::rename(&log_path, &rotated).map_err(|err| AfInvokeError {
            code: "af_audit_log_failed",
            message: format!("Failed to rotate {}: {err}", log_path.display()),
        })?;
        current_len = 0;
    }
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|err| AfInvokeError {
            code: "af_audit_log_failed",
            message: format!("Failed to open {}: {err}", log_path.display()),
        })?;
    f.write_all(line.as_bytes()).map_err(|err| AfInvokeError {
        code: "af_audit_log_failed",
        message: format!("Failed to write {}: {err}", log_path.display()),
    })?;
    states.insert(
        log_path,
        AfAuditLogState {
            last_seq: seq,
            last_len: current_len + line_len,
        },
    );
    Ok(())
}

pub fn default_xdg_af_state_root_if_locked_from(
    xdg_state_home: Option<&str>,
    user_home: Option<&str>,
) -> Option<String> {
    let base = xdg_state_home
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|p| p.join("agent-flow"))
        .or_else(|| {
            user_home
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(".local").join("state").join("agent-flow"))
        })?;
    fs::symlink_metadata(base.join("tools.lock.json"))
        .ok()
        .map(|_| base.display().to_string())
}

pub fn default_xdg_af_state_root_if_locked() -> Option<String> {
    let xdg = std::env::var("XDG_STATE_HOME").ok();
    let home = std::env::var("HOME").ok();
    default_xdg_af_state_root_if_locked_from(xdg.as_deref(), home.as_deref())
}

pub fn resolve_af_executable_with_default_xdg(
    home_dir: &Path,
    state_root_hint: Option<&Path>,
) -> Result<PathBuf, AfInvokeError> {
    #[cfg(any(test, feature = "test-support"))]
    if state_root_hint.is_none()
        && let Some(test_root) = test_af_state_root_env(home_dir)
    {
        return resolve_af_executable_with_env(home_dir, state_root_hint, None, Some(&test_root));
    }
    let af_bin_env = read_env_var_opt("AF_BIN", "tools_lock_invalid")?;
    let state_root_env = read_env_var_opt("AGENT_FLOW_STATE_ROOT", "state_root_resolution_failed")?;
    let effective_state_root_env = if state_root_hint.is_none()
        && state_root_env.is_none()
        && af_bin_env.is_none()
        && fs::symlink_metadata(home_dir.join("tools.lock.json")).is_err()
    {
        default_xdg_af_state_root_if_locked()
    } else {
        state_root_env
    };
    resolve_af_executable_with_env(
        home_dir,
        state_root_hint,
        af_bin_env.as_deref(),
        effective_state_root_env.as_deref(),
    )
}

pub fn read_effective_af_state_root(_home_dir: &Path) -> Option<String> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(test_root) = test_af_state_root_env(_home_dir) {
        return Some(test_root);
    }
    std::env::var("AGENT_FLOW_STATE_ROOT")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn read_effective_af_env(
    home_dir: &Path,
    state_root_override: Option<&Path>,
) -> Result<(Option<String>, Option<String>), AfInvokeError> {
    #[cfg(any(test, feature = "test-support"))]
    if state_root_override.is_none()
        && let Some(test_root) = test_af_state_root_env(home_dir)
    {
        return Ok((None, Some(test_root)));
    }
    let af_bin_env = read_env_var_opt("AF_BIN", "tools_lock_invalid")?;
    let state_root_env = read_env_var_opt("AGENT_FLOW_STATE_ROOT", "state_root_resolution_failed")?;
    let effective_state_root_env = if state_root_override.is_none()
        && state_root_env.is_none()
        && af_bin_env.is_none()
        && fs::symlink_metadata(home_dir.join("tools.lock.json")).is_err()
    {
        default_xdg_af_state_root_if_locked()
    } else {
        state_root_env
    };
    Ok((af_bin_env, effective_state_root_env))
}

pub async fn resolve_af_launch_for_probe_with_env(
    home_dir: &Path,
    cwd: &Path,
    state_root_override: Option<&Path>,
    af_bin_env: Option<&str>,
    state_root_env: Option<&str>,
    isolation_active: bool,
) -> Result<(PathBuf, Option<PathBuf>), AfInvokeError> {
    let launch = resolve_af_launch(
        home_dir,
        cwd,
        state_root_override,
        af_bin_env,
        state_root_env,
        isolation_active,
    )
    .await?;
    Ok((launch.exe_path, launch.state_root))
}

pub async fn resolve_af_launch_for_probe(
    home_dir: &Path,
    cwd: &Path,
    state_root_override: Option<&Path>,
    isolation_active: bool,
) -> Result<(PathBuf, Option<PathBuf>), AfInvokeError> {
    let (af_bin_env, effective_state_root_env) =
        read_effective_af_env(home_dir, state_root_override)?;
    resolve_af_launch_for_probe_with_env(
        home_dir,
        cwd,
        state_root_override,
        af_bin_env.as_deref(),
        effective_state_root_env.as_deref(),
        isolation_active,
    )
    .await
}

pub struct AfLaunch {
    pub exe_path: PathBuf,
    pub state_root: Option<PathBuf>,
}

pub async fn resolve_af_launch(
    home_dir: &Path,
    cwd: &Path,
    state_root_override: Option<&Path>,
    af_bin_env: Option<&str>,
    state_root_env: Option<&str>,
    isolation_active: bool,
) -> Result<AfLaunch, AfInvokeError> {
    let explicit_root = resolve_explicit_state_root_with_env(state_root_override, state_root_env)?;
    let mut exe_path = resolve_af_executable_with_env(
        home_dir,
        explicit_root.as_deref(),
        af_bin_env,
        state_root_env,
    )?;
    let state_root = match explicit_root {
        Some(r) => Some(r),
        None => {
            let probed = probe_state_root_from_af(
                home_dir,
                cwd,
                af_bin_env,
                state_root_env,
                &exe_path,
                isolation_active,
            )
            .await?;
            exe_path = resolve_af_executable_with_env(
                home_dir,
                Some(&probed),
                af_bin_env,
                state_root_env,
            )?;
            Some(probed)
        }
    };
    Ok(AfLaunch {
        exe_path,
        state_root,
    })
}

pub async fn invoke_af_with_env(
    opts: AfInvokeOptions<'_>,
    af_bin_env: Option<&str>,
    state_root_env: Option<&str>,
) -> Result<AfInvokeResult, AfInvokeError> {
    let launch = resolve_af_launch(
        opts.home_dir,
        opts.cwd,
        opts.state_root_override,
        af_bin_env,
        state_root_env,
        opts.publish_credential.is_some(),
    )
    .await?;
    run_af_with_launch(opts, launch, None).await
}

pub async fn run_af_with_launch(
    opts: AfInvokeOptions<'_>,
    launch: AfLaunch,
    stdin_bytes: Option<&[u8]>,
) -> Result<AfInvokeResult, AfInvokeError> {
    let publish_credential = opts.publish_credential;
    let AfLaunch {
        exe_path,
        state_root,
    } = launch;
    let exe_str = exe_path.display().to_string();

    let mut cmd = Command::new(&exe_path);
    #[cfg(any(test, feature = "test-support"))]
    apply_test_af_exec_env(&mut cmd, Some(opts.home_dir));
    cmd.args(opts.argv)
        .current_dir(opts.cwd)
        .stdin(if stdin_bytes.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    strip_publish_credential_env_with_isolation(&mut cmd, publish_credential.is_some());
    if let Some(ref root) = state_root {
        cmd.env("AGENT_FLOW_STATE_ROOT", root);
    }
    if opts.human {
        cmd.env("AF_HUMAN_SURFACE", "1");
    } else {
        cmd.env_remove("AF_HUMAN_SURFACE");
    }
    if is_publish_af_call(opts.kind, opts.argv)
        && let Some(cred) = publish_credential
    {
        cred.apply_to_command(&mut cmd);
    }

    let mut child = cmd.spawn().map_err(|err| AfInvokeError {
        code: "af_invoke_failed",
        message: redact_error_message(
            format!("Failed to invoke {exe_str}: {err}"),
            publish_credential,
        ),
    })?;

    let stdin_task = if let Some(payload) = stdin_bytes {
        let mut stdin_pipe = child.stdin.take();
        let owned = payload.to_vec();
        Some(tokio::spawn(async move {
            if let Some(ref mut pipe) = stdin_pipe {
                let _ = pipe.write_all(&owned).await;
                let _ = pipe.shutdown().await;
            }
        }))
    } else {
        None
    };

    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let stdout_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(ref mut pipe) = stdout_pipe {
            let _ = pipe.read_to_end(&mut buf).await;
        }
        String::from_utf8_lossy(&buf).into_owned()
    });
    let stderr_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(ref mut pipe) = stderr_pipe {
            let _ = pipe.read_to_end(&mut buf).await;
        }
        String::from_utf8_lossy(&buf).into_owned()
    });

    let timeout_dur = opts
        .timeout_override
        .unwrap_or_else(|| default_af_timeout(opts.kind, opts.argv));
    let kill_grace = opts.kill_grace_override.unwrap_or(AF_KILL_GRACE);

    let (code, timed_out) = match tokio::time::timeout(timeout_dur, child.wait()).await {
        Ok(Ok(status)) => (status.code(), false),
        Ok(Err(err)) => {
            return Err(AfInvokeError {
                code: "af_invoke_failed",
                message: redact_error_message(
                    format!("af process error: {err}"),
                    publish_credential,
                ),
            });
        }
        Err(_) => {
            if let Some(pid) = child.id() {
                let _ = Command::new("kill")
                    .args(["-TERM", &pid.to_string()])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .await;
            }
            match tokio::time::timeout(kill_grace, child.wait()).await {
                Ok(Ok(status)) => (status.code(), true),
                _ => {
                    let _ = child.kill().await;
                    let status = child.wait().await.ok();
                    (status.and_then(|s| s.code()), true)
                }
            }
        }
    };

    if let Some(task) = stdin_task {
        let _ = task.await;
    }
    let raw_stdout = stdout_task.await.unwrap_or_default();
    let raw_stderr = if timed_out {
        let collected = stderr_task.await.unwrap_or_default();
        if collected.is_empty() {
            "Timed out".to_string()
        } else {
            collected
        }
    } else {
        stderr_task.await.unwrap_or_default()
    };
    let (stdout, stderr) = match publish_credential {
        Some(cred) => (cred.redact(&raw_stdout), cred.redact(&raw_stderr)),
        None => (raw_stdout, raw_stderr),
    };

    append_af_call_audit(&opts, &exe_str, code, &stdout)?;

    Ok(AfInvokeResult {
        code,
        stdout,
        stderr,
        timed_out,
        exe: exe_str,
    })
}

pub fn redact_error_message(
    message: String,
    publish_credential: Option<&PublishCredentialHandle>,
) -> String {
    match publish_credential {
        Some(cred) => cred.redact(&message),
        None => message,
    }
}

pub async fn invoke_af_with_options(
    opts: AfInvokeOptions<'_>,
) -> Result<AfInvokeResult, AfInvokeError> {
    invoke_af_with_options_and_stdin(opts, None).await
}

pub async fn invoke_af_with_options_and_stdin(
    opts: AfInvokeOptions<'_>,
    stdin_bytes: Option<&[u8]>,
) -> Result<AfInvokeResult, AfInvokeError> {
    let _start = track_start(opts.argv);
    let (af_bin_env, effective_state_root_env) =
        read_effective_af_env(opts.home_dir, opts.state_root_override)?;
    let launch = resolve_af_launch(
        opts.home_dir,
        opts.cwd,
        opts.state_root_override,
        af_bin_env.as_deref(),
        effective_state_root_env.as_deref(),
        opts.publish_credential.is_some(),
    )
    .await?;
    run_af_with_launch(opts, launch, stdin_bytes).await
}

pub fn extract_explicit_flag_value<'a>(argv: &'a [String], flag: &str) -> Option<&'a str> {
    let prefix = format!("{flag}=");
    let mut iter = argv.iter();
    while let Some(arg) = iter.next() {
        if arg == "--exec-arg" && flag != "--exec-arg" {
            let _ = iter.next();
            continue;
        }
        if arg == flag {
            return iter.next().map(String::as_str);
        }
        if let Some(rest) = arg.strip_prefix(&prefix) {
            return Some(rest);
        }
    }
    None
}

static STARTS_IN_FLIGHT: LazyLock<Mutex<BTreeMap<String, usize>>> = LazyLock::new(Mutex::default);

/// Marks one `af start` of this process as running until it is dropped.
pub struct StartInFlight(String);

impl Drop for StartInFlight {
    fn drop(&mut self) {
        let mut starts = STARTS_IN_FLIGHT
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(calls) = starts.get_mut(&self.0) {
            *calls -= 1;
            if *calls == 0 {
                starts.remove(&self.0);
            }
        }
    }
}

/// Records an `af start` call by its request id so the queue does not call the same request at the same time.
pub fn track_start(argv: &[String]) -> Option<StartInFlight> {
    if argv.first().map(String::as_str) != Some("start") {
        return None;
    }
    let request_id = extract_explicit_flag_value(argv, "--request-id")?.to_string();
    *STARTS_IN_FLIGHT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(request_id.clone())
        .or_default() += 1;
    Some(StartInFlight(request_id))
}

pub fn is_in_flight(request_id: &str) -> bool {
    STARTS_IN_FLIGHT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains_key(request_id)
}

pub fn claim_start(request_id: &str) -> Option<StartInFlight> {
    let mut starts = STARTS_IN_FLIGHT
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if starts.contains_key(request_id) {
        return None;
    }
    starts.insert(request_id.to_string(), 1);
    Some(StartInFlight(request_id.to_string()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeExecRole {
    Worker,
    Pm,
    Orchestrator,
}

impl ScopeExecRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Worker => "worker",
            Self::Pm => "pm",
            Self::Orchestrator => "orchestrator",
        }
    }
}

pub fn role_scope_exec_argv(
    role: ScopeExecRole,
    project: &str,
    status_file: Option<&Path>,
    argv: &[String],
) -> Option<Vec<String>> {
    if role == ScopeExecRole::Worker {
        return None;
    }
    let bad_value =
        |v: &str| v.trim().is_empty() || v.starts_with('-') || v.chars().any(char::is_control);
    if bad_value(project) {
        return None;
    }
    if status_file.is_some_and(|f| bad_value(&f.display().to_string())) {
        return None;
    }
    let program = argv.first()?;
    if program.trim().is_empty() || program.starts_with('-') {
        return None;
    }
    let mut out: Vec<String> = [
        "scope",
        "exec",
        "--role",
        role.as_str(),
        "--project",
        project,
    ]
    .into_iter()
    .map(ToString::to_string)
    .collect();
    if let Some(status_file) = status_file {
        out.push("--status-file".to_string());
        out.push(status_file.display().to_string());
    }
    out.push("--".to_string());
    out.extend(argv.iter().cloned());
    Some(out)
}
