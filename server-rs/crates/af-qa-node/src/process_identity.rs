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
pub struct OwnedProcessIdentity {
    pub process: ProcessIdentity,
    pub owner_marker: String,
    pub restore_generation: String,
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
pub enum OwnedReapOutcome {
    Reaped,
    AlreadyGone,
    IdentityMismatch,
    StillAlive,
}

pub fn is_safe_child_pgid(pgid: u32) -> bool {
    pgid > 1 && pgid <= i32::MAX as u32 && pgid != std::process::id()
}

#[cfg(unix)]
pub fn current_boot_id() -> Option<String> {
    if let Ok(raw) = fs::read_to_string("/proc/sys/kernel/random/boot_id") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    for sysctl_bin in ["/usr/sbin/sysctl", "/sbin/sysctl", "sysctl"] {
        if let Ok(out) = std::process::Command::new(sysctl_bin)
            .args(["-n", "kern.boottime"])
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
pub fn capture_process_identity(pgid: u32) -> Option<ProcessIdentity> {
    if !is_safe_child_pgid(pgid) {
        return None;
    }
    let boot_id = current_boot_id()?;
    let pid_arg = pgid.to_string();
    for ps_bin in ["/bin/ps", "/usr/bin/ps", "ps"] {
        let Ok(stat_out) = std::process::Command::new(ps_bin)
            .args(["-p", pid_arg.as_str(), "-o", "stat="])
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
        let Ok(out) = std::process::Command::new(ps_bin)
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
        let Ok(comm_out) = std::process::Command::new(ps_bin)
            .args(["-p", pid_arg.as_str(), "-o", "comm="])
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            return None;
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

#[cfg(target_os = "linux")]
pub fn read_process_env_var(pid: u32, key: &str) -> Option<String> {
    if !is_safe_child_pgid(pid) || key.is_empty() {
        return None;
    }
    let bytes = fs::read(format!("/proc/{pid}/environ")).ok()?;
    let prefix = format!("{key}=");
    for entry in bytes.split(|&b| b == 0) {
        if let Ok(text) = std::str::from_utf8(entry)
            && let Some(val) = text.strip_prefix(&prefix)
        {
            return Some(val.to_string());
        }
    }
    None
}

#[cfg(all(unix, not(target_os = "linux")))]
pub fn read_process_env_var(pid: u32, key: &str) -> Option<String> {
    if !is_safe_child_pgid(pid) || key.is_empty() {
        return None;
    }
    let pid_arg = pid.to_string();
    let prefix = format!("{key}=");
    for ps_bin in ["/bin/ps", "/usr/bin/ps", "ps"] {
        let Ok(out) = std::process::Command::new(ps_bin)
            .args(["-E", "-p", pid_arg.as_str(), "-ww", "-o", "command="])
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
        let text = String::from_utf8_lossy(&out.stdout);
        for token in text.split_whitespace().rev() {
            if let Some(val) = token.strip_prefix(&prefix) {
                return Some(val.to_string());
            }
        }
        return None;
    }
    None
}

#[cfg(not(unix))]
pub fn read_process_env_var(_pid: u32, _key: &str) -> Option<String> {
    None
}

pub fn capture_owned_process_identity(
    pgid: u32,
    owner_env_key: &str,
    expected_owner_marker: &str,
    restore_generation: &str,
) -> Option<OwnedProcessIdentity> {
    if expected_owner_marker.is_empty() || !is_safe_child_pgid(pgid) {
        return None;
    }
    let process = capture_process_identity(pgid)?;
    let observed_owner = read_process_env_var(pgid, owner_env_key)?;
    if observed_owner != expected_owner_marker {
        return None;
    }
    Some(OwnedProcessIdentity {
        process,
        owner_marker: expected_owner_marker.to_string(),
        restore_generation: restore_generation.to_string(),
    })
}

pub fn verify_process_identity(expected: &ProcessIdentity) -> bool {
    if !is_safe_child_pgid(expected.pgid) {
        return false;
    }
    let Some(live) = capture_process_identity(expected.pgid) else {
        return false;
    };
    live.pgid == expected.pgid
        && live.boot_id == expected.boot_id
        && live.lstart == expected.lstart
        && live.exe == expected.exe
}

pub fn verify_owned_process_identity(
    expected: &OwnedProcessIdentity,
    owner_env_key: &str,
    current_restore_generation: &str,
) -> bool {
    if expected.owner_marker.is_empty() || expected.restore_generation != current_restore_generation
    {
        return false;
    }
    if !verify_process_identity(&expected.process) {
        return false;
    }
    read_process_env_var(expected.process.pgid, owner_env_key).as_deref()
        == Some(expected.owner_marker.as_str())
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
        capture_process_identity(identity.pgid),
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
        capture_process_identity(pgid),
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
pub async fn reap_owned_process_group_async(
    expected: &OwnedProcessIdentity,
    owner_env_key: &str,
    current_restore_generation: &str,
    grace: Duration,
) -> OwnedReapOutcome {
    if !is_safe_child_pgid(expected.process.pgid)
        || expected.owner_marker.is_empty()
        || expected.restore_generation != current_restore_generation
    {
        return OwnedReapOutcome::IdentityMismatch;
    }
    if let Some(ref boot_id) = current_boot_id()
        && boot_id != &expected.process.boot_id
    {
        return OwnedReapOutcome::IdentityMismatch;
    }
    if matches!(
        probe_process_group(expected.process.pgid),
        ProcessGroupProbe::Gone
    ) {
        return OwnedReapOutcome::AlreadyGone;
    }
    if !verify_owned_process_identity(expected, owner_env_key, current_restore_generation) {
        return OwnedReapOutcome::IdentityMismatch;
    }
    let pgid = expected.process.pgid;
    let _ = signal_process_group(pgid, "TERM");
    let deadline = tokio::time::Instant::now() + grace;
    loop {
        if matches!(probe_process_group(pgid), ProcessGroupProbe::Gone) {
            return OwnedReapOutcome::Reaped;
        }
        if !verify_owned_process_identity(expected, owner_env_key, current_restore_generation) {
            return OwnedReapOutcome::Reaped;
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            break;
        }
        tokio::time::sleep(PGID_POLL_INTERVAL.min(deadline - now)).await;
    }
    if !verify_owned_process_identity(expected, owner_env_key, current_restore_generation) {
        return OwnedReapOutcome::IdentityMismatch;
    }
    let _ = signal_process_group(pgid, "KILL");
    let kill_deadline = tokio::time::Instant::now() + Duration::from_millis(250);
    loop {
        if matches!(probe_process_group(pgid), ProcessGroupProbe::Gone) {
            return OwnedReapOutcome::Reaped;
        }
        let now = tokio::time::Instant::now();
        if now >= kill_deadline {
            return OwnedReapOutcome::StillAlive;
        }
        tokio::time::sleep(PGID_POLL_INTERVAL.min(kill_deadline - now)).await;
    }
}

#[cfg(not(unix))]
pub async fn reap_owned_process_group_async(
    _expected: &OwnedProcessIdentity,
    _owner_env_key: &str,
    _current_restore_generation: &str,
    _grace: Duration,
) -> OwnedReapOutcome {
    OwnedReapOutcome::IdentityMismatch
}
