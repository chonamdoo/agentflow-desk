use std::fs;
use std::io::ErrorKind;
use std::process::Stdio;
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub(crate) const PGID_POLL_INTERVAL: Duration = Duration::from_millis(25);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProcessIdentity {
    pub pgid: u32,
    pub lstart: String,
    pub exe: String,
    pub boot_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RestartCheckIdentity {
    pub pgid: u32,
    pub boot_id: String,
    pub leader_lstart: String,
    pub restore_generation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VerifiedCliProcessIdentity {
    pub pid: u32,
    pub pgid: u32,
    pub start_time: Option<String>,
    pub boot_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReapOutcome {
    Reaped,
    AlreadyGone,
    StillAlive,
}

impl ReapOutcome {
    pub fn is_gone(self) -> bool {
        matches!(self, Self::Reaped | Self::AlreadyGone)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestartReapOutcome {
    Reaped,
    AlreadyGone,
    ClearMismatch,
    UnprovableAlive,
}

pub fn is_safe_child_pgid(pgid: u32) -> bool {
    pgid > 1 && pgid <= i32::MAX as u32 && pgid != std::process::id()
}

#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IdentityFormat {
    Current,
    BeforeBootSessionId,
}

#[cfg(unix)]
fn cached_boot_id() -> Option<&'static str> {
    static BOOT_ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    if let Some(id) = BOOT_ID.get() {
        return Some(id.as_str());
    }
    let id = read_boot_id(IdentityFormat::Current)?;
    let _ = BOOT_ID.set(id);
    BOOT_ID.get().map(String::as_str)
}

#[cfg(unix)]
pub fn current_boot_id() -> Option<String> {
    cached_boot_id().map(ToString::to_string)
}

#[cfg(unix)]
fn read_boot_id(format: IdentityFormat) -> Option<String> {
    if let Ok(raw) = fs::read_to_string("/proc/sys/kernel/random/boot_id") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    let boot_key = match format {
        IdentityFormat::Current => "kern.bootsessionuuid",
        IdentityFormat::BeforeBootSessionId => "kern.boottime",
    };
    for sysctl_bin in ["/usr/sbin/sysctl", "/sbin/sysctl", "sysctl"] {
        if let Ok(out) = std::process::Command::new(sysctl_bin)
            .args(["-n", boot_key])
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            && out.status.success()
        {
            let val = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !val.is_empty() {
                return Some(val);
            }
        }
    }
    None
}

#[cfg(not(unix))]
pub fn current_boot_id() -> Option<String> {
    None
}

#[cfg(unix)]
pub fn capture_leader_lstart(pgid: u32) -> Option<String> {
    read_leader_lstart(pgid, IdentityFormat::Current)
}

#[cfg(unix)]
fn read_leader_lstart(pgid: u32, format: IdentityFormat) -> Option<String> {
    if !is_safe_child_pgid(pgid) {
        return None;
    }
    let pid_arg = pgid.to_string();
    for ps_bin in ["/bin/ps", "/usr/bin/ps", "ps"] {
        let Ok(stat_out) = std::process::Command::new(ps_bin)
            .args(["-p", pid_arg.as_str(), "-o", "stat="])
            .env("TZ", "UTC")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            continue;
        };
        if !stat_out.status.success() {
            return None;
        }
        let stat = String::from_utf8_lossy(&stat_out.stdout).trim().to_string();
        if stat.is_empty() || stat.starts_with('Z') || stat.starts_with('z') {
            return None;
        }
        let mut lstart_cmd = std::process::Command::new(ps_bin);
        if format == IdentityFormat::Current {
            lstart_cmd.env("TZ", "UTC");
        }
        let Ok(out) = lstart_cmd
            .args(["-p", pid_arg.as_str(), "-o", "lstart="])
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            return None;
        };
        if !out.status.success() {
            return None;
        }
        let lstart = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if lstart.is_empty() {
            return None;
        }
        return Some(lstart);
    }
    None
}

#[cfg(not(unix))]
pub fn capture_leader_lstart(_pgid: u32) -> Option<String> {
    None
}

#[cfg(unix)]
struct CliProcessPs {
    is_zombie: bool,
    pgid: u32,
    lstart: String,
}

#[cfg(unix)]
fn capture_cli_ps(pid: u32) -> Option<CliProcessPs> {
    if !is_safe_child_pgid(pid) {
        return None;
    }
    let pid_arg = pid.to_string();
    for ps_bin in ["/bin/ps", "/usr/bin/ps", "ps"] {
        let Ok(out) = std::process::Command::new(ps_bin)
            .args([
                "-p",
                pid_arg.as_str(),
                "-o",
                "stat=",
                "-o",
                "pgid=",
                "-o",
                "lstart=",
            ])
            .env("TZ", "UTC")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            continue;
        };
        if !out.status.success() {
            return None;
        }
        let raw = String::from_utf8_lossy(&out.stdout);
        let line = raw.trim();
        let (stat, rest) = line.split_once(char::is_whitespace)?;
        if stat.is_empty() {
            return None;
        }
        let is_zombie = stat.starts_with('Z') || stat.starts_with('z');
        let (pgid_str, rest) = rest.trim_start().split_once(char::is_whitespace)?;
        let pgid = pgid_str.parse::<u32>().ok()?;
        let lstart = rest.trim();
        if lstart.is_empty() {
            return None;
        }
        return Some(CliProcessPs {
            is_zombie,
            pgid,
            lstart: lstart.to_string(),
        });
    }
    None
}

