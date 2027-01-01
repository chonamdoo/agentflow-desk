//! Test seams and fault-injection framework (SPEC/CONTRACTS.md §13, SPEC/M0.md K8).
//!
//! All new environment seam readers (`AF_TEST_FAULT`, `AF_TEST_FAULT_LOG`,
//! `AF_TEST_CLOCK`, `AF_TEST_IDENTITY`, `AF_TEST_ID_SEED`,
//! `AF_TEST_LOCK_DEADLINE_S`, `AF_TEST_DISABLE`) live exclusively behind the
//! default-off `test-seams` cargo feature so release builds contain zero seam
//! readers or env-var strings.

use std::io;
use std::time::Duration;

/// Fault points for CONTRACTS.md §13 and the ledger replacement regression tests.
#[allow(dead_code)] // Wired incrementally across K1-K7; verified by selftest and unit tests.
pub const FAULT_POINTS: &[&str] = &[
    "seams.selftest",
    "abort.start",
    "abort.guard",
    "abort.intent_linked",
    "abort.intent_written",
    "freeze.confirmed",
    "holder.pidfd_opened",
    "abort.frozen",
    "abort.killed",
    "abort.locked",
    "abort.recorded",
    "reconcile.killed",
    "reconcile.promoted",
    "reconcile.claim",
    "reconcile.residue",
    "reconcile.rmdir",
    "reconcile.read",
    "scope.locked",
    "scope.joined",
    "scope.admitted",
    "start.requested",
    "start.worktree",
    "start.genesis",
    "continue.locked",
    "append.checked",
    "spec_confirm.before_worktree_recheck",
    "spec_confirm.pre_rename",
    "spec_confirm.worktree_opened",
    "cleanup.prepared_unlinked",
    "cleanup.receipt_unlinked",
    "cleanup.before_sync",
    "verify.joined",
    "verify.unlocked",
    "verify.provisioned",
    "verify.leaf_admitted",
    "review.before_launch",
    "review.between_slots",
    "review.collected",
    "sweep.scan_budget_elapsed",
    "start.before_create_lock",
    "abort.tombstoned",
    "ledger.corrupt_on_read",
    "abort.intent_synced",
    "guard.started",
    "guard.promoting",
    "sup.child_exited",
    "control.checked",
    "start.scope_joined",
    "start.final_checked",
    "start.at_capacity",
    "reconcile.emptied",
    "pause.locked",
    "pause.request_dir_sync",
    "pause.request_published",
    "pause.request_observed",
    "pause.frozen",
    "pause.recorded",
    "hold.recorded",
    "hold.first_pass",
    "resume.reconciled",
    "resume.before_append",
    "reconcile.pause_cleanup",
    "continue.before_collect",
    "managed.before_admission",
    "project.added",
    "project.rebind.removed",
    "project.removed",
    "project.pin_corrupt",
    "project.pin_unsupported",
    "project.pin_write",
    "global_control.corrupt_on_read",
    "watch.ledger_read",
    "kit.checked",
    "kit.recover_selected",
    "cancel_task.recorded",
    "hold.drained",
];

#[allow(dead_code)] // Wired incrementally across K1-K7; verified by selftest and unit tests.
pub const DISABLE_DEVICES: &[&str] = &[
    "sweep",
    "guard",
    "guard_parallel_reconcile",
    "timer",
    "sup_watch",
    "spawn_gate",
    "cgroup_kill",
    "intent",
    "lock_evidence",
    "frozen_wait",
    "pre_record_kill",
    "gate_recheck",
    "commit_gate",
    "relock_recheck",
    "landlock",
    "control_leaf",
    "sweep_handover",
    "sweep_requests",
    "run_scope_pin",
    "intent_fsync",
    "guard_validity",
    "inleaf_no_sweep",
    "empty_under_lock",
    "sup_identity",
    "gate_live_sup",
    "start_scope",
    "start_scope_unique",
    "origin_single_run",
    "relay_capability",
    "pin_verb_guard",
    "apply_human_only",
    "req_owner_check",
    "recheck_empty",
    "hold_obligation",
    "obligation_paused",
    "final_check_lock",
    "observe_mode",
    "disposable_checkout",
    "observe_order",
    "reexec",
    "worker_env",
    "fixed_root",
    "worker_dedicated_pgrp",
    "surface_neutral",
    "state_root_pin",
    "auto_register",
    "start_common_checks",
    "kit_check",
    "embedded_routing_table",
    "task_gate",
    "runtasks_outside",
    "pause_cancels_tasks",
    "hold_drain",
    "global_guard",
    "clear_needs_drain",
    "role_gate_hold",
    "remote_quoting",
    "remote_principal_check",
];

