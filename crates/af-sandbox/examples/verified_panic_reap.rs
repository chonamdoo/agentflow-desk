#[cfg(target_os = "macos")]
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
#[cfg(target_os = "macos")]
use std::time::{SystemTime, UNIX_EPOCH};

use af_sandbox::supervise::{
    self, LeafCleanupStatus, Limits, PostCleanupReason, StdioMode, still_running,
};
use rustix::io::Errno;
use rustix::process::{Pid, Signal, WaitOptions, kill_process, waitpid};

#[cfg(target_os = "macos")]
struct TempDirGuard(PathBuf);

#[cfg(target_os = "macos")]
impl TempDirGuard {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "af-verified-panic-reap-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

#[cfg(target_os = "macos")]
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn kill_and_wait_zombie(admitted: &Arc<Mutex<Option<(u32, u64)>>>) {
    let (pid, start_time) = admitted
        .lock()
        .unwrap()
        .expect("child identity must be admitted before post-cleanup");
    let raw = i32::try_from(pid).unwrap();
    let target = Pid::from_raw(raw).unwrap();
    kill_process(target, Signal::KILL).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while still_running(pid, start_time) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        !still_running(pid, start_time),
        "child {pid} remained live after SIGKILL"
    );
    std::thread::sleep(Duration::from_millis(20));
}

fn assert_reaped(pid: u32, start_time: u64) {
    assert!(
        !still_running(pid, start_time),
        "child {pid} must not still be running"
    );
    let raw = i32::try_from(pid).unwrap();
    let target = Pid::from_raw(raw).unwrap();
    match waitpid(Some(target), WaitOptions::NOHANG) {
        Err(Errno::CHILD) => {}
        other => panic!("expected ECHILD after supervise::reap_direct_child, got {other:?}"),
    }
}

#[cfg(target_os = "macos")]
fn run_verified_panic(
    cmd: Command,
    limits: Limits,
    admitted: Arc<Mutex<Option<(u32, u64)>>>,
) -> std::io::Result<supervise::Outcome> {
    let dir = TempDirGuard::new();
    let root = af_sandbox::cgroup::Root::init(&dir.0, None)?;
    let scope = root.scope("01960000-0000-7000-8000-000000000001")?;
    let leaf = scope.leaf("worker-1")?;
    let hook_admitted = Arc::clone(&admitted);
    let mut hook = |_leaf: &af_sandbox::cgroup::Leaf,
                    _reason: PostCleanupReason|
     -> std::io::Result<LeafCleanupStatus> {
        kill_and_wait_zombie(&hook_admitted);
        panic!("intentional verified post-cleanup hook panic");
    };
    let opts = supervise::LeafAdmission::new(&leaf, StdioMode::Pipe, false, Duration::from_secs(5))
        .with_post_cleanup(&mut hook);
    supervise::run_admitted_in_leaf(cmd, limits, opts, &mut |id| {
        *admitted.lock().unwrap() = Some((id.pid, id.start_time));
        Ok(())
    })
}

#[cfg(target_os = "linux")]
fn run_verified_panic(
    cmd: Command,
    limits: Limits,
    admitted: Arc<Mutex<Option<(u32, u64)>>>,
) -> std::io::Result<supervise::Outcome> {
    let keeper_slot = Arc::new(Mutex::new(None::<af_sandbox::groups::GroupKeeperIdentity>));
    let hook_admitted = Arc::clone(&admitted);
    let hook_keeper = Arc::clone(&keeper_slot);
    let mut hook = |_reason: PostCleanupReason| -> std::io::Result<LeafCleanupStatus> {
        kill_and_wait_zombie(&hook_admitted);
        if let Some(keeper) = *hook_keeper.lock().unwrap() {
            let _ = af_sandbox::groups::signal_verified_pid(
                keeper.pid,
                keeper.start_time,
                Signal::KILL,
                Instant::now() + Duration::from_secs(3),
            );
        }
        panic!("intentional verified post-cleanup hook panic");
    };
    let opts = supervise::GroupAdmission::new(StdioMode::Pipe).with_post_cleanup(&mut hook);
    let res = supervise::run_admitted_in_group(cmd, limits, opts, &mut |id| {
        *admitted.lock().unwrap() = Some((id.pid, id.start_time));
        *keeper_slot.lock().unwrap() = id.group_keeper;
        Ok(())
    });
    if let Some(keeper) = *keeper_slot.lock().unwrap() {
        if still_running(keeper.pid, keeper.start_time) {
            let _ = af_sandbox::groups::signal_verified_pid(
                keeper.pid,
                keeper.start_time,
                Signal::KILL,
                Instant::now() + Duration::from_secs(3),
            );
        }
        if let Ok(raw) = i32::try_from(keeper.pid)
            && let Some(pid) = Pid::from_raw(raw)
        {
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                match waitpid(Some(pid), WaitOptions::NOHANG) {
                    Ok(Some(_)) | Err(Errno::CHILD) => break,
                    Ok(None) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    _ => break,
                }
            }
        }
    }
    res
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn run_verified_panic(
    _cmd: Command,
    _limits: Limits,
    _admitted: Arc<Mutex<Option<(u32, u64)>>>,
) -> std::io::Result<supervise::Outcome> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "unsupported OS",
    ))
}

fn main() {
    let mut cmd = Command::new("/bin/sleep");
    cmd.arg("30");
    let limits = Limits {
        timeout: Duration::from_millis(120),
        grace: Duration::from_secs(1),
        output_limit: 4096,
    };
    let admitted = Arc::new(Mutex::new(None));
    let res = run_verified_panic(cmd, limits, Arc::clone(&admitted));
    let err = res.expect_err("panicking Verified hook must return Err, not Ok");
    assert!(
        err.to_string()
            .contains("verified post-cleanup hook panicked"),
        "unexpected error: {err}"
    );
    let (pid, start_time) = admitted.lock().unwrap().expect("admitted child identity");
    assert_reaped(pid, start_time);
    println!("PASS: caught panic ({err}) and reaped child pid={pid} (ECHILD)");
}
