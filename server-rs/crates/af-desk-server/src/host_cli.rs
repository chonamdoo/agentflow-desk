use std::fmt::Write as _;
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::DbError;
use af_desk_db::migrate::refuse_unknown_migrations;
use af_desk_db::write::{
    LegacyServerRollbackPlan, confirm_install_origin_recovery_offline,
    execute_legacy_server_rollback_offline, inspect_install_origin_recovery_offline,
    inspect_legacy_server_rollback_offline, verify_legacy_server_rollback_offline,
};
use af_protocol::host_mode::EXIT_UNKNOWN_MIGRATIONS;
use bytes::Bytes;
use http::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HOST};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::net::TcpStream;

use crate::config::{
    AFDESK_HOME_ENV_VAR, CODEDEN_HOME_ENV_VAR, DEFAULT_HOST_MODE_FILE, HEADLESS_HOST_ENV_VAR,
    HOST_MODE_FILE_ENV_VAR, HostMode, TOKEN_ENV_VAR, parse_env_bool_flag, paths_refer_to_same_dir,
    resolve_user_home_resolution, trim_ecma_whitespace,
};
use crate::host_adopt::{
    AdoptGlobalHold, AdoptRestoredHostOptions, AdoptRestoredHostResult, HostAdoptError,
    OfflineBackupRestoreOptions, QaAdoptSanitizationReport, adopt_restored_host,
    resolve_adopt_lock_home, restore_backup_offline,
};
use crate::lock::{DeskServerLock, is_pid_alive};
use crate::routes_batch2::af_cli::{AfCallKind, AfInvokeOptions, invoke_af_with_options};

pub const DEFAULT_PORT: u16 = 4317;
pub const DEFAULT_HOSTCTL_BIN: &str = "/usr/local/sbin/afdesk-hostctl";
pub const AFDESK_HOSTCTL_BIN_ENV: &str = "AFDESK_HOSTCTL_BIN";
pub const DESKTOP_ATTACH_SCOPE: &str = "desktop:attach";

const DESK_SERVER_LOCK_FILENAME: &str = "desk.server.lock";
const SERVER_JSON_FILENAME: &str = "server.json";
const INSTALL_TOKEN_FILENAME: &str = "install-token";
const STATUS_TIMEOUT: Duration = Duration::from_secs(5);
const ISSUE_TIMEOUT: Duration = Duration::from_secs(10);
const HOSTCTL_TIMEOUT: Duration = Duration::from_secs(30);

const ROOT_HELP: &str = "\
Usage:
  af-desk-host host <status|resume|adopt|restore|check-db|prepare-legacy-rollback|confirm-install-origin> [options]
  af-desk-host session issue [options]

Run \"af-desk-host host help\" or \"af-desk-host session help\" for details.
";

const HOST_HELP: &str = "\
Usage:
  af-desk-host host status [--json] [--home <dir>] [--mode-file <path>]
  af-desk-host host resume [--json] [--home <dir>] [--mode-file <path>]
  af-desk-host host adopt --original-retired <instanceId> [--json] [--home <dir>] [--lock-home <dir>]
  af-desk-host host adopt --commit [--json] [--home <dir>] [--lock-home <dir>]
  af-desk-host host restore --backup <fileName|path> [--json] [--home <dir>] [--lock-home <dir>]
  af-desk-host host check-db --migrations-dir <dir> [--home <dir>]
  af-desk-host host prepare-legacy-rollback [--inspect | --verify-only | --plan-json <json>] [--json] [--home <dir>] [--lock-home <dir>]
  af-desk-host host confirm-install-origin (--inspect | --confirm) [--expected-generation <n>] [--json] [--home <dir>] [--lock-home <dir>]

Options:
  --json                         Print JSON output
  --commit                       Finalize adoption (sanitize DB, reissue tokens, transition to boot-hold)
  --original-retired <id>        Record retired original instance ID before entering adopting mode
  --backup <fileName|path>       Backup file name under <home>/backups or explicit SQLite backup path
  --migrations-dir <dir>         Migrations of the release to compare with <home>/agentflow.db (exit 78 when the database is newer)
  --inspect                      Inspect recovery or rollback state without modifying DB or settings
  --confirm                      Confirm unknown installation origin recovery as owner_confirmed (sets auto_resume/unset to manual, closes pending reservations)
  --expected-generation <n>      Fail if current settings generation does not match <n>
  --verify-only                  Verify an already prepared legacy rollback record and settings.json
  --plan-json <json>             Apply a previously inspected rollback plan after DB restore
  --mode-file <path>             Override host mode file path (default /run/afdesk/mode)
  --hostctl <path>               Override afdesk-hostctl binary path
  --url <baseUrl>                Override local loopback Nara server URL
  --token-file <path>            Read local install token from file instead of <home>/install-token
  --lock-home <dir>              Override server lock directory (default AFDESK_LOCK_HOME or --home)
  --home <dir>                   Data directory
";

const SESSION_HELP: &str = "\
Usage:
  af-desk-host session issue [--scope desktop:attach] [--json] [--home <dir>] [--port <n>]

