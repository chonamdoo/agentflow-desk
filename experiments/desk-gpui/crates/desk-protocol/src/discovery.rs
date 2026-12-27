use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::client::DeskClient;
use crate::config::DeskConfig;
use crate::error::DeskError;

const DEFAULT_BINDINGS_FILENAME: &str = "gpui-pty-bindings.json";
const MAX_START_TIME_FUTURE_SKEW_SECS: i64 = 5;
const MAX_START_TIME_LAG_SECS: i64 = 300;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServerLockFile {
    pid: u32,
    port: u16,
    version: String,
    started_at: String,
}

#[derive(Debug, Deserialize)]
struct DesktopBackendRecordView {
    pid: u32,
    start_time: String,
    #[serde(default)]
    command_line: String,
}

/// Live OS process identity fields inspected for ownership and PID-reuse verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessIdentity {
    pub uid: u32,
    pub state: String,
    pub start_time: String,
    pub command_line: String,
}

/// Discovered local AgentFlow Desk server metadata and validated client configuration.
#[derive(Clone, PartialEq, Eq)]
pub struct DiscoveredDesk {
    pub config: DeskConfig,
    pub home_dir: PathBuf,
    pub server_pid: u32,
    pub server_version: String,
    pub started_at: String,
    pub default_state_file: PathBuf,
}

impl fmt::Debug for DiscoveredDesk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiscoveredDesk")
            .field("config", &self.config)
            .field("home_dir", &self.home_dir)
            .field("server_pid", &self.server_pid)
            .field("server_version", &self.server_version)
            .field("started_at", &self.started_at)
            .field("default_state_file", &self.default_state_file)
            .finish()
    }
}

/// Resolves the Desk data directory matching `app/apps/server/src/paths.ts` (`resolveHome`).
pub fn resolve_desk_home(explicit: Option<&Path>) -> Result<PathBuf, DeskError> {
    let afdesk_env = std::env::var_os("AFDESK_HOME").map(PathBuf::from);
    let codeden_env = std::env::var_os("CODEDEN_HOME").map(PathBuf::from);
    let user_home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);

    resolve_desk_home_with(
        explicit,
        afdesk_env.as_deref(),
        codeden_env.as_deref(),
        user_home.as_deref(),
    )
}

/// Pure helper resolving Desk home directory from explicit path, env overrides, and user home.
pub fn resolve_desk_home_with(
    explicit: Option<&Path>,
    afdesk_home_env: Option<&Path>,
    codeden_home_env: Option<&Path>,
    user_home: Option<&Path>,
) -> Result<PathBuf, DeskError> {
    if let Some(path) = non_empty_path(explicit) {
        return absolutize(path);
    }
    if let Some(path) = non_empty_path(afdesk_home_env) {
        return absolutize(path);
    }
    if let Some(path) = non_empty_path(codeden_home_env) {
        return absolutize(path);
    }
    let home = user_home.ok_or_else(|| {
        DeskError::InvalidConfig(
            "cannot resolve Nara home directory: HOME environment variable is unset".to_string(),
        )
    })?;
    let preferred = home.join(".agentflow-desk");
    let legacy = home.join(".codeden");
    if !preferred.exists() && legacy.exists() {
        Ok(legacy)
    } else {
        Ok(preferred)
    }
}