#[cfg(unix)]
fn is_process_group_all_zombies_or_gone(pgid: u32) -> bool {
    if !is_safe_child_pgid(pgid) {
        return false;
    }
    let group = pgid.to_string();
    for ps_bin in ["/bin/ps", "/usr/bin/ps", "ps"] {
        let out = match std::process::Command::new(ps_bin)
            .args(["-ax", "-o", "pgid=", "-o", "stat="])
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        {
            Ok(out) => out,
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(_) => return false,
        };
        if !out.status.success() {
            return false;
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        if stdout.trim().is_empty() {
            return false;
        }
        return !stdout.lines().any(|line| {
            let mut columns = line.split_whitespace();
            columns.next() == Some(group.as_str())
                && match columns.next() {
                    Some(stat) => !stat.starts_with('Z') && !stat.starts_with('z'),
                    None => true,
                }
        });
    }
    false
}

#[cfg(unix)]
fn current_self_pgid() -> Option<u32> {
    let pid_arg = std::process::id().to_string();
    for ps_bin in ["/bin/ps", "/usr/bin/ps", "ps"] {
        let Ok(out) = std::process::Command::new(ps_bin)
            .args(["-p", pid_arg.as_str(), "-o", "pgid="])
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            continue;
        };
        if !out.status.success() {
            return None;
        }
        let raw = String::from_utf8_lossy(&out.stdout);
        return raw.trim().parse::<u32>().ok().filter(|&pgid| pgid > 0);
    }
    None
}

#[cfg(unix)]
pub fn capture_verified_cli_process_identity(pid: u32) -> Option<VerifiedCliProcessIdentity> {
    if !is_safe_child_pgid(pid) {
        return None;
    }
    let captured = capture_cli_ps(pid);
    let pgid = captured
        .as_ref()
        .map(|info| info.pgid)
        .filter(|&pgid| is_safe_child_pgid(pgid))
        .unwrap_or(pid);
    let start_time = captured.map(|info| info.lstart);
    let boot_id = current_boot_id();
    Some(VerifiedCliProcessIdentity {
        pid,
        pgid,
        start_time,
        boot_id,
    })
}

#[cfg(not(unix))]
pub fn capture_verified_cli_process_identity(pid: u32) -> Option<VerifiedCliProcessIdentity> {
    if !is_safe_child_pgid(pid) {
        return None;
    }
    Some(VerifiedCliProcessIdentity {
        pid,
        pgid: pid,
        start_time: None,
        boot_id: None,
    })
}

#[cfg(unix)]
pub fn capture_process_identity(pgid: u32) -> Option<ProcessIdentity> {
    read_process_identity(pgid, IdentityFormat::Current)
}

