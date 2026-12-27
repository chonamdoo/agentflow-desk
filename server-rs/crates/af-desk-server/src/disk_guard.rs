use std::path::Path;
use std::process::Command;
use std::sync::Mutex;

use tokio::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard};

pub const MIN_FREE_DISK_BYTES: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskGuardError {
    pub available_bytes: u64,
    pub required_bytes: u64,
    pub message: String,
}

impl std::fmt::Display for DiskGuardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DiskGuardError {}

#[derive(Default)]
pub struct StorageGate {
    lock: RwLock<()>,
}

impl StorageGate {
    /// Attempts to acquire a shared maintenance guard without blocking backups or staged migrations.
    pub fn try_read(&self) -> Option<RwLockReadGuard<'_, ()>> {
        self.lock.try_read().ok()
    }

    /// Acquires an exclusive guard for `VACUUM INTO` backups or staged `auto_vacuum` migrations.
    pub async fn lock_exclusive(&self) -> RwLockWriteGuard<'_, ()> {
        self.lock.write().await
    }
}

#[derive(Default)]
pub struct DiskGuard {
    override_free_bytes: Mutex<Option<u64>>,
}

impl DiskGuard {
    /// Creates a `DiskGuard` that probes live filesystem free space.
    pub fn new() -> Self {
        Self::default()
    }

    /// Overrides reported free bytes for deterministic guard tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_override_free_bytes(&self, bytes: Option<u64>) {
        let mut guard = self
            .override_free_bytes
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        *guard = bytes;
    }

    /// Returns available filesystem bytes on the volume containing `dir`.
    pub fn available_bytes(&self, dir: &Path) -> Result<u64, String> {
        if let Some(overridden) = *self
            .override_free_bytes
            .lock()
            .unwrap_or_else(|p| p.into_inner())
        {
            return Ok(overridden);
        }
        probe_available_bytes_df(dir)
    }

    /// Ensures the volume containing `dir` has at least `MIN_FREE_DISK_BYTES + extra_bytes` free.
    pub fn ensure_free_space(&self, dir: &Path, extra_bytes: u64) -> Result<u64, DiskGuardError> {
        let required = MIN_FREE_DISK_BYTES.saturating_add(extra_bytes);
        let available = self.available_bytes(dir).map_err(|msg| DiskGuardError {
            available_bytes: 0,
            required_bytes: required,
            message: format!("Disk free-space probe failed: {msg}"),
        })?;
        if available < required {
            return Err(DiskGuardError {
                available_bytes: available,
                required_bytes: required,
                message: format!(
                    "Insufficient free disk space: available {available} bytes, required at least {required} bytes"
                ),
            });
        }
        Ok(available)
    }
}

fn parse_df_pk_available_bytes(stdout: &str) -> Result<u64, String> {
    let data_line = stdout
        .lines()
        .skip(1)
        .find(|line| !line.trim().is_empty())
        .ok_or_else(|| "df output missing data line".to_string())?;
    let cols: Vec<&str> = data_line.split_whitespace().collect();
    if cols.len() < 4 {
        return Err(format!("unexpected df output: {data_line}"));
    }
    let avail_kb = cols[3]
        .parse::<u64>()
        .map_err(|err| format!("failed to parse df available KiB '{}': {err}", cols[3]))?;
    Ok(avail_kb.saturating_mul(1024))
}

fn probe_available_bytes_df(dir: &Path) -> Result<u64, String> {
    let target = if dir.exists() {
        dir
    } else {
        dir.parent().unwrap_or_else(|| Path::new("/"))
    };
    let mut cmd = Command::new("df");
    crate::vault::scrub_std_command_env(&mut cmd);
    let output = cmd
        .arg("-Pk")
        .arg("--")
        .arg(target)
        .output()
        .map_err(|err| format!("failed to invoke df: {err}"))?;
    if !output.status.success() {
        return Err(format!("df exited with {}", output.status));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_df_pk_available_bytes(&stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_guard_enforces_2gib_floor_and_parses_posix_df_output() {
        let parsed = parse_df_pk_available_bytes(
            "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/disk3s5 971298980 579788276 351179804 63% /System/Volumes/Data\n",
        )
        .expect("parse df");
        assert_eq!(parsed, 351_179_804u64 * 1024);

        let guard = DiskGuard::new();
        let below = (19u64 * 1024 * 1024 * 1024) / 10;
        let above = (21u64 * 1024 * 1024 * 1024) / 10;
        let dir = std::env::temp_dir();

        guard.set_override_free_bytes(Some(below));
        assert!(guard.ensure_free_space(&dir, 0).is_err());

        guard.set_override_free_bytes(Some(above));
        assert_eq!(
            guard.ensure_free_space(&dir, 0).expect("2.1 GiB passes"),
            above
        );
        assert!(guard.ensure_free_space(&dir, 256 * 1024 * 1024).is_err());
    }
}