/// Discovers a running local Desk server from `<home>/server.json` and `<home>/install-token`
/// and verifies live reachability via `GET /api/health`.
pub async fn discover_local_desk(
    explicit_home: Option<&Path>,
) -> Result<DiscoveredDesk, DeskError> {
    let home_dir = resolve_desk_home(explicit_home)?;
    let lock_path = home_dir.join("server.json");
    let lock_raw = fs::read_to_string(&lock_path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            DeskError::Transport(format!(
                "no running Nara server found (missing {})",
                lock_path.display()
            ))
        } else {
            DeskError::Io(err)
        }
    })?;

    let lock: ServerLockFile = serde_json::from_str(&lock_raw)?;
    if lock.port == 0 {
        return Err(DeskError::InvalidConfig(format!(
            "invalid port 0 in {}",
            lock_path.display()
        )));
    }
    if lock.pid == 0 {
        return Err(DeskError::Transport(format!(
            "invalid server PID 0 in {}",
            lock_path.display()
        )));
    }

    let pid = lock.pid;
    let verify_home = home_dir.clone();
    let expected_started_at = lock.started_at.clone();
    tokio::task::spawn_blocking(move || {
        verify_server_pid_owned(pid, &verify_home, &expected_started_at)
    })
    .await
    .map_err(|err| DeskError::Transport(format!("failed to verify server PID {pid}: {err}")))??;

    let base_url = format!("http://127.0.0.1:{}", lock.port);
    let health = DeskClient::probe_health(&base_url).await?;
    if !health.ok {
        return Err(DeskError::Transport(format!(
            "Nara server at {base_url} reported ok=false"
        )));
    }

    let token_path = home_dir.join("install-token");
    let default_state_file = home_dir.join(DEFAULT_BINDINGS_FILENAME);
    let config = DeskConfig::from_token_file(&base_url, &token_path)?
        .with_pty_bindings_path(&default_state_file)?;

    Ok(DiscoveredDesk {
        config,
        home_dir,
        server_pid: lock.pid,
        server_version: if health.version.is_empty() {
            lock.version
        } else {
            health.version
        },
        started_at: lock.started_at,
        default_state_file,
    })
}

/// Inspects a running Unix process (`uid`, `state`, UTC `start_time`, and `command_line`).
#[cfg(unix)]
pub fn inspect_process(pid: u32) -> Result<Option<ProcessIdentity>, DeskError> {
    if pid <= 1 {
        return Ok(None);
    }

    let meta_out = std::process::Command::new("ps")
        .args(["-ww", "-p", &pid.to_string(), "-o", "uid=,state=,lstart="])
        .env("LC_ALL", "C")
        .env("TZ", "UTC")
        .output()
        .map_err(|err| {
            DeskError::Transport(format!("failed to inspect server PID {pid}: {err}"))
        })?;
    if !meta_out.status.success() {
        return classify_missing_or_error(
            pid,
            "meta",
            meta_out.status.code(),
            &meta_out.stdout,
            &meta_out.stderr,
        );
    }

    let meta_raw = String::from_utf8_lossy(&meta_out.stdout);
    let (uid, state, start_time) = parse_live_ps_meta(pid, &meta_raw)?;
    if state.starts_with('Z') {
        return Ok(None);
    }

    let args_out = std::process::Command::new("ps")
        .args(["-ww", "-p", &pid.to_string(), "-o", "args="])
        .env("LC_ALL", "C")
        .env("TZ", "UTC")
        .output()
        .map_err(|err| {
            DeskError::Transport(format!("failed to inspect server PID {pid}: {err}"))
        })?;
    if !args_out.status.success() {
        return classify_missing_or_error(
            pid,
            "args",
            args_out.status.code(),
            &args_out.stdout,
            &args_out.stderr,
        );
    }

    let command_line = normalize_whitespace(&String::from_utf8_lossy(&args_out.stdout));
    if command_line.is_empty() {
        return Err(DeskError::Transport(format!(
            "empty command line reported for live server PID {pid}"
        )));
    }

    Ok(Some(ProcessIdentity {
        uid,
        state,
        start_time,
        command_line,
    }))
}

#[cfg(unix)]
fn parse_live_ps_meta(pid: u32, meta_raw: &str) -> Result<(u32, String, String), DeskError> {
    if meta_raw.trim().is_empty() {
        return Err(DeskError::Transport(format!(
            "empty process metadata reported for server PID {pid}"
        )));
    }
    parse_ps_meta_line(meta_raw).ok_or_else(|| {
        DeskError::Transport(format!(
            "failed to parse process metadata for server PID {pid}"
        ))
    })
}