#[cfg(unix)]
fn capture_identity_to_compare(expected: &ProcessIdentity) -> Option<ProcessIdentity> {
    let live = capture_process_identity(expected.pgid)?;
    if live == *expected {
        return Some(live);
    }
    Some(
        read_process_identity(expected.pgid, IdentityFormat::BeforeBootSessionId)
            .filter(|earlier| earlier == expected)
            .unwrap_or(live),
    )
}

#[cfg(not(unix))]
fn capture_identity_to_compare(_expected: &ProcessIdentity) -> Option<ProcessIdentity> {
    None
}

#[cfg(unix)]
fn read_process_identity(pgid: u32, format: IdentityFormat) -> Option<ProcessIdentity> {
    if !is_safe_child_pgid(pgid) {
        return None;
    }
    let boot_id = read_boot_id(format)?;
    let lstart = read_leader_lstart(pgid, format)?;
    let pid_arg = pgid.to_string();
    for ps_bin in ["/bin/ps", "/usr/bin/ps", "ps"] {
        let Ok(comm_out) = std::process::Command::new(ps_bin)
            .args(["-p", pid_arg.as_str(), "-o", "comm="])
            .env("TZ", "UTC")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            continue;
        };
        if !comm_out.status.success() {
            return None;
        }
        let exe = String::from_utf8_lossy(&comm_out.stdout).trim().to_string();
        if exe.is_empty() {
            return None;
        }
        return Some(ProcessIdentity {
            pgid,
            lstart,
            exe,
            boot_id,
        });
    }
    None
}

#[cfg(not(unix))]
pub fn capture_process_identity(_pgid: u32) -> Option<ProcessIdentity> {
    None
}

pub fn capture_restart_check_identity(
    pgid: u32,
    restore_generation: &str,
) -> Option<RestartCheckIdentity> {
    if !is_safe_child_pgid(pgid) {
        return None;
    }
    let boot_id = current_boot_id()?;
    let leader_lstart = capture_leader_lstart(pgid)?;
    Some(RestartCheckIdentity {
        pgid,
        boot_id,
        leader_lstart,
        restore_generation: restore_generation.to_string(),
    })
}

pub fn verify_process_identity(expected: &ProcessIdentity) -> bool {
    if !is_safe_child_pgid(expected.pgid) {
        return false;
    }
    capture_identity_to_compare(expected).is_some_and(|live| live == *expected)
}

#[cfg(unix)]
pub(crate) fn signal_process_group(pgid: u32, signal: &str) -> bool {
    if !is_safe_child_pgid(pgid) {
        return false;
    }
    let sig_arg = format!("-{signal}");
    let target = format!("-{pgid}");
    for kill_bin in ["/bin/kill", "/usr/bin/kill"] {
        match std::process::Command::new(kill_bin)
            .args([sig_arg.as_str(), "--", target.as_str()])
            .env("LC_ALL", "C")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            Ok(status) => return status.success(),
            Err(err) => {
                if err.kind() == ErrorKind::NotFound {
                    continue;
                }
                return false;
            }
        }
    }
    false
}

#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProcessGroupProbe {
    Alive,
    Gone,
    Unknown,
}

#[cfg(unix)]
fn probe_process_group(pgid: u32) -> ProcessGroupProbe {
    if !is_safe_child_pgid(pgid) {
        return ProcessGroupProbe::Unknown;
    }
    let target = format!("-{pgid}");
    for kill_bin in ["/bin/kill", "/usr/bin/kill"] {
        match std::process::Command::new(kill_bin)
            .args(["-0", "--", target.as_str()])
            .env("LC_ALL", "C")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
        {
            Ok(out) => {
                if out.status.success() {
                    return ProcessGroupProbe::Alive;
                }
                let stderr = String::from_utf8_lossy(&out.stderr).to_ascii_lowercase();
                if stderr.contains("operation not permitted") || stderr.contains("eperm") {
                    return ProcessGroupProbe::Alive;
                }
                if stderr.contains("no such process") || stderr.contains("esrch") {
                    return ProcessGroupProbe::Gone;
                }
                return ProcessGroupProbe::Unknown;
            }
            Err(err) => {
                if err.kind() == ErrorKind::NotFound {
                    continue;
                }
                return ProcessGroupProbe::Unknown;
            }
        }
    }
    ProcessGroupProbe::Unknown
}