Options:
  --scope <scope>      Session scope to issue (default/supported: desktop:attach)
  --json               Print JSON output ({ code, instanceId, version, expiresAt })
  --home <dir>         Data directory
  --port <n>           Local server port (default 4317)
  --url <baseUrl>      Override local loopback server URL
  --token-file <path>  Read local install token from file instead of <home>/install-token
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl CliOutput {
    fn ok(stdout: String) -> Self {
        Self {
            exit_code: 0,
            stdout,
            stderr: String::new(),
        }
    }

    fn err(exit_code: i32, stderr: impl Into<String>) -> Self {
        let mut msg = stderr.into();
        if !msg.ends_with('\n') {
            msg.push('\n');
        }
        Self {
            exit_code,
            stdout: String::new(),
            stderr: msg,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostctlAction {
    Resume,
    AdoptBegin { original_retired: Option<String> },
    AdoptCommit,
}

pub type HostctlFn = Arc<dyn Fn(HostctlAction) -> Result<(), String> + Send + Sync>;
pub type GlobalHoldReader = Box<
    dyn Fn(&Path) -> Pin<Box<dyn Future<Output = Result<Option<AdoptGlobalHold>, String>> + Send>>
        + Send
        + Sync,
>;
pub type AdoptHostFn = Box<
    dyn Fn(AdoptRestoredHostOptions) -> Result<AdoptRestoredHostResult, HostAdoptError>
        + Send
        + Sync,
>;

#[derive(Default)]
pub struct CliDeps {
    pub run_hostctl: Option<HostctlFn>,
    pub read_global_hold: Option<GlobalHoldReader>,
    pub adopt_host: Option<AdoptHostFn>,
    pub headless_host: Option<bool>,
    pub skip_server_discovery: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostStatusOutput {
    pub mode: HostMode,
    pub headless_host: bool,
    pub can_resume: bool,
    pub instance_id: Option<String>,
    pub server_running: bool,
    pub mode_file: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceIssueRequest {
    pub scope: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceIssueResponse {
    pub code: String,
    pub instance_id: String,
    pub version: String,
    pub expires_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_mode: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LiveHostStatusResponse {
    mode: HostMode,
    headless_host: bool,
    can_resume: bool,
    instance_id: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LiveHostResumeResponse {
    ok: bool,
    mode: HostMode,
    restarting: bool,
}

#[derive(Debug, Deserialize)]
struct ServerLockFile {
    pid: Option<u32>,
    port: Option<u16>,
}

#[derive(Debug, Default)]
struct ParsedArgs {
    positionals: Vec<String>,
    json: bool,
    commit: bool,
    inspect: bool,
    confirm: bool,
    expected_generation: Option<u64>,
    verify_only: bool,
    plan_json: Option<String>,
    original_retired: Option<String>,
    backup: Option<String>,
    migrations_dir: Option<PathBuf>,
    mode_file: Option<PathBuf>,
    hostctl_bin: Option<String>,
    url: Option<String>,
    port: Option<String>,
    token_file: Option<PathBuf>,
    lock_home: Option<PathBuf>,
    home: Option<PathBuf>,
    scope: Option<String>,
    help: bool,
}

enum ResolvedToken {
    Found(String),
    Missing(PathBuf),
    ReadError { path: PathBuf, detail: String },
}

enum LiveStatusProbe {
    Ok(LiveHostStatusResponse),
    Unreachable(String),
    ProtocolOrAuthError {
        status: Option<StatusCode>,
        detail: String,
    },
}

pub async fn run_from_args(args: Vec<String>) -> CliOutput {
    execute(&args, &CliDeps::default()).await
}

pub async fn execute(args: &[String], deps: &CliDeps) -> CliOutput {
    let parsed = match parse_args(args) {
        Ok(p) => p,
        Err(msg) => return CliOutput::err(2, msg),
    };

    if parsed.help && parsed.positionals.is_empty() {
        return CliOutput::ok(ROOT_HELP.to_string());
    }

    let Some(group) = parsed.positionals.first().map(String::as_str) else {
        return CliOutput::ok(ROOT_HELP.to_string());
    };

    if group == "help" {
        return CliOutput::ok(ROOT_HELP.to_string());
    }

    let home = resolve_home_dir(parsed.home.as_deref());
    let rest = &parsed.positionals[1..];

    match group {
        "host" => handle_host_command(&home, rest, &parsed, deps).await,
        "session" => handle_session_command(&home, rest, &parsed, deps).await,
        other => CliOutput::err(2, format!("Unknown command \"{other}\".\n\n{ROOT_HELP}")),
    }
}

fn parse_args(args: &[String]) -> Result<ParsedArgs, String> {
    let mut parsed = ParsedArgs::default();
    let mut idx = 0usize;
    while idx < args.len() {
        let arg = args[idx].as_str();
        match arg {
            "-h" | "--help" => parsed.help = true,
            "--json" => parsed.json = true,
            "--commit" => parsed.commit = true,
            "--inspect" => parsed.inspect = true,
            "--confirm" => parsed.confirm = true,
            "--expected-generation" => {
                let raw = next_flag_value(args, &mut idx, arg)?;
                let value = raw
                    .trim()
                    .parse::<u64>()
                    .map_err(|_| "Invalid value for --expected-generation.".to_string())?;
                parsed.expected_generation = Some(value);
            }
            "--verify-only" => parsed.verify_only = true,
            "--plan-json" => {
                let raw = next_flag_value(args, &mut idx, arg)?;
                if raw.trim().is_empty() {
                    return Err("Missing value for --plan-json.".to_string());
                }
                parsed.plan_json = Some(raw);
            }
            "--original-retired" => {
                parsed.original_retired = Some(next_flag_value(args, &mut idx, arg)?);
            }
            "--backup" => {
                let raw = next_flag_value(args, &mut idx, arg)?;
                if raw.trim().is_empty() {
                    return Err("Missing value for --backup.".to_string());
                }
                parsed.backup = Some(raw);
            }
            "--migrations-dir" => {
                let raw = next_flag_value(args, &mut idx, arg)?;
                if raw.trim().is_empty() {
                    return Err("Missing value for --migrations-dir.".to_string());
                }
                parsed.migrations_dir = Some(PathBuf::from(raw));
            }
            "--mode-file" => {
                parsed.mode_file = Some(PathBuf::from(next_flag_value(args, &mut idx, arg)?));
            }
            "--hostctl" => {
                parsed.hostctl_bin = Some(next_flag_value(args, &mut idx, arg)?);
            }
            "--url" => {
                parsed.url = Some(next_flag_value(args, &mut idx, arg)?);
            }
            "--port" => {
                parsed.port = Some(next_flag_value(args, &mut idx, arg)?);
            }
            "--token-file" => {
                let raw = next_flag_value(args, &mut idx, arg)?;
                if raw.trim().is_empty() {
                    return Err("Missing value for --token-file.".to_string());
                }
                parsed.token_file = Some(PathBuf::from(raw));
            }
            "--lock-home" => {
                let raw = next_flag_value(args, &mut idx, arg)?;
                if raw.trim().is_empty() {
                    return Err("Missing value for --lock-home.".to_string());
                }
                parsed.lock_home = Some(PathBuf::from(raw));
            }
            "--home" => {
                let raw = next_flag_value(args, &mut idx, arg)?;
                if raw.trim().is_empty() {
                    return Err("Missing value for --home.".to_string());
                }
                parsed.home = Some(PathBuf::from(raw));
            }
            "--scope" => {
                parsed.scope = Some(next_flag_value(args, &mut idx, arg)?);
            }
            other if other.starts_with('-') => {
                return Err(format!("Unknown flag \"{other}\"."));
            }
            positional => parsed.positionals.push(positional.to_string()),
        }
        idx += 1;
    }
    Ok(parsed)
}

fn next_flag_value(args: &[String], idx: &mut usize, flag: &str) -> Result<String, String> {
    let next_idx = *idx + 1;
    if next_idx >= args.len() {
        return Err(format!("Missing value for {flag}."));
    }
    *idx = next_idx;
    Ok(args[next_idx].clone())
}

fn resolve_home_dir(explicit: Option<&Path>) -> PathBuf {
    if let Some(dir) = explicit
        && !dir.as_os_str().is_empty()
    {
        return dir.to_path_buf();
    }
    for env_key in [AFDESK_HOME_ENV_VAR, CODEDEN_HOME_ENV_VAR] {
        if let Ok(val) = std::env::var(env_key) {
            let trimmed = trim_ecma_whitespace(&val);
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
    }
    let res = resolve_user_home_resolution();
    if let Some(user_home) = res.dirs.first() {
        return user_home.join(".agentflow-desk");
    }
    PathBuf::from(".agentflow-desk")
}

fn resolve_mode_file(explicit: Option<&Path>) -> PathBuf {
    if let Some(path) = explicit
        && !path.as_os_str().is_empty()
    {
        return path.to_path_buf();
    }
    if let Ok(env_val) = std::env::var(HOST_MODE_FILE_ENV_VAR) {
        let trimmed = trim_ecma_whitespace(&env_val);
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    PathBuf::from(DEFAULT_HOST_MODE_FILE)
}

fn resolve_hostctl_bin(explicit: Option<&str>) -> String {
    if let Some(bin) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return bin.to_string();
    }
    if let Ok(env_bin) = std::env::var(AFDESK_HOSTCTL_BIN_ENV) {
        let trimmed = env_bin.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    DEFAULT_HOSTCTL_BIN.to_string()
}

fn resolve_install_token(home: &Path, token_file: Option<&Path>) -> ResolvedToken {
    if let Some(path) = token_file {
        return match fs::read_to_string(path) {
            Ok(raw) => {
                let trimmed = trim_ecma_whitespace(&raw);
                if trimmed.is_empty() {
                    ResolvedToken::ReadError {
                        path: path.to_path_buf(),
                        detail: "token file is empty".to_string(),
                    }
                } else {
                    ResolvedToken::Found(trimmed.to_string())
                }
            }
            Err(err) => ResolvedToken::ReadError {
                path: path.to_path_buf(),
                detail: err.to_string(),
            },
        };
    }
    if let Ok(env_tok) = std::env::var(TOKEN_ENV_VAR) {
        let trimmed = trim_ecma_whitespace(&env_tok);
        if !trimmed.is_empty() {
            return ResolvedToken::Found(trimmed.to_string());
        }
    }
    let default_path = home.join(INSTALL_TOKEN_FILENAME);
    match fs::read_to_string(&default_path) {
        Ok(raw) => {
            let trimmed = trim_ecma_whitespace(&raw);
            if trimmed.is_empty() {
                ResolvedToken::Missing(default_path)
            } else {
                ResolvedToken::Found(trimmed.to_string())
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            ResolvedToken::Missing(default_path)
        }
        Err(err) => ResolvedToken::ReadError {
            path: default_path,
            detail: err.to_string(),
        },
    }
}

pub fn scrub_secret(text: &str, secret: Option<&str>) -> String {
    match secret {
        Some(s) if !s.is_empty() => text.replace(s, "[REDACTED]"),
        _ => text.to_string(),
    }
}

#[derive(Debug, Clone)]
struct LoopbackTarget {
    host_header: String,
    connect_host: String,
    port: u16,
    origin: String,
}

fn parse_loopback_base_url(raw: &str) -> Option<LoopbackTarget> {
    let parsed = url::Url::parse(raw).ok()?;
    if parsed.scheme() != "http" {
        return None;
    }
    let host_str = parsed.host_str()?;
    let lower = host_str.to_ascii_lowercase();
    let (connect_host, host_display) = match lower.as_str() {
        "127.0.0.1" => ("127.0.0.1", "127.0.0.1"),
        "localhost" => ("127.0.0.1", "localhost"),
        "::1" | "[::1]" => ("::1", "[::1]"),
        _ => return None,
    };
    let port = parsed.port_or_known_default()?;
    Some(LoopbackTarget {
        host_header: format!("{host_display}:{port}"),
        connect_host: connect_host.to_string(),
        port,
        origin: format!("http://{host_display}:{port}"),
    })
}

fn read_mode_from_file(path: &Path) -> Result<HostMode, String> {
    let raw = fs::read_to_string(path).map_err(|err| {
        format!(
            "Failed to read host mode file \"{}\": {err}",
            path.display()
        )
    })?;
    let trimmed = trim_ecma_whitespace(&raw);
    HostMode::from_str(trimmed).map_err(|_| {
        format!(
            "Invalid host mode \"{trimmed}\" in \"{}\"; expected one of normal, boot-hold, quarantine, adopting",
            path.display()
        )
    })
}

fn reason_for_host_mode(mode: HostMode, server_running: bool) -> String {
    match (mode, server_running) {
        (HostMode::Normal, true) => "Host is running in normal mode.".to_string(),
        (HostMode::Normal, false) => "Host mode is normal (server stopped).".to_string(),
        (HostMode::BootHold, true) => {
            "Host booted in boot-hold mode; resume required before starting new work.".to_string()
        }
        (HostMode::BootHold, false) => "Host is in boot-hold mode (server stopped).".to_string(),
        (HostMode::Adopting, _) => {
            "Host adoption is in progress; run af hold --global --pause then af-desk-host host adopt --commit."
                .to_string()
        }
        (HostMode::Quarantine, _) => {
            "Host is in quarantine; retire the original instance and run af-desk-host host adopt."
                .to_string()
        }
    }
}

struct HttpReply {
    status: StatusCode,
    body: Vec<u8>,
}

async fn send_loopback_http(
    target: &LoopbackTarget,
    method: Method,
    path: &str,
    bearer_token: Option<&str>,
    json_body: Option<&[u8]>,
    timeout: Duration,
) -> Result<HttpReply, String> {
    tokio::time::timeout(timeout, async {
        let stream = TcpStream::connect((target.connect_host.as_str(), target.port))
            .await
            .map_err(|err| format!("connect failed: {err}"))?;
        let io = TokioIo::new(stream);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .map_err(|err| format!("http handshake failed: {err}"))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });

        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header(HOST, &target.host_header)
            .header(ACCEPT, "application/json");
        if let Some(tok) = bearer_token {
            builder = builder.header(AUTHORIZATION, format!("Bearer {tok}"));
        }
        let body_bytes = if let Some(payload) = json_body {
            builder = builder.header(CONTENT_TYPE, "application/json");
            Bytes::copy_from_slice(payload)
        } else {
            Bytes::new()
        };
        let req = builder
            .body(Full::new(body_bytes))
            .map_err(|err| format!("request build failed: {err}"))?;

        let resp = sender
            .send_request(req)
            .await
            .map_err(|err| format!("http request failed: {err}"))?;
        let status = resp.status();
        let collected = resp
            .into_body()
            .collect()
            .await
            .map_err(|err| format!("response read failed: {err}"))?;
        Ok(HttpReply {
            status,
            body: collected.to_bytes().to_vec(),
        })
    })
    .await
    .map_err(|_| "request timed out".to_string())?
}

async fn probe_running_server_from_lock(dir: &Path) -> Option<(LoopbackTarget, u32)> {
    let lock_path = dir.join(SERVER_JSON_FILENAME);
    let raw = fs::read_to_string(lock_path).ok()?;
    let parsed: ServerLockFile = serde_json::from_str(&raw).ok()?;
    let pid = parsed.pid?;
    let port = parsed.port?;
    if pid == 0 || port == 0 || !is_pid_alive(pid) {
        return None;
    }
    let target = parse_loopback_base_url(&format!("http://127.0.0.1:{port}"))?;
    let reply = send_loopback_http(
        &target,
        Method::GET,
        "/api/health",
        None,
        None,
        Duration::from_secs(2),
    )
    .await
    .ok()?;
    if reply.status.is_success() {
        Some((target, pid))
    } else {
        None
    }
}

async fn resolve_server_target(
    home: &Path,
    explicit_url: Option<&str>,
    deps: &CliDeps,
) -> Result<Option<(LoopbackTarget, bool)>, String> {
    if let Some(raw_url) = explicit_url {
        let target = parse_loopback_base_url(raw_url).ok_or_else(|| {
            "Host API URL must target loopback http:// (127.0.0.1, localhost, or ::1).".to_string()
        })?;
        return Ok(Some((target, true)));
    }
    if deps.skip_server_discovery {
        return Ok(None);
    }
    Ok(probe_running_server_from_lock(home)
        .await
        .map(|(t, _)| (t, false)))
}

async fn query_running_host_status(
    target: &LoopbackTarget,
    token: Option<&str>,
) -> LiveStatusProbe {
    let reply = match send_loopback_http(
        target,
        Method::GET,
        "/api/host/status",
        token,
        None,
        STATUS_TIMEOUT,
    )
    .await
    {
        Ok(r) => r,
        Err(detail) => {
            return LiveStatusProbe::Unreachable(scrub_secret(&detail, token));
        }
    };

    if !reply.status.is_success() {
        let fallback = format!("HTTP {}", reply.status.as_u16());
        let detail = extract_api_error_message(&reply.body, &fallback);
        return LiveStatusProbe::ProtocolOrAuthError {
            status: Some(reply.status),
            detail: scrub_secret(&detail, token),
        };
    }

    match serde_json::from_slice::<LiveHostStatusResponse>(&reply.body) {
        Ok(live) => LiveStatusProbe::Ok(live),
        Err(err) => LiveStatusProbe::ProtocolOrAuthError {
            status: Some(reply.status),
            detail: format!("invalid /api/host/status JSON payload: {err}"),
        },
    }
}

fn extract_api_error_message(body: &[u8], fallback: &str) -> String {
    if let Ok(parsed) = serde_json::from_slice::<Value>(body)
        && let Some(err) = parsed.get("error")
    {
        if err.as_str() == Some("feature_disabled")
            && let Some(feature) = parsed.get("feature").and_then(Value::as_str)
        {
            return format!("Feature \"{feature}\" is disabled.");
        }
        if let Some(s) = err.as_str()
            && !s.is_empty()
        {
            return s.to_string();
        }
        if let Some(msg) = err.get("message").and_then(Value::as_str)
            && !msg.is_empty()
        {
            return msg.to_string();
        }
    }
    fallback.to_string()
}

fn run_hostctl_action(
    action: HostctlAction,
    explicit_bin: Option<&str>,
    deps: &CliDeps,
) -> Result<(), String> {
    if let Some(custom) = &deps.run_hostctl {
        return custom(action);
    }
    let bin = resolve_hostctl_bin(explicit_bin);
    let mut args = vec!["-n".to_string(), bin];
    match action {
        HostctlAction::Resume => args.push("resume".to_string()),
        HostctlAction::AdoptBegin { original_retired } => {
            args.push("adopt-begin".to_string());
            if let Some(id) = original_retired {
                args.push("--original-retired".to_string());
                args.push(id);
            }
        }
        HostctlAction::AdoptCommit => args.push("adopt-commit".to_string()),
    }

    let mut cmd = std::process::Command::new("sudo");
    crate::vault::scrub_std_command_env(&mut cmd);
    let output = cmd
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|err| format!("failed to execute sudo afdesk-hostctl: {err}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let detail = if stderr.is_empty() {
            format!("exited with status {}", output.status)
        } else {
            stderr
        };
        return Err(detail);
    }
    Ok(())
}

async fn handle_host_command(
    home: &Path,
    args: &[String],
    parsed: &ParsedArgs,
    deps: &CliDeps,
) -> CliOutput {
    if parsed.help {
        return CliOutput::ok(HOST_HELP.to_string());
    }
    let Some(subcommand) = args.first().map(String::as_str) else {
        return CliOutput::ok(HOST_HELP.to_string());
    };
    if subcommand == "help" {
        return CliOutput::ok(HOST_HELP.to_string());
    }
    if args.len() > 1 {
        return CliOutput::err(
            2,
            format!(
                "Unexpected extra arguments for \"af-desk-host host {subcommand}\".\n\n{HOST_HELP}"
            ),
        );
    }
    match subcommand {
        "status" => host_status_command(home, parsed, deps).await,
        "resume" => host_resume_command(home, parsed, deps).await,
        "adopt" => host_adopt_command(home, parsed, deps).await,
        "restore" => host_restore_command(home, parsed, deps).await,
        "check-db" => host_check_db_command(home, parsed),
        "prepare-legacy-rollback" => host_prepare_legacy_rollback_command(home, parsed, deps).await,
        "confirm-install-origin" => host_confirm_install_origin_command(home, parsed, deps).await,
        other => CliOutput::err(
            2,
            format!("Unknown host subcommand \"{other}\".\n\n{HOST_HELP}"),
        ),
    }
}

fn format_host_status(status: &HostStatusOutput, json_mode: bool) -> String {
    if json_mode {
        return format!(
            "{}\n",
            serde_json::to_string_pretty(status).unwrap_or_else(|_| "{}".to_string())
        );
    }
    let mut out = String::new();
    let _ = writeln!(out, "Mode:          {}", status.mode.as_str());
    let _ = writeln!(
        out,
        "Headless host: {}",
        if status.headless_host { "yes" } else { "no" }
    );
    let _ = writeln!(
        out,
        "Can resume:    {}",
        if status.can_resume { "yes" } else { "no" }
    );
    let _ = writeln!(
        out,
        "Instance ID:   {}",
        status.instance_id.as_deref().unwrap_or("none")
    );
    let _ = writeln!(
        out,
        "Server:        {}",
        if status.server_running {
            "running"
        } else {
            "stopped"
        }
    );
    let _ = writeln!(out, "Reason:        {}", status.reason);
    out
}

fn env_headless_host(deps: &CliDeps) -> Option<bool> {
    if deps.headless_host.is_some() {
        return deps.headless_host;
    }
    std::env::var(HEADLESS_HOST_ENV_VAR)
        .ok()
        .and_then(|v| parse_env_bool_flag(&v))
}

async fn host_status_command(home: &Path, parsed: &ParsedArgs, deps: &CliDeps) -> CliOutput {
    let mode_file = resolve_mode_file(parsed.mode_file.as_deref());
    let mode_file_str = mode_file.display().to_string();

    let token_opt = match resolve_install_token(home, parsed.token_file.as_deref()) {
        ResolvedToken::Found(tok) => Some(tok),
        ResolvedToken::Missing(_) => None,
        ResolvedToken::ReadError { path, detail } => {
            if parsed.token_file.is_some() {
                return CliOutput::err(
                    1,
                    format!("Failed to read token file \"{}\": {detail}", path.display()),
                );
            }
            None
        }
    };

    let target = match resolve_server_target(home, parsed.url.as_deref(), deps).await {
        Ok(t) => t,
        Err(msg) => return CliOutput::err(2, msg),
    };

    if let Some((t, explicit_url)) = target {
        match query_running_host_status(&t, token_opt.as_deref()).await {
            LiveStatusProbe::Ok(live) => {
                let output = HostStatusOutput {
                    mode: live.mode,
                    headless_host: live.headless_host,
                    can_resume: live.can_resume,
                    instance_id: Some(live.instance_id),
                    server_running: true,
                    mode_file: mode_file_str,
                    reason: reason_for_host_mode(live.mode, true),
                };
                return CliOutput::ok(format_host_status(&output, parsed.json));
            }
            LiveStatusProbe::ProtocolOrAuthError { status, detail } => {
                let status_label = status
                    .map(|s| format!("HTTP {}", s.as_u16()))
                    .unwrap_or_else(|| "protocol error".to_string());
                return CliOutput::err(
                    1,
                    format!(
                        "Local Nara server at {} is running but /api/host/status failed ({status_label}): {detail}",
                        t.origin
                    ),
                );
            }
            LiveStatusProbe::Unreachable(detail) if explicit_url => {
                return CliOutput::err(
                    1,
                    format!(
                        "Failed to reach local Nara server at {}: {detail}",
                        t.origin
                    ),
                );
            }
            LiveStatusProbe::Unreachable(_) => {}
        }
    }

    match read_mode_from_file(&mode_file) {
        Ok(mode) => {
            let headless_host = env_headless_host(deps).unwrap_or(true);
            let output = HostStatusOutput {
                mode,
                headless_host,
                can_resume: mode == HostMode::BootHold,
                instance_id: None,
                server_running: false,
                mode_file: mode_file_str,
                reason: reason_for_host_mode(mode, false),
            };
            CliOutput::ok(format_host_status(&output, parsed.json))
        }
        Err(reason) => {
            if env_headless_host(deps) == Some(false) && parsed.mode_file.is_none() {
                let output = HostStatusOutput {
                    mode: HostMode::Normal,
                    headless_host: false,
                    can_resume: false,
                    instance_id: None,
                    server_running: false,
                    mode_file: mode_file_str,
                    reason: "Headless host mode is disabled.".to_string(),
                };
                return CliOutput::ok(format_host_status(&output, parsed.json));
            }
            let output = HostStatusOutput {
                mode: HostMode::Quarantine,
                headless_host: true,
                can_resume: false,
                instance_id: None,
                server_running: false,
                mode_file: mode_file_str,
                reason,
            };
            CliOutput::ok(format_host_status(&output, parsed.json))
        }
    }
}

async fn host_resume_command(home: &Path, parsed: &ParsedArgs, deps: &CliDeps) -> CliOutput {
    let mode_file = resolve_mode_file(parsed.mode_file.as_deref());

    let target = match resolve_server_target(home, parsed.url.as_deref(), deps).await {
        Ok(t) => t,
        Err(msg) => return CliOutput::err(2, msg),
    };

    if let Some((t, explicit_url)) = target {
        let token = match resolve_install_token(home, parsed.token_file.as_deref()) {
            ResolvedToken::Found(tok) => tok,
            ResolvedToken::Missing(path) => {
                return CliOutput::err(
                    1,
                    format!("Local install token not found at \"{}\".", path.display()),
                );
            }
            ResolvedToken::ReadError { path, detail } => {
                return CliOutput::err(
                    1,
                    format!("Failed to read token file \"{}\": {detail}", path.display()),
                );
            }
        };

        match query_running_host_status(&t, Some(&token)).await {
            LiveStatusProbe::Ok(live) => {
                if live.mode != HostMode::BootHold {
                    return CliOutput::err(
                        1,
                        format!(
                            "Cannot resume host from mode \"{}\"; resume is only allowed in \"boot-hold\" mode.",
                            live.mode.as_str()
                        ),
                    );
                }
            }
            LiveStatusProbe::ProtocolOrAuthError { status, detail } => {
                let status_label = status
                    .map(|s| format!("HTTP {}", s.as_u16()))
                    .unwrap_or_else(|| "protocol error".to_string());
                return CliOutput::err(
                    1,
                    format!("Cannot verify host mode before resume ({status_label}): {detail}"),
                );
            }
            LiveStatusProbe::Unreachable(detail) => {
                return CliOutput::err(
                    1,
                    if explicit_url {
                        format!(
                            "Cannot verify host mode before resume: server at {} is unreachable ({detail}).",
                            t.origin
                        )
                    } else {
                        format!(
                            "Cannot verify host mode before resume: local server at {} became unreachable ({detail}).",
                            t.origin
                        )
                    },
                );
            }
        }

        let reply = match send_loopback_http(
            &t,
            Method::POST,
            "/api/host/resume",
            Some(&token),
            None,
            HOSTCTL_TIMEOUT,
        )
        .await
        {
            Ok(r) => r,
            Err(detail) => {
                return CliOutput::err(
                    1,
                    scrub_secret(
                        &format!("Failed to resume host via local server: {detail}"),
                        Some(&token),
                    ),
                );
            }
        };
        if !reply.status.is_success() {
            let fallback = format!(
                "Server refused host resume (HTTP {})",
                reply.status.as_u16()
            );
            let msg = extract_api_error_message(&reply.body, &fallback);
            return CliOutput::err(1, scrub_secret(&msg, Some(&token)));
        }
        let Ok(resumed) = serde_json::from_slice::<LiveHostResumeResponse>(&reply.body) else {
            return CliOutput::err(1, "Local server returned an invalid host resume response.");
        };
        let out = if parsed.json {
            format!(
                "{}\n",
                serde_json::to_string_pretty(&resumed).unwrap_or_else(|_| "{}".to_string())
            )
        } else {
            "Host resumed to normal mode; server is restarting.\n".to_string()
        };
        return CliOutput::ok(scrub_secret(&out, Some(&token)));
    }

    let file_mode = match read_mode_from_file(&mode_file) {
        Ok(m) => m,
        Err(reason) => {
            return CliOutput::err(
                1,
                format!(
                    "Cannot resume host: host mode is unreadable ({reason}); treated as quarantine."
                ),
            );
        }
    };

    if file_mode != HostMode::BootHold {
        return CliOutput::err(
            1,
            format!(
                "Cannot resume host from mode \"{}\"; resume is only allowed in \"boot-hold\" mode.",
                file_mode.as_str()
            ),
        );
    }

    if let Err(detail) =
        run_hostctl_action(HostctlAction::Resume, parsed.hostctl_bin.as_deref(), deps)
    {
        return CliOutput::err(
            1,
            format!("Failed to resume host via afdesk-hostctl: {detail}"),
        );
    }

    let out = if parsed.json {
        format!(
            "{}\n",
            serde_json::to_string_pretty(&LiveHostResumeResponse {
                ok: true,
                mode: HostMode::Normal,
                restarting: false,
            })
            .unwrap_or_else(|_| "{}".to_string())
        )
    } else {
        "Host resumed to normal mode.\n".to_string()
    };
    CliOutput::ok(out)
}

fn parse_exclusive_lock_pid(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('0')
        || !trimmed.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let pid = trimmed.parse::<u32>().ok()?;
    if pid == 0 || pid > i32::MAX as u32 {
        return None;
    }
    Some(pid)
}

fn check_exclusive_lock_in_dir(dir: &Path) -> Option<String> {
    let exclusive_lock_path = dir.join(DESK_SERVER_LOCK_FILENAME);
    let meta = fs::symlink_metadata(&exclusive_lock_path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Some(format!(
            "Exclusive server lock \"{}\" is present.",
            exclusive_lock_path.display()
        ));
    }
    let raw = fs::read_to_string(&exclusive_lock_path).ok()?;
    if let Some(owner_pid) = parse_exclusive_lock_pid(&raw) {
        if is_pid_alive(owner_pid) {
            return Some(format!(
                "Nara server lock \"{}\" is held by live pid {owner_pid}.",
                exclusive_lock_path.display()
            ));
        }
    } else if !raw.trim().is_empty() {
        return Some(format!(
            "Nara server lock \"{}\" is held.",
            exclusive_lock_path.display()
        ));
    }
    None
}

async fn find_active_server_for_adopt(
    home: &Path,
    lock_home: &Path,
    deps: &CliDeps,
) -> Option<String> {
    let mut dirs = vec![lock_home.to_path_buf()];
    if !paths_refer_to_same_dir(lock_home, home) {
        dirs.push(home.to_path_buf());
    }

    if !deps.skip_server_discovery {
        for dir in &dirs {
            if let Some((target, pid)) = probe_running_server_from_lock(dir).await {
                return Some(format!(
                    "Nara server is currently running (pid {pid}, port {}).",
                    target.port
                ));
            }
        }
    }

    for dir in &dirs {
        if let Some(reason) = check_exclusive_lock_in_dir(dir) {
            return Some(reason);
        }
    }

    if !deps.skip_server_discovery {
        for dir in &dirs {
            let server_json_path = dir.join(SERVER_JSON_FILENAME);
            if let Ok(raw) = fs::read_to_string(&server_json_path)
                && let Ok(parsed) = serde_json::from_str::<ServerLockFile>(&raw)
                && let Some(pid) = parsed.pid
                && pid > 0
                && is_pid_alive(pid)
            {
                return Some(format!(
                    "Nara server lock \"{}\" references live pid {pid}.",
                    server_json_path.display()
                ));
            }
        }
    }

    None
}

async fn read_global_hold_from_af(home: &Path) -> Result<Option<AdoptGlobalHold>, String> {
    let argv = vec![
        "status".to_string(),
        "--all".to_string(),
        "--board".to_string(),
    ];
    let result = invoke_af_with_options(AfInvokeOptions {
        home_dir: home,
        cwd: home,
        argv: &argv,
        kind: AfCallKind::Read,
        human: false,
        timeout_override: None,
        kill_grace_override: None,
        state_root_override: None,
        publish_credential: None,
    })
    .await
    .map_err(|err| {
        format!(
            "Failed to read global hold via af status --all --board: {}: {}",
            err.code, err.message
        )
    })?;

    if result.code != Some(0) {
        let detail = if !result.stderr.trim().is_empty() {
            result.stderr.trim().to_string()
        } else {
            format!("af exited with code {:?}", result.code)
        };
        return Err(format!(
            "Failed to read global hold via af status --all --board: {detail}"
        ));
    }

    let parsed: Value = serde_json::from_str(&result.stdout)
        .map_err(|err| format!("Invalid JSON from af status --all --board: {err}"))?;
    let Some(hold_val) = parsed.pointer("/global/hold") else {
        return Ok(None);
    };
    if hold_val.is_null() {
        return Ok(None);
    }
    let hold: AdoptGlobalHold = serde_json::from_value(hold_val.clone())
        .map_err(|err| format!("Invalid global.hold payload from af: {err}"))?;
    Ok(Some(hold))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AdoptCommitOutput<'a> {
    ok: bool,
    mode: HostMode,
    db_path: &'a Path,
    install_token_reissued: bool,
    runner_token_reissued: bool,
    sessions_wiped: usize,
    qa_sanitization: &'a QaAdoptSanitizationReport,
    #[serde(skip_serializing_if = "Option::is_none")]
    remote_access_reset_backup: Option<&'a Path>,
}

async fn host_adopt_command(home: &Path, parsed: &ParsedArgs, deps: &CliDeps) -> CliOutput {
    let mode_file = resolve_mode_file(parsed.mode_file.as_deref());
    let lock_home = resolve_adopt_lock_home(parsed.lock_home.as_deref(), home);

    if let Some(running_reason) = find_active_server_for_adopt(home, &lock_home, deps).await {
        return CliOutput::err(
            1,
            format!("Refusing host adopt: {running_reason} Stop the Nara server first."),
        );
    }

    let current_mode = read_mode_from_file(&mode_file).unwrap_or(HostMode::Quarantine);

    if !parsed.commit {
        if matches!(current_mode, HostMode::Normal | HostMode::BootHold) {
            return CliOutput::err(
                1,
                format!(
                    "Refusing host adopt: host is already in \"{}\" mode.",
                    current_mode.as_str()
                ),
            );
        }
        let original_retired = parsed
            .original_retired
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        if current_mode == HostMode::Quarantine && original_retired.is_none() {
            return CliOutput::err(
                2,
                "Refusing host adopt from quarantine without --original-retired <instanceId>. Retire the original instance and revoke its GitHub credentials and Tailscale node first.",
            );
        }
        if let Err(detail) = run_hostctl_action(
            HostctlAction::AdoptBegin {
                original_retired: original_retired.clone(),
            },
            parsed.hostctl_bin.as_deref(),
            deps,
        ) {
            return CliOutput::err(
                1,
                format!("Failed to enter adopting mode via afdesk-hostctl: {detail}"),
            );
        }

        let out = if parsed.json {
            let mut payload = json!({
                "ok": true,
                "mode": "adopting",
                "nextSteps": ["af hold --global --pause", "af-desk-host host adopt --commit"],
            });
            if let Some(id) = &original_retired
                && let Some(obj) = payload.as_object_mut()
            {
                obj.insert("originalRetired".to_string(), json!(id));
            }
            format!(
                "{}\n",
                serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string())
            )
        } else {
            let mut s = String::new();
            let _ = writeln!(
                s,
                "Host entered adopting mode (/data mounted read-write; services remain stopped)."
            );
            let _ = writeln!(s, "Next steps:");
            let _ = writeln!(s, "  1. Run: af hold --global --pause");
            let _ = writeln!(s, "  2. Run: af-desk-host host adopt --commit");
            s
        };
        return CliOutput::ok(out);
    }

    if matches!(current_mode, HostMode::Normal | HostMode::BootHold) {
        return CliOutput::err(
            1,
            format!(
                "Refusing host adopt --commit: host is already in \"{}\" mode.",
                current_mode.as_str()
            ),
        );
    }
    if current_mode != HostMode::Adopting {
        return CliOutput::err(
            1,
            format!(
                "Refusing host adopt --commit: host is in \"{}\" mode; run \"af-desk-host host adopt --original-retired <instanceId>\" and \"af hold --global --pause\" first.",
                current_mode.as_str()
            ),
        );
    }

    let global_hold = match &deps.read_global_hold {
        Some(reader) => reader(home).await,
        None => read_global_hold_from_af(home).await,
    };
    let global_hold = match global_hold {
        Ok(h) => h,
        Err(detail) => {
            return CliOutput::err(1, format!("Refusing host adopt --commit: {detail}"));
        }
    };

    let hostctl_bin_owned = parsed.hostctl_bin.clone();
    let custom_hostctl = deps.run_hostctl.clone();

    let mut adopt_opts = AdoptRestoredHostOptions::new(home.to_path_buf(), global_hold);
    adopt_opts.lock_home = Some(lock_home);
    adopt_opts.mode_file = Some(mode_file.clone());
    adopt_opts.write_mode = Some(Box::new(move |next_mode| {
        if next_mode != HostMode::BootHold {
            return Err(format!(
                "Refusing unexpected post-adopt host mode \"{}\"",
                next_mode.as_str()
            ));
        }
        if let Some(runner) = custom_hostctl {
            return runner(HostctlAction::AdoptCommit);
        }
        let resolved_bin = resolve_hostctl_bin(hostctl_bin_owned.as_deref());
        let mut cmd = std::process::Command::new("sudo");
        crate::vault::scrub_std_command_env(&mut cmd);
        let output = cmd
            .args(["-n", &resolved_bin, "adopt-commit"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(|err| format!("failed to execute sudo afdesk-hostctl: {err}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(if stderr.is_empty() {
                format!("afdesk-hostctl adopt-commit failed ({})", output.status)
            } else {
                stderr
            });
        }
        Ok(())
    }));

    let result = match &deps.adopt_host {
        Some(override_fn) => override_fn(adopt_opts),
        None => adopt_restored_host(adopt_opts),
    };
    let result = match result {
        Ok(res) => res,
        Err(err) => {
            return CliOutput::err(
                1,
                format!("Host adopt failed ({}): {}", err.code.as_str(), err.message),
            );
        }
    };

    let out = if parsed.json {
        let payload = AdoptCommitOutput {
            ok: result.ok,
            mode: result.mode,
            db_path: &result.db_path,
            install_token_reissued: result.install_token_reissued,
            runner_token_reissued: result.runner_token_reissued,
            sessions_wiped: result.sessions_wiped,
            qa_sanitization: &result.qa_sanitization,
            remote_access_reset_backup: result.remote_access_reset_backup.as_deref(),
        };
        format!(
            "{}\n",
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string())
        )
    } else {
        let mut s = String::new();
        let _ = writeln!(
            s,
            "Host adoption committed; mode is now \"{}\".",
            result.mode.as_str()
        );
        let _ = writeln!(
            s,
            "Install and runner tokens reissued; wiped {} session(s); sanitized {} unfinished QA attempt(s).",
            result.sessions_wiped, result.qa_sanitization.unknown_attempts
        );
        if let Some(backup) = &result.remote_access_reset_backup {
            let _ = writeln!(
                s,
                "Damaged remote-access.json was preserved at \"{}\".",
                backup.display()
            );
        }
        let _ = writeln!(
            s,
            "Run \"af-desk-host host resume\" when ready to start normal operation."
        );
        s
    };
    CliOutput::ok(out)
}

fn host_check_db_command(home: &Path, parsed: &ParsedArgs) -> CliOutput {
    let Some(migrations_dir) = parsed.migrations_dir.as_deref() else {
        return CliOutput::err(
            2,
            format!("Missing required --migrations-dir <dir> option.\n\n{HOST_HELP}"),
        );
    };
    if !migrations_dir.is_dir() {
        return CliOutput::err(
            1,
            format!(
                "Migrations directory \"{}\" does not exist.",
                migrations_dir.display()
            ),
        );
    }
    let db_path = home.join("agentflow.db");
    if !db_path.is_file() {
        return CliOutput::err(
            1,
            format!("Database \"{}\" does not exist.", db_path.display()),
        );
    }
    match refuse_unknown_migrations(&db_path, Some(migrations_dir)) {
        Ok(()) => CliOutput::ok(format!(
            "Every migration in \"{}\" is known.\n",
            db_path.display()
        )),
        Err(err @ DbError::UnknownMigrations { .. }) => {
            CliOutput::err(i32::from(EXIT_UNKNOWN_MIGRATIONS), err.to_string())
        }
        Err(err) => CliOutput::err(1, format!("Cannot check the database: {err}")),
    }
}

fn acquire_offline_server_locks(
    lock_home: &Path,
    home: &Path,
) -> Result<Vec<DeskServerLock>, String> {
    let mut locks = Vec::with_capacity(2);
    let primary = DeskServerLock::acquire(lock_home)
        .map_err(|err| format!("Failed to acquire desk.server.lock: {err}"))?;
    locks.push(primary);
    if !paths_refer_to_same_dir(lock_home, home) {
        let secondary = DeskServerLock::acquire(home)
            .map_err(|err| format!("Failed to acquire desk.server.lock: {err}"))?;
        locks.push(secondary);
    }
    Ok(locks)
}

async fn host_prepare_legacy_rollback_command(
    home: &Path,
    parsed: &ParsedArgs,
    deps: &CliDeps,
) -> CliOutput {
    let mode_count = usize::from(parsed.inspect)
        + usize::from(parsed.verify_only)
        + usize::from(parsed.plan_json.is_some());
    if mode_count > 1 {
        return CliOutput::err(
            2,
            "Flags --inspect, --verify-only, and --plan-json are mutually exclusive.",
        );
    }
    let plan = match parsed.plan_json.as_deref() {
        Some(raw) => match serde_json::from_str::<LegacyServerRollbackPlan>(raw) {
            Ok(plan) => Some(plan),
            Err(err) => {
                return CliOutput::err(2, format!("Invalid --plan-json payload: {err}"));
            }
        },
        None => None,
    };

    let lock_home = resolve_adopt_lock_home(parsed.lock_home.as_deref(), home);
    if let Some(reason) = find_active_server_for_adopt(home, &lock_home, deps).await {
        return CliOutput::err(
            1,
            format!("Cannot prepare legacy server rollback while Nara server is active: {reason}"),
        );
    }

    let db_path = home.join("agentflow.db");
    if !db_path.is_file() {
        return CliOutput::err(
            1,
            format!("Database \"{}\" does not exist.", db_path.display()),
        );
    }

    let _locks = match acquire_offline_server_locks(&lock_home, home) {
        Ok(locks) => locks,
        Err(msg) => return CliOutput::err(1, msg),
    };

    if parsed.inspect {
        return match inspect_legacy_server_rollback_offline(&db_path, home) {
            Ok(plan) => {
                let out = if parsed.json {
                    format!(
                        "{}\n",
                        serde_json::to_string_pretty(&plan).unwrap_or_else(|_| "{}".to_string())
                    )
                } else {
                    format!(
                        "Legacy server rollback plan verified (origin={}, mode={}, combinedAutoRetry={}).\n",
                        plan.origin,
                        plan.pre_rollback_limit_resume_mode.as_str(),
                        plan.combined_legacy_auto_retry
                    )
                };
                CliOutput::ok(out)
            }
            Err(err) => CliOutput::err(1, format!("Legacy server rollback inspect failed: {err}")),
        };
    }

    if parsed.verify_only {
        return match verify_legacy_server_rollback_offline(&db_path, home) {
            Ok(record) => {
                let out = if parsed.json {
                    format!(
                        "{}\n",
                        serde_json::to_string_pretty(&json!({
                            "ok": true,
                            "verified": true,
                            "record": record,
                        }))
                        .unwrap_or_else(|_| "{}".to_string())
                    )
                } else {
                    format!(
                        "Legacy server rollback verified (origin={}, combinedAutoRetry={}, generation={}).\n",
                        record.origin,
                        record.combined_legacy_auto_retry,
                        record.settings_generation
                    )
                };
                CliOutput::ok(out)
            }
            Err(err) => CliOutput::err(
                1,
                format!("Legacy server rollback verification failed: {err}"),
            ),
        };
    }

    match execute_legacy_server_rollback_offline(&db_path, home, plan.as_ref()) {
        Ok(report) => {
            let out = if parsed.json {
                format!(
                    "{}\n",
                    serde_json::to_string_pretty(&json!({
                        "ok": true,
                        "verified": true,
                        "closedUnconsentedExecResumes": report.closed_unconsented_exec_resumes,
                        "record": report.record,
                    }))
                    .unwrap_or_else(|_| "{}".to_string())
                )
            } else {
                format!(
                    "Legacy server rollback prepared and verified (origin={}, combinedAutoRetry={}, closedResumes={}).\n",
                    report.record.origin,
                    report.record.combined_legacy_auto_retry,
                    report.closed_unconsented_exec_resumes
                )
            };
            CliOutput::ok(out)
        }
        Err(err) => CliOutput::err(
            1,
            format!("Legacy server rollback preparation failed: {err}"),
        ),
    }
}

async fn host_confirm_install_origin_command(
    home: &Path,
    parsed: &ParsedArgs,
    deps: &CliDeps,
) -> CliOutput {
    if parsed.inspect == parsed.confirm {
        return CliOutput::err(
            2,
            "Pass exactly one of --inspect or --confirm for confirm-install-origin.",
        );
    }
    if parsed.inspect && parsed.expected_generation.is_some() {
        return CliOutput::err(2, "--expected-generation can only be used with --confirm.");
    }

    let lock_home = resolve_adopt_lock_home(parsed.lock_home.as_deref(), home);
    if let Some(reason) = find_active_server_for_adopt(home, &lock_home, deps).await {
        return CliOutput::err(
            1,
            format!("Cannot confirm installation origin while Nara server is active: {reason}"),
        );
    }

    let db_path = home.join("agentflow.db");
    if !db_path.is_file() {
        return CliOutput::err(
            1,
            format!("Database \"{}\" does not exist.", db_path.display()),
        );
    }

    let _locks = match acquire_offline_server_locks(&lock_home, home) {
        Ok(locks) => locks,
        Err(msg) => return CliOutput::err(1, msg),
    };

    if parsed.inspect {
        return match inspect_install_origin_recovery_offline(&db_path, home) {
            Ok(inspection) => {
                let out = if parsed.json {
                    format!(
                        "{}\n",
                        serde_json::to_string_pretty(&inspection)
                            .unwrap_or_else(|_| "{}".to_string())
                    )
                } else {
                    format!(
                        "Install origin recovery inspect (origin={}, markerState={:?}, rollbackState={:?}, settingsReadable={}, allowlistKeyAbsent={}, generation={}, sessions={}, pendingResumes={}, pendingNotifications={}, pendingRestartContinues={}, pendingBotRestartContinues={}, enabledAutomations={}, canConfirm={}).\n",
                        inspection.origin,
                        inspection.marker_state,
                        inspection.rollback_state,
                        inspection.settings_readable,
                        inspection.allowlist_key_absent,
                        inspection.settings_generation,
                        inspection.counts.sessions,
                        inspection.counts.pending_limit_resumes,
                        inspection.counts.pending_limit_notifications,
                        inspection.counts.pending_restart_continues,
                        inspection.counts.pending_bot_restart_continues,
                        inspection.counts.enabled_automations,
                        inspection.can_confirm
                    )
                };
                CliOutput::ok(out)
            }
            Err(err) => CliOutput::err(1, format!("Install origin recovery inspect failed: {err}")),
        };
    }

    match confirm_install_origin_recovery_offline(&db_path, home, parsed.expected_generation) {
        Ok(report) => {
            let out = if parsed.json {
                format!(
                    "{}\n",
                    serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".to_string())
                )
            } else {
                format!(
                    "Install origin recovery confirmed (origin={}, savedLimitResumeMode={}, seededAllowlist={}, closedResumes={}, closedNotifications={}, closedRestartContinues={}, closedBotRestartContinues={}, generation={}, sessions={}, enabledAutomations={}).\n",
                    report.origin,
                    report.saved_limit_resume_mode.as_str(),
                    report.seeded_allowlist,
                    report.closed_resumes,
                    report.closed_notifications,
                    report.closed_restart_continues,
                    report.closed_bot_restart_continues,
                    report.settings_generation,
                    report.counts.sessions,
                    report.counts.enabled_automations
                )
            };
            CliOutput::ok(out)
        }
        Err(err) => CliOutput::err(1, format!("Install origin recovery failed: {err}")),
    }
}

async fn host_restore_command(home: &Path, parsed: &ParsedArgs, deps: &CliDeps) -> CliOutput {
    let Some(raw_backup) = parsed
        .backup
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return CliOutput::err(
            2,
            format!("Missing required --backup <fileName|path> option.\n\n{HOST_HELP}"),
        );
    };
    let lock_home = resolve_adopt_lock_home(parsed.lock_home.as_deref(), home);
    if let Some(reason) = find_active_server_for_adopt(home, &lock_home, deps).await {
        return CliOutput::err(
            1,
            format!("Cannot restore backup while Nara server is active: {reason}"),
        );
    }

    let backup_path = if !raw_backup.contains('/')
        && !raw_backup.contains('\\')
        && Path::new(raw_backup).components().count() == 1
    {
        home.join("backups").join(raw_backup)
    } else {
        PathBuf::from(raw_backup)
    };

    let mut opts = OfflineBackupRestoreOptions::new(home.to_path_buf(), backup_path);
    opts.lock_home = Some(lock_home);

    let result = match restore_backup_offline(opts) {
        Ok(res) => res,
        Err(err) => {
            return CliOutput::err(
                1,
                format!(
                    "Host restore failed ({}): {}",
                    err.code.as_str(),
                    err.message
                ),
            );
        }
    };

    let out = if parsed.json {
        format!(
            "{}\n",
            serde_json::to_string_pretty(&result).unwrap_or_else(|_| "{}".to_string())
        )
    } else {
        format!(
            "Offline backup restore committed to \"{}\"; preserved {} tombstone(s), purged {} revoked note(s), cleared {} projected MEMORY.md file(s).\n",
            result.db_path.display(),
            result.memory_tombstone_sanitization.preserved_tombstones,
            result.memory_tombstone_sanitization.purged_memory_notes,
            result
                .memory_tombstone_sanitization
                .cleared_projected_memory_files
        )
    };
    CliOutput::ok(out)
}

async fn handle_session_command(
    home: &Path,
    args: &[String],
    parsed: &ParsedArgs,
    deps: &CliDeps,
) -> CliOutput {
    if parsed.help {
        return CliOutput::ok(SESSION_HELP.to_string());
    }
    let Some(subcommand) = args.first().map(String::as_str) else {
        return CliOutput::ok(SESSION_HELP.to_string());
    };
    if subcommand == "help" {
        return CliOutput::ok(SESSION_HELP.to_string());
    }
    if args.len() > 1 || subcommand != "issue" {
        return CliOutput::err(
            2,
            format!("Unknown session subcommand \"{subcommand}\".\n\n{SESSION_HELP}"),
        );
    }
    session_issue_command(home, parsed, deps).await
}

async fn resolve_session_target(
    home: &Path,
    parsed: &ParsedArgs,
    deps: &CliDeps,
) -> Result<LoopbackTarget, (i32, String)> {
    if let Some(raw_url) = parsed.url.as_deref() {
        return parse_loopback_base_url(raw_url).ok_or_else(|| {
            (
                2,
                "Session issue URL must target loopback http:// (127.0.0.1, localhost, or ::1)."
                    .to_string(),
            )
        });
    }
    if let Some(raw_port) = parsed.port.as_deref() {
        let port = raw_port
            .parse::<u16>()
            .ok()
            .filter(|p| *p >= 1)
            .ok_or_else(|| (2, format!("Invalid port \"{raw_port}\".")))?;
        return parse_loopback_base_url(&format!("http://127.0.0.1:{port}"))
            .ok_or_else(|| (2, format!("Invalid port \"{raw_port}\".")));
    }
    if !deps.skip_server_discovery
        && let Some((target, _)) = probe_running_server_from_lock(home).await
    {
        return Ok(target);
    }
    parse_loopback_base_url(&format!("http://127.0.0.1:{DEFAULT_PORT}"))
        .ok_or_else(|| (1, "Failed to resolve default loopback target.".to_string()))
}

fn parse_valid_device_issue_response(raw: &[u8]) -> Option<DeviceIssueResponse> {
    let parsed: DeviceIssueResponse = serde_json::from_slice(raw).ok()?;
    if parsed.code.is_empty()
        || parsed.instance_id.is_empty()
        || parsed.version.is_empty()
        || parsed.expires_at.is_empty()
    {
        return None;
    }
    if let Some(scope) = parsed.scope.as_deref()
        && scope != DESKTOP_ATTACH_SCOPE
    {
        return None;
    }
    Some(parsed)
}

async fn session_issue_command(home: &Path, parsed: &ParsedArgs, deps: &CliDeps) -> CliOutput {
    let scope = match parsed.scope.as_deref() {
        Some(raw_scope) => {
            let trimmed = raw_scope.trim();
            if trimmed != DESKTOP_ATTACH_SCOPE {
                return CliOutput::err(
                    2,
                    format!(
                        "Invalid --scope \"{trimmed}\". Supported scope: {DESKTOP_ATTACH_SCOPE}."
                    ),
                );
            }
            trimmed.to_string()
        }
        None => DESKTOP_ATTACH_SCOPE.to_string(),
    };

    let target = match resolve_session_target(home, parsed, deps).await {
        Ok(t) => t,
        Err((code, msg)) => return CliOutput::err(code, msg),
    };

    let install_token = match resolve_install_token(home, parsed.token_file.as_deref()) {
        ResolvedToken::Found(tok) => tok,
        ResolvedToken::Missing(path) => {
            return CliOutput::err(
                1,
                format!(
                    "Local install token not found at \"{}\". Start or initialize the Nara server first.",
                    path.display()
                ),
            );
        }
        ResolvedToken::ReadError { path, detail } => {
            return CliOutput::err(
                1,
                format!("Failed to read token file \"{}\": {detail}", path.display()),
            );
        }
    };

    let req_body = DeviceIssueRequest { scope };
    let encoded_req = match serde_json::to_vec(&req_body) {
        Ok(v) => v,
        Err(err) => return CliOutput::err(1, format!("Failed to encode issue request: {err}")),
    };

    let reply = match send_loopback_http(
        &target,
        Method::POST,
        "/api/auth/device/issue",
        Some(&install_token),
        Some(&encoded_req),
        ISSUE_TIMEOUT,
    )
    .await
    {
        Ok(r) => r,
        Err(detail) => {
            return CliOutput::err(
                1,
                scrub_secret(
                    &format!(
                        "Failed to reach local Nara server at {}: {detail}",
                        target.origin
                    ),
                    Some(&install_token),
                ),
            );
        }
    };

    if !reply.status.is_success() {
        let fallback = format!(
            "Server refused session issue (HTTP {}).",
            reply.status.as_u16()
        );
        let msg = extract_api_error_message(&reply.body, &fallback);
        return CliOutput::err(1, scrub_secret(&msg, Some(&install_token)));
    }

    let Some(issued) = parse_valid_device_issue_response(&reply.body) else {
        return CliOutput::err(
            1,
            "Local Nara server returned an invalid device issue response.",
        );
    };

    let serialized = match serde_json::to_string(&issued) {
        Ok(s) => s,
        Err(err) => return CliOutput::err(1, format!("Failed to serialize response: {err}")),
    };
    if serialized.contains(&install_token) {
        return CliOutput::err(
            1,
            "Refusing to emit device code payload containing the local install token.",
        );
    }

    let out = if parsed.json {
        format!("{serialized}\n")
    } else {
        let mut s = String::new();
        let _ = writeln!(s, "Code:        {}", issued.code);
        let _ = writeln!(s, "Instance ID: {}", issued.instance_id);
        let _ = writeln!(s, "Version:     {}", issued.version);
        if let Some(scope) = &issued.scope {
            let _ = writeln!(s, "Scope:       {scope}");
        }
        if let Some(host_mode) = &issued.host_mode {
            let _ = writeln!(s, "Host mode:   {host_mode}");
        }
        let _ = writeln!(s, "Expires at:  {}", issued.expires_at);
        s
    };
    if out.contains(&install_token) {
        return CliOutput::err(
            1,
            "Refusing to emit output containing the local install token.",
        );
    }
    CliOutput::ok(out)
}