#[cfg(unix)]
fn classify_missing_or_error(
    pid: u32,
    phase: &str,
    code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
) -> Result<Option<ProcessIdentity>, DeskError> {
    if code == Some(1) && stdout.trim_ascii().is_empty() && stderr.trim_ascii().is_empty() {
        return Ok(None);
    }
    let detail = String::from_utf8_lossy(stderr).trim().to_string();
    Err(DeskError::Transport(format!(
        "failed to inspect server PID {pid} ({phase}, exit {code:?}): {detail}"
    )))
}

/// Inspects a running process (returns `Ok(None)` on non-Unix platforms).
#[cfg(not(unix))]
pub fn inspect_process(_pid: u32) -> Result<Option<ProcessIdentity>, DeskError> {
    Ok(None)
}

fn non_empty_path(path: Option<&Path>) -> Option<&Path> {
    path.filter(|p| !p.as_os_str().is_empty())
}

fn absolutize(path: &Path) -> Result<PathBuf, DeskError> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(std::env::current_dir()?.join(path))
    }
}

#[cfg(unix)]
fn verify_server_pid_owned(
    pid: u32,
    home_dir: &Path,
    expected_started_at: &str,
) -> Result<(), DeskError> {
    if pid <= 1 {
        return Err(DeskError::Transport(format!(
            "refusing protected server PID {pid}"
        )));
    }
    let self_uid = resolve_self_uid()?;
    let Some(live) = inspect_process(pid)? else {
        return Err(DeskError::Transport(format!(
            "Nara server PID {pid} is not running"
        )));
    };
    let backend_record = read_matching_backend_record(home_dir, pid);
    verify_server_process_identity(
        pid,
        self_uid,
        home_dir,
        expected_started_at,
        &live,
        backend_record.as_ref(),
    )
}

#[cfg(not(unix))]
fn verify_server_pid_owned(
    _pid: u32,
    _home_dir: &Path,
    _expected_started_at: &str,
) -> Result<(), DeskError> {
    Ok(())
}

#[cfg(unix)]
fn resolve_self_uid() -> Result<u32, DeskError> {
    let self_uid_out = std::process::Command::new("id")
        .arg("-u")
        .output()
        .map_err(|err| DeskError::Transport(format!("failed to resolve current uid: {err}")))?;
    if !self_uid_out.status.success() {
        return Err(DeskError::Transport(
            "failed to resolve current uid via `id -u`".to_string(),
        ));
    }
    String::from_utf8_lossy(&self_uid_out.stdout)
        .trim()
        .parse()
        .map_err(|err| DeskError::Transport(format!("invalid current uid output: {err}")))
}

fn read_matching_backend_record(home_dir: &Path, pid: u32) -> Option<DesktopBackendRecordView> {
    let raw = fs::read_to_string(home_dir.join("desktop").join("backend.json")).ok()?;
    let parsed: DesktopBackendRecordView = serde_json::from_str(&raw).ok()?;
    (parsed.pid == pid).then_some(parsed)
}