#[cfg(unix)]
pub fn is_process_group_alive(pgid: u32) -> bool {
    matches!(probe_process_group(pgid), ProcessGroupProbe::Alive)
}

#[cfg(not(unix))]
pub fn is_process_group_alive(_pgid: u32) -> bool {
    false
}

#[cfg(unix)]
fn is_process_group_gone_or_reused(identity: &ProcessIdentity) -> bool {
    if matches!(probe_process_group(identity.pgid), ProcessGroupProbe::Gone) {
        return true;
    }
    matches!(
        capture_identity_to_compare(identity),
        Some(live) if live != *identity
    )
}

#[cfg(unix)]
pub async fn reap_verified_process_group_async(
    identity: &ProcessIdentity,
    grace: Duration,
) -> ReapOutcome {
    if identity.pgid == std::process::id() {
        return ReapOutcome::AlreadyGone;
    }
    if !is_safe_child_pgid(identity.pgid) {
        return ReapOutcome::StillAlive;
    }
    if let Some(ref boot_id) = current_boot_id()
        && boot_id != &identity.boot_id
        && read_boot_id(IdentityFormat::BeforeBootSessionId).as_ref() != Some(&identity.boot_id)
    {
        return ReapOutcome::AlreadyGone;
    }
    if is_process_group_gone_or_reused(identity) {
        return ReapOutcome::AlreadyGone;
    }
    if !verify_process_identity(identity) {
        return ReapOutcome::StillAlive;
    }
    let pgid = identity.pgid;
    let _ = signal_process_group(pgid, "TERM");
    let deadline = tokio::time::Instant::now() + grace;
    loop {
        if is_process_group_gone_or_reused(identity) {
            return ReapOutcome::Reaped;
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            break;
        }
        tokio::time::sleep(PGID_POLL_INTERVAL.min(deadline - now)).await;
    }
    let reused_by_other = matches!(
        capture_identity_to_compare(identity),
        Some(live) if live != *identity
    );
    if reused_by_other {
        return ReapOutcome::Reaped;
    }
    let _ = signal_process_group(pgid, "KILL");
    let kill_deadline = tokio::time::Instant::now() + Duration::from_millis(250);
    loop {
        if is_process_group_gone_or_reused(identity) {
            return ReapOutcome::Reaped;
        }
        let now = tokio::time::Instant::now();
        if now >= kill_deadline {
            return ReapOutcome::StillAlive;
        }
        tokio::time::sleep(PGID_POLL_INTERVAL.min(kill_deadline - now)).await;
    }
}

#[cfg(not(unix))]
pub async fn reap_verified_process_group_async(
    _identity: &ProcessIdentity,
    _grace: Duration,
) -> ReapOutcome {
    ReapOutcome::StillAlive
}

#[cfg(unix)]
fn check_restart_identity_state(
    expected: &RestartCheckIdentity,
    current_restore_generation: &str,
    current_boot: Option<&str>,
) -> Option<RestartReapOutcome> {
    if !is_safe_child_pgid(expected.pgid)
        || expected.boot_id.is_empty()
        || expected.leader_lstart.is_empty()
    {
        return Some(RestartReapOutcome::ClearMismatch);
    }
    if expected.restore_generation != current_restore_generation {
        return Some(RestartReapOutcome::ClearMismatch);
    }
    match current_boot {
        Some(boot) if boot != expected.boot_id => {
            return Some(RestartReapOutcome::ClearMismatch);
        }
        None => {
            return Some(
                if matches!(probe_process_group(expected.pgid), ProcessGroupProbe::Gone) {
                    RestartReapOutcome::AlreadyGone
                } else {
                    RestartReapOutcome::UnprovableAlive
                },
            );
        }
        Some(_) => {}
    }
    if matches!(probe_process_group(expected.pgid), ProcessGroupProbe::Gone) {
        return Some(RestartReapOutcome::AlreadyGone);
    }
    match capture_leader_lstart(expected.pgid) {
        Some(live_lstart) if live_lstart == expected.leader_lstart => None,
        Some(_) => Some(RestartReapOutcome::ClearMismatch),
        None => Some(
            if matches!(probe_process_group(expected.pgid), ProcessGroupProbe::Gone) {
                RestartReapOutcome::AlreadyGone
            } else {
                RestartReapOutcome::UnprovableAlive
            },
        ),
    }
}