#[cfg(feature = "test-seams")]
mod imp {
    use std::fs::OpenOptions;
    use std::io::{self, Write};
    use std::path::Path;
    use std::time::Duration;

    use rustix::process::{Signal, getpid, kill_process};
    use rustix::time::{ClockId, clock_gettime};

    use super::{DISABLE_DEVICES, FAULT_POINTS};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum FaultAction {
        Kill,
        Hang,
        Fail,
    }

    pub fn env_utf8(name: &str) -> Result<Option<String>, String> {
        let Some(raw) = std::env::var_os(name) else {
            return Ok(None);
        };
        if raw.is_empty() {
            return Ok(None);
        }
        raw.into_string()
            .map(Some)
            .map_err(|_| format!("non-UTF-8 value in {name}"))
    }

    pub fn monotonic_ns() -> u128 {
        let ts = clock_gettime(ClockId::Monotonic);
        let secs = u128::try_from(ts.tv_sec).unwrap_or(0);
        let nsec = u128::try_from(ts.tv_nsec).unwrap_or(0);
        secs.saturating_mul(1_000_000_000).saturating_add(nsec)
    }

    pub fn write_fault_log(path: &Path, point: &str) -> io::Result<()> {
        let mut file = OpenOptions::new().create(true).append(true).open(path)?;
        let pid = getpid().as_raw_nonzero().get();
        let ns = monotonic_ns();
        let line = format!("{point} {pid} {ns}\n");
        file.write_all(line.as_bytes())
    }

    pub fn parse_fault_action(spec: &str, point: &str) -> Result<Option<FaultAction>, String> {
        if !FAULT_POINTS.contains(&point) {
            return Err(format!("unknown fault point: {point}"));
        }
        if spec.trim().is_empty() {
            return Ok(None);
        }
        let mut matched: Option<FaultAction> = None;
        for item in spec.split(',') {
            let trimmed = item.trim();
            if trimmed.is_empty() {
                return Err(format!(
                    "malformed empty segment in AF_TEST_FAULT: {spec:?}"
                ));
            }
            let Some((name_raw, action_raw)) = trimmed.split_once(':') else {
                return Err(format!(
                    "malformed AF_TEST_FAULT entry (expected <point>:<action>): {trimmed}"
                ));
            };
            let name = name_raw.trim();
            if !FAULT_POINTS.contains(&name) {
                return Err(format!("unknown AF_TEST_FAULT point: {name}"));
            }
            let action = match action_raw.trim() {
                "kill" => FaultAction::Kill,
                "hang" => FaultAction::Hang,
                "fail" => FaultAction::Fail,
                other => return Err(format!("unknown AF_TEST_FAULT action {other:?} for {name}")),
            };
            if name == "ledger.corrupt_on_read" && action != FaultAction::Fail {
                return Err(format!(
                    "AF_TEST_FAULT point ledger.corrupt_on_read supports only :fail (got :{action_raw})"
                ));
            }
            if name == point && matched.is_none() {
                matched = Some(action);
            }
        }
        Ok(matched)
    }

    fn evaluate_fault(point: &str) -> Result<Option<FaultAction>, String> {
        if !FAULT_POINTS.contains(&point) {
            return Err(format!("unknown fault point: {point}"));
        }
        if let Some(path) = env_utf8("AF_TEST_FAULT_LOG")?
            && let Err(e) = write_fault_log(Path::new(&path), point)
        {
            return Err(format!("AF_TEST_FAULT_LOG write failed: {e}"));
        }
        let Some(spec) = env_utf8("AF_TEST_FAULT")? else {
            return Ok(None);
        };
        parse_fault_action(&spec, point)
    }

    /// Read-only fault check: honors `AF_TEST_FAULT` without writing `AF_TEST_FAULT_LOG` (#158 M6).
    pub fn fault_quiet(point: &str) -> Result<(), (String, u8)> {
        let Ok(spec) = std::env::var("AF_TEST_FAULT") else {
            return Ok(());
        };
        if spec.trim().is_empty() {
            return Ok(());
        }
        match parse_fault_action(&spec, point).map_err(|e| (e, 1))? {
            Some(FaultAction::Fail) => Err((format!("injected fault {point}:fail"), 1)),
            Some(FaultAction::Kill) => {
                let _ = kill_process(getpid(), Signal::KILL);
                std::process::exit(137);
            }
            _ => Ok(()),
        }
    }

