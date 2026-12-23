#[cfg(unix)]
use std::io::ErrorKind;
#[cfg(unix)]
use std::process::Stdio;
use std::time::Duration;

#[cfg(unix)]
const PGID_POLL_INTERVAL: Duration = Duration::from_millis(20);

/// Returns `true` only when `pgid` can safely be targeted for `-pgid` process-group signaling.
pub fn is_safe_child_pgid(pgid: u32) -> bool {
    pgid > 1 && pgid <= i32::MAX as u32 && pgid != std::process::id()
}

#[cfg(unix)]
fn signal_process_target(target: &str, signal: &str) -> bool {
    let sig_arg = format!("-{signal}");
    for kill_bin in ["/bin/kill", "/usr/bin/kill"] {
        match std::process::Command::new(kill_bin)
            .args([sig_arg.as_str(), "--", target])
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
pub fn signal_process_group(pgid: u32, signal: &str) -> bool {
    if !is_safe_child_pgid(pgid) {
        return false;
    }
    let target = format!("-{pgid}");
    signal_process_target(&target, signal)
}

#[cfg(unix)]
pub fn signal_process(pid: u32, signal: &str) -> bool {
    if !is_safe_child_pgid(pid) {
        return false;
    }
    let target = pid.to_string();
    signal_process_target(&target, signal)
}

#[cfg(unix)]
pub fn is_process_group_alive(pgid: u32) -> bool {
    if !is_safe_child_pgid(pgid) {
        return false;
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
                let stderr = String::from_utf8_lossy(&out.stderr);
                return interpret_kill_probe(out.status.success(), &stderr);
            }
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
async fn finish_reap_process_group_async(pgid: u32, grace: Duration) {
    if !is_safe_child_pgid(pgid) {
        return;
    }
    let deadline = tokio::time::Instant::now() + grace;
    while is_process_group_alive(pgid) {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            let _ = signal_process_group(pgid, "KILL");
            return;
        }
        tokio::time::sleep(PGID_POLL_INTERVAL.min(deadline - now)).await;
    }
}

#[cfg(unix)]
fn finish_reap_process_group_blocking(pgid: u32, grace: Duration) {
    if !is_safe_child_pgid(pgid) {
        return;
    }
    let deadline = std::time::Instant::now() + grace;
    while is_process_group_alive(pgid) {
        let now = std::time::Instant::now();
        if now >= deadline {
            let _ = signal_process_group(pgid, "KILL");
            return;
        }
        std::thread::sleep(PGID_POLL_INTERVAL.min(deadline - now));
    }
}

#[cfg(unix)]
pub async fn reap_process_group_async(pgid: u32, grace: Duration) {
    if !is_safe_child_pgid(pgid) || !is_process_group_alive(pgid) {
        return;
    }
    let _ = signal_process_group(pgid, "TERM");
    finish_reap_process_group_async(pgid, grace).await;
}

pub async fn reap_child_process_group(pgid: Option<u32>, grace: Duration) {
    #[cfg(unix)]
    if let Some(pgid) = pgid {
        reap_process_group_async(pgid, grace).await;
    }
    #[cfg(not(unix))]
    let _ = (pgid, grace);
}

pub struct ProcessGroupGuard {
    pgid: Option<u32>,
    grace: Duration,
}

impl ProcessGroupGuard {
    pub fn new(pgid: Option<u32>, grace: Duration) -> Self {
        Self {
            pgid: pgid.filter(|&id| is_safe_child_pgid(id)),
            grace,
        }
    }

    pub fn disarm(&mut self) {
        self.pgid = None;
    }
}

impl Drop for ProcessGroupGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(pgid) = self.pgid.take() {
            let grace = self.grace;
            let _ = signal_process_group(pgid, "TERM");
            if is_process_group_alive(pgid) {
                if let Ok(handle) = tokio::runtime::Handle::try_current() {
                    handle.spawn(async move {
                        finish_reap_process_group_async(pgid, grace).await;
                    });
                } else {
                    let _ = std::thread::Builder::new()
                        .name("af-pgid-reap".to_string())
                        .spawn(move || finish_reap_process_group_blocking(pgid, grace));
                }
            }
        }
    }
}

pub fn interpret_kill_probe(success: bool, stderr: &str) -> bool {
    if success {
        return true;
    }
    !stderr.to_ascii_lowercase().contains("no such process")
}