#[cfg(unix)]
pub async fn reap_restart_process_group_async(
    expected: &RestartCheckIdentity,
    current_restore_generation: &str,
    grace: Duration,
) -> RestartReapOutcome {
    let current_boot = current_boot_id();
    if let Some(outcome) = check_restart_identity_state(
        expected,
        current_restore_generation,
        current_boot.as_deref(),
    ) {
        return outcome;
    }
    let pgid = expected.pgid;
    let _ = signal_process_group(pgid, "TERM");
    let deadline = tokio::time::Instant::now() + grace;
    loop {
        if matches!(probe_process_group(pgid), ProcessGroupProbe::Gone) {
            return RestartReapOutcome::Reaped;
        }
        if let Some(outcome) = check_restart_identity_state(
            expected,
            current_restore_generation,
            current_boot_id().as_deref(),
        ) {
            match outcome {
                RestartReapOutcome::AlreadyGone => return RestartReapOutcome::Reaped,
                RestartReapOutcome::UnprovableAlive => {}
                RestartReapOutcome::Reaped | RestartReapOutcome::ClearMismatch => return outcome,
            }
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            break;
        }
        tokio::time::sleep(PGID_POLL_INTERVAL.min(deadline - now)).await;
    }
    if let Some(outcome) = check_restart_identity_state(
        expected,
        current_restore_generation,
        current_boot_id().as_deref(),
    ) {
        return if outcome == RestartReapOutcome::AlreadyGone {
            RestartReapOutcome::Reaped
        } else {
            outcome
        };
    }
    let _ = signal_process_group(pgid, "KILL");
    let kill_deadline = tokio::time::Instant::now() + Duration::from_millis(250);
    loop {
        if matches!(probe_process_group(pgid), ProcessGroupProbe::Gone) {
            return RestartReapOutcome::Reaped;
        }
        let now = tokio::time::Instant::now();
        if now >= kill_deadline {
            return RestartReapOutcome::UnprovableAlive;
        }
        tokio::time::sleep(PGID_POLL_INTERVAL.min(kill_deadline - now)).await;
    }
}

#[cfg(not(unix))]
pub async fn reap_restart_process_group_async(
    _expected: &RestartCheckIdentity,
    _current_restore_generation: &str,
    _grace: Duration,
) -> RestartReapOutcome {
    RestartReapOutcome::UnprovableAlive
}

#[cfg(unix)]
fn probe_pid(pid: u32) -> ProcessGroupProbe {
    if pid <= 1 || pid > i32::MAX as u32 {
        return ProcessGroupProbe::Unknown;
    }
    let target = pid.to_string();
    for kill_bin in ["/bin/kill", "/usr/bin/kill"] {
        match std::process::Command::new(kill_bin)
            .args(["-0", "--", target.as_str()])
            .env("LC_ALL", "C")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
        {
            Ok(out) => {
                if out.status.success() {
                    return ProcessGroupProbe::Alive;
                }
                let stderr = String::from_utf8_lossy(&out.stderr).to_ascii_lowercase();
                if stderr.contains("operation not permitted") || stderr.contains("eperm") {
                    return ProcessGroupProbe::Alive;
                }
                if stderr.contains("no such process") || stderr.contains("esrch") {
                    return ProcessGroupProbe::Gone;
                }
                return ProcessGroupProbe::Unknown;
            }
            Err(err) => {
                if err.kind() == ErrorKind::NotFound {
                    continue;
                }
                return ProcessGroupProbe::Unknown;
            }
        }
    }
    ProcessGroupProbe::Unknown
}