    pub fn fault(point: &str) -> Result<(), (String, u8)> {
        let action = evaluate_fault(point).map_err(|e| (e, 1))?;
        match action {
            Some(FaultAction::Kill) => {
                let _ = kill_process(getpid(), Signal::KILL);
                std::process::exit(137);
            }
            Some(FaultAction::Hang) => {
                af_sandbox::supervise::stop_self_thread();
                Ok(())
            }
            Some(FaultAction::Fail) => Err((format!("injected fault: {point}"), 1)),
            None => Ok(()),
        }
    }

    /// Returns `true` ONLY when `AF_TEST_FAULT` explicitly matched `FaultAction::Fail`
    /// for `point`. Configuration/parse/log errors exit 1 loudly rather than returning `true`.
    /// Quiet variant of [`fault_fail`] for strictly read-only commands (`board`, `doctor`):
    /// respects `AF_TEST_FAULT` without writing to `AF_TEST_FAULT_LOG` (#189 #19).
    pub fn fault_fail_quiet(point: &str) -> bool {
        let spec = match env_utf8("AF_TEST_FAULT") {
            Ok(Some(s)) => s,
            Ok(None) => return false,
            Err(e) => {
                eprintln!("af: {e}");
                std::process::exit(1);
            }
        };
        match parse_fault_action(&spec, point) {
            Ok(Some(FaultAction::Fail)) => true,
            Ok(Some(FaultAction::Kill)) => {
                let _ = kill_process(getpid(), Signal::KILL);
                std::process::exit(137);
            }
            Ok(Some(FaultAction::Hang)) => {
                af_sandbox::supervise::stop_self_thread();
                false
            }
            Ok(None) => false,
            Err(e) => {
                eprintln!("af: {e}");
                std::process::exit(1);
            }
        }
    }

    pub fn fault_fail(point: &str) -> bool {
        match evaluate_fault(point) {
            Ok(Some(FaultAction::Fail)) => true,
            Ok(Some(FaultAction::Kill)) => {
                let _ = kill_process(getpid(), Signal::KILL);
                std::process::exit(137);
            }
            Ok(Some(FaultAction::Hang)) => {
                af_sandbox::supervise::stop_self_thread();
                false
            }
            Ok(None) => false,
            Err(e) => {
                eprintln!("af: {e}");
                std::process::exit(1);
            }
        }
    }