fn verify_server_process_identity(
    pid: u32,
    self_uid: u32,
    home_dir: &Path,
    expected_started_at: &str,
    live: &ProcessIdentity,
    backend_record: Option<&DesktopBackendRecordView>,
) -> Result<(), DeskError> {
    if pid <= 1 {
        return Err(DeskError::Transport(format!(
            "refusing protected server PID {pid}"
        )));
    }
    if live.state.starts_with('Z') {
        return Err(DeskError::Transport(format!(
            "Nara server PID {pid} is not running"
        )));
    }
    if live.uid != self_uid {
        return Err(DeskError::Transport(format!(
            "Nara server PID {pid} is owned by uid {}, expected {self_uid}",
            live.uid
        )));
    }

    if let Some(rec) = backend_record {
        if normalize_whitespace(&live.start_time) != normalize_whitespace(&rec.start_time) {
            return Err(DeskError::Transport(format!(
                "Nara server PID {pid} start time does not match desktop/backend.json"
            )));
        }
        if !rec.command_line.trim().is_empty()
            && normalize_whitespace(&live.command_line) != normalize_whitespace(&rec.command_line)
        {
            return Err(DeskError::Transport(format!(
                "Nara server PID {pid} command line does not match desktop/backend.json"
            )));
        }
    }

    let lock_secs = parse_iso8601_utc_secs(expected_started_at).ok_or_else(|| {
        DeskError::Transport(format!(
            "Nara server PID {pid} has invalid startedAt timestamp in server.json"
        ))
    })?;
    let proc_secs = parse_lstart_utc_secs(&live.start_time).ok_or_else(|| {
        DeskError::Transport(format!(
            "Nara server PID {pid} reported unparseable process start time"
        ))
    })?;

    if proc_secs > lock_secs + MAX_START_TIME_FUTURE_SKEW_SECS {
        return Err(DeskError::Transport(format!(
            "Nara server PID {pid} started after server.json timestamp (possible PID reuse)"
        )));
    }
    if lock_secs - proc_secs > MAX_START_TIME_LAG_SECS {
        return Err(DeskError::Transport(format!(
            "Nara server PID {pid} start time predates server.json (possible PID reuse)"
        )));
    }

    verify_server_command_line(pid, &live.command_line, home_dir)
}

fn verify_server_command_line(
    pid: u32,
    command_line: &str,
    home_dir: &Path,
) -> Result<(), DeskError> {
    let normalized = normalize_whitespace(command_line);
    if normalized.is_empty() {
        return Err(DeskError::Transport(format!(
            "Nara server PID {pid} has empty command line"
        )));
    }

    let (without_home, extracted_home) = split_home_arg(&normalized);
    if let Some(cmd_home) = extracted_home
        && !paths_equivalent(Path::new(&cmd_home), home_dir)
    {
        return Err(DeskError::Transport(format!(
            "Nara server PID {pid} belongs to a different Nara home"
        )));
    }

    if !has_server_entrypoint_token(&without_home) {
        return Err(DeskError::Transport(format!(
            "Nara server PID {pid} command line does not match Nara server"
        )));
    }

    Ok(())
}

fn has_server_entrypoint_token(command_without_home: &str) -> bool {
    for raw_token in command_without_home.split_whitespace() {
        let token = raw_token.trim_matches(|c| c == '"' || c == '\'');
        if token.is_empty() || token.starts_with('-') {
            continue;
        }
        let lower = token.to_ascii_lowercase();
        let base = lower.rsplit(['/', '\\']).next().unwrap_or(&lower);
        if matches!(
            base,
            "af-desk-server"
                | "af-desk-server.exe"
                | "cli.js"
                | "server.js"
                | "codeden"
                | "afdesk"
                | "agentflow"
                | "agentflow-desk"
                | "desk-server"
        ) {
            return true;
        }
        if lower.contains("apps/cli/src/")
            || lower.contains("apps/server/src/")
            || lower.contains("desk-server/")
        {
            return true;
        }
    }
    false
}

fn split_home_arg(normalized_cmd: &str) -> (String, Option<String>) {
    let mut cmd = normalized_cmd.to_string();
    let mut extracted = None;
    for flag in ["--home", "--data-dir", "--lock-home"] {
        let (next_cmd, val) = strip_flag_arg(&cmd, flag);
        cmd = next_cmd;
        if extracted.is_none() {
            extracted = val;
        }
    }
    (cmd, extracted)
}