#[cfg(unix)]
fn leader_gone_outcome(expected: &VerifiedCliProcessIdentity) -> RestartReapOutcome {
    if !is_safe_child_pgid(expected.pgid) {
        return RestartReapOutcome::ClearMismatch;
    }
    if matches!(current_self_pgid(), Some(self_pgid) if expected.pgid == self_pgid) {
        return RestartReapOutcome::ClearMismatch;
    }
    if matches!(probe_process_group(expected.pgid), ProcessGroupProbe::Gone) {
        return RestartReapOutcome::AlreadyGone;
    }
    if is_process_group_all_zombies_or_gone(expected.pgid) {
        return RestartReapOutcome::AlreadyGone;
    }
    RestartReapOutcome::UnprovableAlive
}

#[cfg(unix)]
fn check_cli_process_identity_state(
    expected: &VerifiedCliProcessIdentity,
    current_boot: Option<&str>,
) -> Option<RestartReapOutcome> {
    let expected_boot = expected
        .boot_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let (Some(exp_boot), Some(live_boot)) = (expected_boot, current_boot)
        && live_boot != exp_boot
    {
        return Some(RestartReapOutcome::ClearMismatch);
    }
    if expected.pid <= 1
        || expected.pid > i32::MAX as u32
        || expected.pgid <= 1
        || expected.pgid > i32::MAX as u32
    {
        return Some(RestartReapOutcome::ClearMismatch);
    }
    let self_pid = std::process::id();
    if expected.pid == self_pid {
        return Some(RestartReapOutcome::ClearMismatch);
    }
    if probe_pid(expected.pid) == ProcessGroupProbe::Gone {
        return Some(leader_gone_outcome(expected));
    }
    let (Some(_), Some(_)) = (expected_boot, current_boot) else {
        return Some(RestartReapOutcome::UnprovableAlive);
    };
    let Some(expected_start) = expected
        .start_time
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Some(RestartReapOutcome::UnprovableAlive);
    };
    let Some(live) = capture_cli_ps(expected.pid) else {
        if probe_pid(expected.pid) == ProcessGroupProbe::Gone {
            return Some(leader_gone_outcome(expected));
        }
        return Some(RestartReapOutcome::UnprovableAlive);
    };
    if live.lstart != expected_start {
        return Some(RestartReapOutcome::ClearMismatch);
    }
    if expected.pgid == self_pid || expected.pid != expected.pgid || live.pgid != expected.pgid {
        return Some(RestartReapOutcome::UnprovableAlive);
    }
    match current_self_pgid() {
        Some(self_pgid) if expected.pgid == self_pgid => {
            return Some(RestartReapOutcome::ClearMismatch);
        }
        None => {
            return Some(RestartReapOutcome::UnprovableAlive);
        }
        Some(_) => {}
    }
    if live.is_zombie && is_process_group_all_zombies_or_gone(expected.pgid) {
        return Some(RestartReapOutcome::AlreadyGone);
    }
    None
}

#[cfg(unix)]
pub fn probe_verified_cli_process_state(
    expected: &VerifiedCliProcessIdentity,
) -> RestartReapOutcome {
    check_cli_process_identity_state(expected, cached_boot_id())
        .unwrap_or(RestartReapOutcome::UnprovableAlive)
}

#[cfg(not(unix))]
pub fn probe_verified_cli_process_state(
    _expected: &VerifiedCliProcessIdentity,
) -> RestartReapOutcome {
    RestartReapOutcome::UnprovableAlive
}

#[cfg(unix)]
fn check_cli_group_reap_progress(
    expected: &VerifiedCliProcessIdentity,
    current_boot: Option<&str>,
) -> Option<RestartReapOutcome> {
    if matches!(probe_process_group(expected.pgid), ProcessGroupProbe::Gone) {
        return Some(RestartReapOutcome::Reaped);
    }
    match check_cli_process_identity_state(expected, current_boot) {
        Some(RestartReapOutcome::AlreadyGone) => {
            if is_process_group_all_zombies_or_gone(expected.pgid) {
                Some(RestartReapOutcome::Reaped)
            } else {
                None
            }
        }
        Some(RestartReapOutcome::UnprovableAlive) => None,
        Some(outcome @ (RestartReapOutcome::Reaped | RestartReapOutcome::ClearMismatch)) => {
            Some(outcome)
        }
        None => None,
    }
}