    pub fn try_disabled_in(spec: Option<&str>, device: &str) -> Result<bool, String> {
        if !DISABLE_DEVICES.contains(&device) {
            return Err(format!("unknown AF_TEST_DISABLE device: {device}"));
        }
        let Some(raw) = spec else {
            return Ok(false);
        };
        if raw.trim().is_empty() {
            return Ok(false);
        }
        let mut found = false;
        for part in raw.split(',') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                return Err(format!(
                    "malformed empty segment in AF_TEST_DISABLE: {raw:?}"
                ));
            }
            if !DISABLE_DEVICES.contains(&trimmed) {
                return Err(format!("unknown AF_TEST_DISABLE device in env: {trimmed}"));
            }
            if trimmed == device {
                found = true;
            }
        }
        Ok(found)
    }

    pub fn disabled(device: &str) -> bool {
        let spec = match env_utf8("AF_TEST_DISABLE") {
            Ok(s) => s,
            Err(e) => {
                eprintln!("af: {e}");
                std::process::exit(1);
            }
        };
        match try_disabled_in(spec.as_deref(), device) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("af: {e}");
                std::process::exit(1);
            }
        }
    }

    pub fn log_fault_point(point: &str) {
        if let Ok(Some(path)) = env_utf8("AF_TEST_FAULT_LOG") {
            let _ = write_fault_log(Path::new(&path), point);
        }
    }

    pub fn try_record_ts_from(
        clock_path: Option<&str>,
        fallback: impl FnOnce() -> String,
    ) -> io::Result<String> {
        let Some(path) = clock_path.filter(|v| !v.is_empty()) else {
            return Ok(fallback());
        };
        let secs =
            af_install::repoid::atomic_next_u64(Path::new(path), false, Duration::from_secs(5))?;
        Ok(crate::rfc3339(secs))
    }

    pub fn try_clock_now_from(
        clock_path: Option<&str>,
        wall: impl FnOnce() -> String,
    ) -> io::Result<String> {
        let Some(path) = clock_path.filter(|v| !v.is_empty()) else {
            return Ok(wall());
        };
        let next_secs = af_install::repoid::atomic_peek_u64(Path::new(path))?;
        // `atomic_next_u64` stores `last_issued + 1`; subtract 1 so an immediate
        // read-only peek matches the last-issued ledger timestamp (0s elapsed).
        Ok(crate::rfc3339(next_secs.saturating_sub(1)))
    }

    pub fn record_ts_or_else(fallback: impl FnOnce() -> String) -> String {
        let clock = match env_utf8("AF_TEST_CLOCK") {
            Ok(v) => v,
            Err(e) => {
                eprintln!("af: {e}");
                std::process::exit(1);
            }
        };
        match try_record_ts_from(clock.as_deref(), fallback) {
            Ok(ts) => ts,
            Err(e) => {
                eprintln!("af: AF_TEST_CLOCK failed: {e}");
                std::process::exit(1);
            }
        }
    }

    pub fn clock_now_or_wall() -> String {
        let clock = match env_utf8("AF_TEST_CLOCK") {
            Ok(v) => v,
            Err(e) => {
                eprintln!("af: {e}");
                std::process::exit(1);
            }
        };
        match try_clock_now_from(clock.as_deref(), crate::now_rfc3339) {
            Ok(ts) => ts,
            Err(_) => crate::now_rfc3339(),
        }
    }

    pub fn try_lock_deadline_pair_from(
        raw: Option<&str>,
        default: u64,
    ) -> Result<(u64, u64), String> {
        let Some(text) = raw.filter(|v| !v.is_empty()) else {
            return Ok((default, default));
        };
        let parts: Vec<&str> = text.trim().split(',').collect();
        let parse_pos = |s: &str| -> Result<u64, String> {
            let v = s
                .trim()
                .parse::<u64>()
                .map_err(|e| format!("invalid AF_TEST_LOCK_DEADLINE_S={text:?}: {e}"))?;
            if v == 0 {
                return Err("invalid AF_TEST_LOCK_DEADLINE_S: must be >= 1".to_owned());
            }
            Ok(v.min(default))
        };
        match parts.as_slice() {
            [only] => {
                let v = parse_pos(only)?;
                Ok((v, v))
            }
            [wait_s, owner_s] => Ok((parse_pos(wait_s)?, parse_pos(owner_s)?)),
            _ => Err(format!(
                "invalid AF_TEST_LOCK_DEADLINE_S={text:?}: expected <secs> or <wait_s>,<owner_ttl_s>"
            )),
        }
    }

    pub fn try_lock_deadline_from(raw: Option<&str>, default: u64) -> Result<u64, String> {
        Ok(try_lock_deadline_pair_from(raw, default)?.0)
    }

    pub fn lock_deadline_secs(default: u64) -> u64 {
        let raw = match env_utf8("AF_TEST_LOCK_DEADLINE_S") {
            Ok(v) => v,
            Err(e) => {
                eprintln!("af: {e}");
                std::process::exit(1);
            }
        };
        match try_lock_deadline_from(raw.as_deref(), default) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("af: {e}");
                std::process::exit(1);
            }
        }
    }

    pub fn owner_ttl_secs(default: u64) -> u64 {
        let raw = match env_utf8("AF_TEST_LOCK_DEADLINE_S") {
            Ok(v) => v,
            Err(e) => {
                eprintln!("af: {e}");
                std::process::exit(1);
            }
        };
        match try_lock_deadline_pair_from(raw.as_deref(), default) {
            Ok((_, owner)) => owner,
            Err(e) => {
                eprintln!("af: {e}");
                std::process::exit(1);
            }
        }
    }

    pub fn lock_deadline(default: Duration) -> Duration {
        let secs = lock_deadline_secs(default.as_secs());
        if secs == default.as_secs() {
            default
        } else {
            Duration::from_secs(secs)
        }
    }

    pub fn test_boot_id() -> Option<String> {
        env_utf8("AF_TEST_BOOT_ID")
            .ok()
            .flatten()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    }

    pub(crate) fn reboot_scope_enabled() -> bool {
        env_utf8("AF_TEST_REBOOT_SCOPE").is_ok_and(|value| value.as_deref() == Some("1"))
    }

    #[cfg(target_os = "linux")]
    pub fn active_test_env_pairs() -> Vec<(&'static str, String)> {
        [
            "AF_TEST_FAULT",
            "AF_TEST_FAULT_LOG",
            "AF_TEST_DISABLE",
            "AF_TEST_CLOCK",
            "AF_TEST_IDENTITY",
            "AF_TEST_ID_SEED",
            "AF_TEST_LOCK_DEADLINE_S",
            "AF_TEST_BOOT_ID",
        ]
        .into_iter()
        .filter_map(|k| {
            std::env::var(k)
                .ok()
                .filter(|v| !v.is_empty() && !v.contains(['\n', '\r', '\0']))
                .map(|v| (k, v))
        })
        .collect()
    }

    pub fn verify_barrier(barrier: super::VerifyBarrier) -> Result<(), (String, u8)> {
        let env_name = match barrier {
            super::VerifyBarrier::PreLock => "AF_TEST_VERIFY_PRE_LOCK_BARRIER",
            super::VerifyBarrier::PreIntegrity => "AF_TEST_VERIFY_PRE_INTEGRITY_BARRIER",
        };
        let Some(dir) = std::env::var_os(env_name) else {
            return Ok(());
        };
        let dir = std::path::PathBuf::from(dir);
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join("ready"))
            .map_err(|e| (format!("verify barrier {env_name}: {e}"), 1))?;
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !dir.join("release").exists() {
            if std::time::Instant::now() >= deadline {
                return Err((format!("verify barrier {env_name} timed out"), 1));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    pub fn verify_reservation_after_rename_fault() -> bool {
        std::env::var("AF_TEST_VERIFY_RESERVATION_FAULT")
            .ok()
            .as_deref()
            == Some("after_rename")
    }
}

#[cfg(not(feature = "test-seams"))]
mod imp {
    use std::time::Duration;

    #[inline]
    pub fn fault(_point: &str) -> Result<(), (String, u8)> {
        Ok(())
    }

    #[inline]
    pub fn fault_quiet(_point: &str) -> Result<(), (String, u8)> {
        Ok(())
    }

    #[inline]
    pub fn fault_fail_quiet(_point: &str) -> bool {
        false
    }

    pub fn fault_fail(_point: &str) -> bool {
        false
    }

    #[inline]
    pub fn disabled(_device: &str) -> bool {
        false
    }

    #[inline]
    pub fn log_fault_point(_point: &str) {}

    #[inline]
    pub fn record_ts_or_else(fallback: impl FnOnce() -> String) -> String {
        fallback()
    }

    #[inline]
    pub fn clock_now_or_wall() -> String {
        crate::now_rfc3339()
    }

    #[inline]
    pub fn lock_deadline_secs(default: u64) -> u64 {
        default
    }

    #[inline]
    pub fn owner_ttl_secs(default: u64) -> u64 {
        default
    }

    #[inline]
    pub fn lock_deadline(default: Duration) -> Duration {
        default
    }

    #[inline]
    pub fn test_boot_id() -> Option<String> {
        None
    }

    #[inline]
    #[cfg(target_os = "linux")]
    pub fn active_test_env_pairs() -> Vec<(&'static str, String)> {
        Vec::new()
    }

    #[inline]
    pub fn verify_barrier(_barrier: super::VerifyBarrier) -> Result<(), (String, u8)> {
        Ok(())
    }

    #[inline]
    pub fn verify_reservation_after_rename_fault() -> bool {
        false
    }
}

/// Fault-injection hook (`AF_TEST_FAULT` / `AF_TEST_FAULT_LOG`).
#[allow(dead_code)] // Called by K1-K7 packages as fault points land.
pub fn fault(point: &str) -> Result<(), (String, u8)> {
    imp::fault(point)
}

/// Read-only fault-injection check (`AF_TEST_FAULT` only; never writes `AF_TEST_FAULT_LOG`, #158 M6).
pub fn fault_quiet(point: &str) -> Result<(), (String, u8)> {
    imp::fault_quiet(point)
}

/// Returns `true` ONLY when `AF_TEST_FAULT` explicitly matched `:fail` for `point`
/// (configuration/parse/log errors exit 1 loudly instead of returning `true`).
#[allow(dead_code)]
pub fn fault_fail_quiet(point: &str) -> bool {
    imp::fault_fail_quiet(point)
}

#[allow(dead_code)]
pub fn fault_fail(point: &str) -> bool {
    imp::fault_fail(point)
}

/// Whether `device` (from [`DISABLE_DEVICES`]) is turned off via `AF_TEST_DISABLE`.
#[allow(dead_code)]
pub fn disabled(device: &str) -> bool {
    imp::disabled(device)
}

pub fn log_fault_point(point: &str) {
    imp::log_fault_point(point);
}

/// Deterministic ledger record `ts` via `AF_TEST_CLOCK` when set, else real UTC RFC3339.
/// Never replaces `now_secs()` or non-ledger wall-clock reads.
pub fn record_ts() -> String {
    imp::record_ts_or_else(crate::now_rfc3339)
}

/// Returns a deterministic timestamp from `AF_TEST_CLOCK` when configured (for
/// ledger-only timestamp fields like `cost.call.{started,ended}`), or `fallback`
/// verbatim in default builds and when `AF_TEST_CLOCK` is unset.
pub fn record_ts_or(fallback: &str) -> String {
    imp::record_ts_or_else(|| fallback.to_owned())
}

/// Non-mutating read of the current `AF_TEST_CLOCK` value (without incrementing),
/// or real wall clock when unset / in default builds. Keeps `host_usage` windows
/// and `verify::running_note` elapsed times on the same clock domain as ledger `ts`.
pub fn clock_now_or_wall() -> String {
    imp::clock_now_or_wall()
}

/// Random bytes covered by `AF_TEST_ID_SEED` (under `test-seams`) or `/dev/urandom`.
pub fn random_bytes(n: usize) -> io::Result<Vec<u8>> {
    af_install::repoid::random_bytes(n)
}

/// UUIDv7 covered entirely (including timestamp bits) by `AF_TEST_ID_SEED` when set.
pub fn uuidv7() -> io::Result<String> {
    af_install::repoid::uuidv7()
}

/// Shortens 60s lock/holder deadlines via `AF_TEST_LOCK_DEADLINE_S` under `test-seams`.
#[allow(dead_code)]
pub fn lock_deadline_secs(default: u64) -> u64 {
    imp::lock_deadline_secs(default)
}

/// Shortens 60s `.owner` stale TTL via `AF_TEST_LOCK_DEADLINE_S` (`<s_secs>` or `<wait>,<ttl>`) under `test-seams`.
#[allow(dead_code)]
pub fn owner_ttl_secs(default: u64) -> u64 {
    imp::owner_ttl_secs(default)
}

/// Shortens a `Duration` lock deadline via `AF_TEST_LOCK_DEADLINE_S` under `test-seams`.
#[allow(dead_code)]
pub fn lock_deadline(default: Duration) -> Duration {
    imp::lock_deadline(default)
}

#[cfg(feature = "test-seams")]
pub(crate) use imp::reboot_scope_enabled;

pub fn test_boot_id() -> Option<String> {
    imp::test_boot_id()
}

/// Active test-seam environment variables to propagate to detached helper units.
#[cfg(target_os = "linux")]
pub(crate) fn active_test_env_pairs() -> Vec<(&'static str, String)> {
    imp::active_test_env_pairs()
}

#[derive(Clone, Copy)]
pub(crate) enum VerifyBarrier {
    PreLock,
    PreIntegrity,
}

pub(crate) fn verify_barrier(barrier: VerifyBarrier) -> Result<(), (String, u8)> {
    imp::verify_barrier(barrier)
}

pub(crate) fn verify_reservation_after_rename_fault() -> bool {
    imp::verify_reservation_after_rename_fault()
}

/// `af doctor --seam-selftest`: exercises `seams.selftest` and reports registered tables.
#[cfg(feature = "test-seams")]
pub fn selftest() -> Result<(String, u8), (String, u8)> {
    use std::collections::BTreeSet;

    fault("seams.selftest")?;
    let unique_points: BTreeSet<&str> = af_core::sort::btree_set(FAULT_POINTS.iter().copied());
    let unique_devices: BTreeSet<&str> = af_core::sort::btree_set(DISABLE_DEVICES.iter().copied());
    if unique_points.len() != FAULT_POINTS.len() || unique_devices.len() != DISABLE_DEVICES.len() {
        return Err(("duplicate seam registration".into(), 1));
    }
    let body = serde_json::json!({
        "selftest": "ok",
        "fault_points": FAULT_POINTS.len(),
        "disable_devices": DISABLE_DEVICES.len(),
    });
    Ok((format!("{body}\n"), 0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn fault_points_and_devices_match_contracts_counts_and_are_unique() {
        let points: BTreeSet<&str> = FAULT_POINTS.iter().copied().collect();
        let devices: BTreeSet<&str> = DISABLE_DEVICES.iter().copied().collect();
        assert_eq!(points.len(), FAULT_POINTS.len());
        assert_eq!(devices.len(), DISABLE_DEVICES.len());
        assert_eq!(points.len(), 76);
        assert_eq!(devices.len(), 58);
        assert!(points.contains("hold.drained"));
        assert!(devices.contains("hold_drain"));
        assert!(devices.contains("hold_obligation"));
        assert!(devices.contains("obligation_paused"));
        assert!(devices.contains("global_guard"));
        assert!(devices.contains("clear_needs_drain"));
        assert!(devices.contains("role_gate_hold"));
        assert!(devices.contains("worker_dedicated_pgrp"));
        assert!(devices.contains("guard_parallel_reconcile"));
        assert!(devices.contains("start_common_checks"));
        assert!(points.contains("seams.selftest"));
        assert!(points.contains("reconcile.emptied"));
        assert!(points.contains("pause.locked"));
        assert!(points.contains("pause.request_published"));
        assert!(points.contains("pause.request_observed"));
        assert!(points.contains("pause.frozen"));
        assert!(points.contains("pause.recorded"));
        assert!(points.contains("hold.recorded"));
        assert!(points.contains("hold.first_pass"));
        assert!(points.contains("review.before_launch"));
        assert!(points.contains("review.collected"));
        assert!(points.contains("sweep.scan_budget_elapsed"));
        assert!(points.contains("cleanup.prepared_unlinked"));
        assert!(points.contains("cleanup.receipt_unlinked"));
        assert!(points.contains("cleanup.before_sync"));
        assert!(points.contains("project.added"));
        assert!(points.contains("start.at_capacity"));
        assert!(points.contains("kit.checked"));
        assert!(points.contains("kit.recover_selected"));
        assert!(points.contains("cancel_task.recorded"));
        assert!(devices.contains("origin_single_run"));
        assert!(devices.contains("start_scope_unique"));
        assert!(devices.contains("pin_verb_guard"));
        assert!(devices.contains("apply_human_only"));
        assert!(devices.contains("req_owner_check"));
        assert!(devices.contains("recheck_empty"));
        assert!(devices.contains("hold_obligation"));
        assert!(devices.contains("obligation_paused"));
        assert!(devices.contains("final_check_lock"));
        assert!(devices.contains("observe_mode"));
        assert!(devices.contains("disposable_checkout"));
        assert!(devices.contains("observe_order"));
        assert!(devices.contains("surface_neutral"));
        assert!(devices.contains("state_root_pin"));
        assert!(devices.contains("auto_register"));
        assert!(devices.contains("start_common_checks"));
        assert!(devices.contains("kit_check"));
        assert!(devices.contains("embedded_routing_table"));
        assert!(devices.contains("task_gate"));
        assert!(devices.contains("runtasks_outside"));
        assert!(devices.contains("pause_cancels_tasks"));
        assert!(devices.contains("role_gate_hold"));
        assert!(devices.contains("remote_quoting"));
        assert!(devices.contains("remote_principal_check"));
        assert!(!devices.contains("pin_write_guard"));
    }

    #[cfg(not(feature = "test-seams"))]
    #[test]
    fn default_build_stubs_are_noops() {
        assert!(fault("seams.selftest").is_ok());
        assert!(!fault_fail("ledger.corrupt_on_read"));
        assert!(!disabled("guard"));
        assert_eq!(lock_deadline_secs(60), 60);
        assert_eq!(record_ts_or("2026-01-01T00:00:00Z"), "2026-01-01T00:00:00Z");
        assert!(crate::project::epoch_seconds(&clock_now_or_wall()).is_some());
    }

    #[cfg(feature = "test-seams")]
    #[test]
    fn seam_helpers_validate_names_fail_only_and_non_mutating_clock_window() {
        assert_eq!(
            imp::parse_fault_action(
                "abort.start:kill, seams.selftest:hang , abort.frozen:fail",
                "seams.selftest"
            ),
            Ok(Some(imp::FaultAction::Hang))
        );
        assert_eq!(
            imp::parse_fault_action("abort.start:fail", "abort.frozen"),
            Ok(None)
        );
        assert_eq!(
            imp::parse_fault_action("ledger.corrupt_on_read:fail", "ledger.corrupt_on_read"),
            Ok(Some(imp::FaultAction::Fail))
        );
        // §13: ledger.corrupt_on_read accepts :fail ONLY.
        assert!(
            imp::parse_fault_action("ledger.corrupt_on_read:kill", "ledger.corrupt_on_read")
                .is_err()
        );
        assert!(
            imp::parse_fault_action("ledger.corrupt_on_read:hang", "ledger.corrupt_on_read")
                .is_err()
        );
        // Unknown points, unknown actions, and empty comma segments fail loudly.
        assert!(imp::parse_fault_action("abort.start:fail", "unknown.point").is_err());
        assert!(imp::parse_fault_action("bogus.point:kill", "seams.selftest").is_err());
        assert!(imp::parse_fault_action("abort.start:kil", "abort.start").is_err());
        assert!(
            imp::parse_fault_action("abort.start:fail,,abort.frozen:hang", "abort.start").is_err()
        );
        assert!(imp::parse_fault_action(",abort.start:fail", "abort.start").is_err());

        assert_eq!(
            imp::try_disabled_in(Some("guard, sup_watch"), "sup_watch"),
            Ok(true)
        );
        assert_eq!(imp::try_disabled_in(Some("guard"), "sweep"), Ok(false));
        assert!(imp::try_disabled_in(Some("guard"), "bogus_device").is_err());
        assert!(imp::try_disabled_in(Some("bogus_device"), "guard").is_err());
        assert!(imp::try_disabled_in(Some("guard,,sweep"), "guard").is_err());

        assert_eq!(imp::try_lock_deadline_from(None, 60), Ok(60));
        assert_eq!(imp::try_lock_deadline_from(Some(""), 60), Ok(60));
        assert_eq!(imp::try_lock_deadline_from(Some("3"), 60), Ok(3));
        assert_eq!(imp::try_lock_deadline_from(Some("120"), 60), Ok(60));
        assert!(imp::try_lock_deadline_from(Some("0"), 60).is_err());
        assert!(imp::try_lock_deadline_from(Some("abc"), 60).is_err());
        assert_eq!(
            imp::try_lock_deadline_pair_from(Some("2,10"), 60),
            Ok((2, 10))
        );
        assert!(imp::try_lock_deadline_pair_from(Some("2,0"), 60).is_err());
        assert!(imp::try_lock_deadline_pair_from(Some("2,3,4"), 60).is_err());

        let dir = std::env::temp_dir().join(format!("af-seams-unit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let clock_path = dir.join("clock");
        let clock_str = clock_path.to_str().unwrap();
        // Read-only peek on missing or existing file must NEVER create a `.clock.lock` file.
        assert!(imp::try_clock_now_from(Some(clock_str), || "fb".into()).is_err());
        assert!(!dir.join(".clock.lock").exists());
        assert!(imp::try_record_ts_from(Some(clock_str), || "fb".into()).is_err());

        std::fs::write(&clock_path, "1700000000\n").unwrap();
        let since = imp::try_record_ts_from(Some(clock_str), || "fb".into()).unwrap();
        // Immediate peek after 1st tick matches last-issued `since` (0s elapsed).
        let at_since = imp::try_clock_now_from(Some(clock_str), || "wall".into()).unwrap();
        assert_eq!(at_since, since);
        assert!(af_host::usage::Window::parse(&since, &at_since).is_some());

        let t2 = imp::try_record_ts_from(Some(clock_str), || "fb".into()).unwrap();
        assert_ne!(since, t2);
        // Non-mutating peek stays in same clock domain (`since <= until`) and never increments.
        let until = imp::try_clock_now_from(Some(clock_str), || "wall".into()).unwrap();
        assert_eq!(until, t2);
        assert_eq!(
            std::fs::read_to_string(&clock_path).unwrap(),
            "1700000002\n"
        );
        // host_usage window & verify::running_note elapsed domain consistency.
        assert!(af_host::usage::Window::parse(&since, &until).is_some());
        let elapsed = crate::project::epoch_seconds(&until).unwrap()
            - crate::project::epoch_seconds(&since).unwrap();
        assert_eq!(elapsed, 1);

        assert_eq!(imp::try_record_ts_from(None, || "fb".into()).unwrap(), "fb");
        std::fs::write(&clock_path, "corrupt").unwrap();
        assert!(imp::try_record_ts_from(Some(clock_str), || "fb".into()).is_err());

        let log_path = dir.join("fault.log");
        imp::write_fault_log(&log_path, "seams.selftest").unwrap();
        let logged = std::fs::read_to_string(&log_path).unwrap();
        let cols: Vec<&str> = logged.split_whitespace().collect();
        assert_eq!(cols.len(), 3);
        assert_eq!(cols[0], "seams.selftest");
        assert!(cols[1].parse::<u32>().is_ok());
        assert!(cols[2].parse::<u128>().unwrap() > 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(all(test, not(feature = "test-seams")))]
mod default_build_tests {
    #[test]
    fn budget_pause_is_noop_even_when_env_set() {
        if std::env::var_os("AF_RELEASE_GATE_BUDGET_PAUSE_CHILD").is_some() {
            crate::review::budget_pause("release_gate_noop");
            println!("BUDGET_PAUSE_NOOP_OK");
            return;
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "seams::default_build_tests::budget_pause_is_noop_even_when_env_set",
                "--nocapture",
            ])
            .env("AF_RELEASE_GATE_BUDGET_PAUSE_CHILD", "1")
            .env("AF_TEST_BUDGET_PAUSE", "release_gate_noop")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && stdout.contains("BUDGET_PAUSE_NOOP_OK"),
            "default-build budget_pause child failed: {stdout}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