fn strip_flag_arg(cmd: &str, flag: &str) -> (String, Option<String>) {
    for sep in [' ', '='] {
        let pat = format!(" {flag}{sep}");
        if let Some(idx) = cmd.find(&pat) {
            let val_start = idx + pat.len();
            let rest = &cmd[val_start..];
            let val_len = rest.find(" --").unwrap_or(rest.len());
            let value = rest[..val_len]
                .trim()
                .trim_matches(|c| c == '"' || c == '\'')
                .to_string();
            let mut stripped = String::with_capacity(cmd.len());
            stripped.push_str(&cmd[..idx]);
            stripped.push_str(&rest[val_len..]);
            return (stripped, (!value.is_empty()).then_some(value));
        }
    }
    (cmd.to_string(), None)
}

fn paths_equivalent(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

fn parse_ps_meta_line(raw: &str) -> Option<(u32, String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut parts = trimmed.split_whitespace();
    let uid: u32 = parts.next()?.parse().ok()?;
    let state = parts.next()?.to_string();
    let start_parts: Vec<&str> = parts.collect();
    if start_parts.is_empty() {
        return None;
    }
    Some((uid, state, start_parts.join(" ")))
}

fn normalize_whitespace(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_lstart_utc_secs(raw: &str) -> Option<i64> {
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if parts.len() != 5 {
        return None;
    }
    let month = match parts[1] {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    let day: u32 = parts[2].parse().ok()?;
    let (hour, min, sec) = parse_hms(parts[3])?;
    let year: i64 = parts[4].parse().ok()?;
    if !(1..=31).contains(&day) || !(1970..=9999).contains(&year) {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + i64::from(hour) * 3_600 + i64::from(min) * 60 + i64::from(sec))
}

fn parse_iso8601_utc_secs(raw: &str) -> Option<i64> {
    let trimmed = raw.trim();
    let t_pos = trimmed.find(['T', 't'])?;
    let date_part = &trimmed[..t_pos];
    let time_tz_part = &trimmed[t_pos + 1..];

    let mut date_iter = date_part.split('-');
    let year: i64 = date_iter.next()?.parse().ok()?;
    let month: u32 = date_iter.next()?.parse().ok()?;
    let day: u32 = date_iter.next()?.parse().ok()?;
    if date_iter.next().is_some()
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(1970..=9999).contains(&year)
    {
        return None;
    }

    let (time_with_frac, tz_offset_secs) =
        if let Some(stripped) = time_tz_part.strip_suffix(['Z', 'z']) {
            (stripped, 0i64)
        } else {
            let pos = time_tz_part.rfind(['+', '-'])?;
            let offset = parse_tz_offset_secs(&time_tz_part[pos..])?;
            (&time_tz_part[..pos], offset)
        };

    let hms_part = time_with_frac.split('.').next().unwrap_or(time_with_frac);
    let (hour, min, sec) = parse_hms(hms_part)?;
    let days = days_from_civil(year, month, day);
    let utc_secs = days * 86_400 + i64::from(hour) * 3_600 + i64::from(min) * 60 + i64::from(sec)
        - tz_offset_secs;
    Some(utc_secs)
}

fn parse_tz_offset_secs(raw: &str) -> Option<i64> {
    let sign = match raw.as_bytes().first().copied()? {
        b'+' => 1i64,
        b'-' => -1i64,
        _ => return None,
    };
    let rest = &raw[1..];
    let (hh, mm) = if let Some((h, m)) = rest.split_once(':') {
        (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?)
    } else if rest.len() == 4 {
        (
            rest[..2].parse::<i64>().ok()?,
            rest[2..].parse::<i64>().ok()?,
        )
    } else {
        return None;
    };
    if !(0..=23).contains(&hh) || !(0..=59).contains(&mm) {
        return None;
    }
    Some(sign * (hh * 3_600 + mm * 60))
}

fn parse_hms(raw: &str) -> Option<(u32, u32, u32)> {
    let mut parts = raw.split(':');
    let h: u32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let s: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || h > 23 || m > 59 || s > 60 {
        return None;
    }
    Some((h, m, s))
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m_adj = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * m_adj + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_identity(cmd: &str, start_time: &str) -> ProcessIdentity {
        ProcessIdentity {
            uid: 501,
            state: "S".to_string(),
            start_time: start_time.to_string(),
            command_line: cmd.to_string(),
        }
    }

    #[test]
    fn parses_lstart_and_iso8601_utc_timestamps_consistently() {
        let lstart = parse_lstart_utc_secs("Thu Nov 26 22:20:11 2026").unwrap();
        let iso_z = parse_iso8601_utc_secs("2026-11-26T22:20:11.456Z").unwrap();
        let iso_off = parse_iso8601_utc_secs("2026-11-27T07:20:11+09:00").unwrap();
        assert_eq!(lstart, iso_z);
        assert_eq!(lstart, iso_off);
    }

    #[test]
    fn verify_server_process_identity_rejects_recycled_pid_and_port_squatting() {
        let home = Path::new("/tmp/My Desk Home");
        let cmd =
            "/opt/homebrew/bin/node /app/cli.js --no-open --home /tmp/My Desk Home --port 4317";
        let live = sample_identity(cmd, "Thu Nov 26 22:20:10 2026");

        verify_server_process_identity(4242, 501, home, "2026-11-26T22:20:12.000Z", &live, None)
            .expect("matching server process should pass");

        let wrong_uid = ProcessIdentity {
            uid: 502,
            ..live.clone()
        };
        assert!(
            verify_server_process_identity(
                4242,
                501,
                home,
                "2026-11-26T22:20:12.000Z",
                &wrong_uid,
                None,
            )
            .is_err()
        );

        let zombie = ProcessIdentity {
            state: "Z+".to_string(),
            ..live.clone()
        };
        assert!(
            verify_server_process_identity(
                4242,
                501,
                home,
                "2026-11-26T22:20:12.000Z",
                &zombie,
                None,
            )
            .is_err()
        );

        let recycled_after = sample_identity(cmd, "Thu Nov 26 22:21:00 2026");
        assert!(
            verify_server_process_identity(
                4242,
                501,
                home,
                "2026-11-26T22:20:12.000Z",
                &recycled_after,
                None,
            )
            .is_err()
        );

        let recycled_old = sample_identity(cmd, "Thu Nov 26 10:00:00 2026");
        assert!(
            verify_server_process_identity(
                4242,
                501,
                home,
                "2026-11-26T22:20:12.000Z",
                &recycled_old,
                None,
            )
            .is_err()
        );

        let unrelated_cmd = sample_identity("/bin/sleep 999", "Thu Nov 26 22:20:10 2026");
        assert!(
            verify_server_process_identity(
                4242,
                501,
                home,
                "2026-11-26T22:20:12.000Z",
                &unrelated_cmd,
                None,
            )
            .is_err()
        );

        let spoofed_home_arg =
            sample_identity("/bin/sleep --home /tmp/codeden", "Thu Nov 26 22:20:10 2026");
        assert!(
            verify_server_process_identity(
                4242,
                501,
                Path::new("/tmp/codeden"),
                "2026-11-26T22:20:12.000Z",
                &spoofed_home_arg,
                None,
            )
            .is_err()
        );

        let different_home = sample_identity(
            "/opt/homebrew/bin/node /app/cli.js --no-open --home /tmp/My Desk Home 2 --port 4317",
            "Thu Nov 26 22:20:10 2026",
        );
        assert!(
            verify_server_process_identity(
                4242,
                501,
                home,
                "2026-11-26T22:20:12.000Z",
                &different_home,
                None,
            )
            .is_err()
        );

        let backend_mismatch = DesktopBackendRecordView {
            pid: 4242,
            start_time: "Thu Nov 26 22:19:00 2026".to_string(),
            command_line: cmd.to_string(),
        };
        assert!(
            verify_server_process_identity(
                4242,
                501,
                home,
                "2026-11-26T22:20:12.000Z",
                &live,
                Some(&backend_mismatch),
            )
            .is_err()
        );
    }

    #[test]
    fn verify_server_command_line_accepts_af_desk_server_and_data_lock_flags() {
        let home = Path::new("/tmp/My Desk Home");
        verify_server_command_line(
            4242,
            r#"af-desk-server --home "/tmp/My Desk Home" --port 4317"#,
            home,
        )
        .expect("af-desk-server with matching --home should pass");

        verify_server_command_line(
            4242,
            r#"/Applications/AgentFlow.app/Contents/Resources/bin/af-desk-server --data-dir="/tmp/My Desk Home" --port 4317"#,
            home,
        )
        .expect("af-desk-server with matching --data-dir= should pass");

        verify_server_command_line(
            4242,
            r#"C:\AgentFlow\bin\af-desk-server.exe --lock-home "/tmp/My Desk Home" --port 4317"#,
            home,
        )
        .expect("af-desk-server.exe with matching --lock-home should pass");

        assert!(
            verify_server_command_line(
                4242,
                r#"af-desk-server --home "/tmp/Other Desk Home" --port 4317"#,
                home,
            )
            .is_err()
        );
        assert!(
            verify_server_command_line(
                4242,
                r#"af-desk-server --data-dir /tmp/Other --port 4317"#,
                home,
            )
            .is_err()
        );
        assert!(
            verify_server_command_line(
                4242,
                r#"af-desk-server --lock-home=/tmp/Other --port 4317"#,
                home,
            )
            .is_err()
        );
        assert!(
            verify_server_command_line(
                4242,
                r#"/bin/sleep --data-dir "/tmp/My Desk Home" --port 4317"#,
                home,
            )
            .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn parse_live_ps_meta_rejects_empty_or_invalid_stdout() {
        assert!(parse_live_ps_meta(4242, "").is_err());
        assert!(parse_live_ps_meta(4242, "   \n").is_err());
        assert!(parse_live_ps_meta(4242, "501 S\n").is_err());
        assert!(parse_live_ps_meta(4242, "not-a-uid S Mon Apr 20 12:34:56 2026\n").is_err());
        let parsed =
            parse_live_ps_meta(4242, "501 Ss Mon Apr 20 12:34:56 2026\n").expect("valid metadata");
        assert_eq!(parsed.0, 501);
        assert_eq!(parsed.1, "Ss");
        assert_eq!(parsed.2, "Mon Apr 20 12:34:56 2026");
    }

    #[cfg(unix)]
    #[test]
    fn classify_missing_or_error_distinguishes_absent_pid_from_ps_failure() {
        assert!(matches!(
            classify_missing_or_error(4242, "meta", Some(1), b"\n", b""),
            Ok(None)
        ));
        assert!(
            classify_missing_or_error(4242, "meta", Some(1), b"", b"ps: operation not permitted")
                .is_err()
        );
        assert!(classify_missing_or_error(4242, "meta", Some(2), b"", b"").is_err());
        assert!(classify_missing_or_error(4242, "args", None, b"", b"").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn inspect_process_reads_live_self_process_and_ignores_protected_or_dead() {
        assert!(inspect_process(0).unwrap().is_none());
        assert!(inspect_process(1).unwrap().is_none());
        let mut exited = std::process::Command::new("/usr/bin/true")
            .spawn()
            .expect("spawn exited helper");
        let dead_pid = exited.id();
        assert!(exited.wait().expect("reap helper").success());
        assert!(inspect_process(dead_pid).unwrap().is_none());

        let self_id = inspect_process(std::process::id())
            .unwrap()
            .expect("current test process should be inspectable");
        assert!(!self_id.start_time.is_empty());
        assert!(!self_id.command_line.is_empty());
        assert!(parse_lstart_utc_secs(&self_id.start_time).is_some());
    }
}