#[cfg(unix)]
fn check_cli_group_pre_kill_state(
    expected: &VerifiedCliProcessIdentity,
    current_boot: Option<&str>,
) -> Option<RestartReapOutcome> {
    if matches!(probe_process_group(expected.pgid), ProcessGroupProbe::Gone) {
        return Some(RestartReapOutcome::Reaped);
    }
    match check_cli_process_identity_state(expected, current_boot) {
        Some(RestartReapOutcome::AlreadyGone) => {
            if is_process_group_all_zombies_or_gone(expected.pgid) {
                Some(RestartReapOutcome::Reaped)
            } else {
                Some(RestartReapOutcome::UnprovableAlive)
            }
        }
        Some(RestartReapOutcome::UnprovableAlive) => {
            if probe_pid(expected.pid) == ProcessGroupProbe::Gone {
                if !is_safe_child_pgid(expected.pgid) {
                    return Some(RestartReapOutcome::ClearMismatch);
                }
                match current_self_pgid() {
                    Some(self_pgid) if expected.pgid == self_pgid => {
                        Some(RestartReapOutcome::ClearMismatch)
                    }
                    None => Some(RestartReapOutcome::UnprovableAlive),
                    Some(_) => None,
                }
            } else {
                Some(RestartReapOutcome::UnprovableAlive)
            }
        }
        Some(outcome) => Some(outcome),
        None => None,
    }
}

#[cfg(unix)]
pub async fn reap_verified_cli_process_group_async(
    expected: &VerifiedCliProcessIdentity,
    grace: Duration,
) -> RestartReapOutcome {
    let check = {
        let exp = expected.clone();
        tokio::task::spawn_blocking(move || {
            check_cli_process_identity_state(&exp, cached_boot_id())
        })
        .await
        .unwrap_or(Some(RestartReapOutcome::UnprovableAlive))
    };
    if let Some(outcome) = check {
        return outcome;
    }
    let pgid = expected.pgid;
    let _ = tokio::task::spawn_blocking(move || signal_process_group(pgid, "TERM")).await;
    let deadline = tokio::time::Instant::now() + grace;
    loop {
        let progress = {
            let exp = expected.clone();
            tokio::task::spawn_blocking(move || {
                check_cli_group_reap_progress(&exp, cached_boot_id())
            })
            .await
            .unwrap_or(None)
        };
        if let Some(outcome) = progress {
            return outcome;
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            break;
        }
        tokio::time::sleep(PGID_POLL_INTERVAL.min(deadline - now)).await;
    }
    let pre_kill = {
        let exp = expected.clone();
        tokio::task::spawn_blocking(move || check_cli_group_pre_kill_state(&exp, cached_boot_id()))
            .await
            .unwrap_or(Some(RestartReapOutcome::UnprovableAlive))
    };
    if let Some(outcome) = pre_kill {
        return outcome;
    }
    let _ = tokio::task::spawn_blocking(move || signal_process_group(pgid, "KILL")).await;
    let kill_deadline = tokio::time::Instant::now() + Duration::from_millis(250);
    loop {
        let progress = {
            let exp = expected.clone();
            tokio::task::spawn_blocking(move || {
                check_cli_group_reap_progress(&exp, cached_boot_id())
            })
            .await
            .unwrap_or(None)
        };
        if let Some(outcome) = progress {
            return outcome;
        }
        let now = tokio::time::Instant::now();
        if now >= kill_deadline {
            return RestartReapOutcome::UnprovableAlive;
        }
        tokio::time::sleep(PGID_POLL_INTERVAL.min(kill_deadline - now)).await;
    }
}

#[cfg(not(unix))]
pub async fn reap_verified_cli_process_group_async(
    _expected: &VerifiedCliProcessIdentity,
    _grace: Duration,
) -> RestartReapOutcome {
    RestartReapOutcome::UnprovableAlive
}
