use std::env;
use std::ffi::OsStr;
#[cfg(any(target_os = "linux", test))]
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(any(target_os = "linux", test))]
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

const TOOL_PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const TOOL_PROBE_POLL_INTERVAL: Duration = Duration::from_millis(25);
static MOBILE_QA_TOOLING_CACHED: OnceLock<bool> = OnceLock::new();
static MOBILE_QA_PREWARM_ACTIVE: AtomicBool = AtomicBool::new(false);
static IOS_SIMCTL_CACHE: OnceLock<Mutex<Option<(PathBuf, Option<SystemTime>, u64, bool)>>> =
    OnceLock::new();
static IOS_SIMCTL_PREWARM_ACTIVE: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolProbeOutcome {
    Available,
    Missing,
    Timeout,
}

pub(crate) fn wait_child_with_timeout(child: &mut Child, timeout: Duration) -> Option<ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(TOOL_PROBE_POLL_INTERVAL);
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn wait_child_output_with_timeout(
    child: &mut Child,
    timeout: Duration,
) -> Option<(ExitStatus, Vec<u8>)> {
    let deadline = Instant::now() + timeout;
    let stdout = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = stdout;
        let mut buf = Vec::new();
        let res = reader.read_to_end(&mut buf).ok().map(|_| buf);
        let _ = tx.send(res);
    });
    let status = wait_child_with_timeout(child, timeout)?;
    let remaining = deadline.saturating_duration_since(Instant::now());
    let output = rx.recv_timeout(remaining).ok().flatten()?;
    Some((status, output))
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub fn device_tooling_present() -> bool {
    ["adb", "xcrun"]
        .into_iter()
        .any(|program| tool_path(program).is_file())
}

fn probe_host_mobile_qa_tooling() -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    let adb = tool_path("adb");
    if is_executable_file(&adb) {
        return true;
    }
    let xcrun = tool_path("xcrun");
    host_mobile_qa_tooling_present_with(true, &adb, &xcrun, TOOL_PROBE_TIMEOUT)
}

pub fn prewarm_host_mobile_qa_tooling() {
    if !cfg!(target_os = "macos") || MOBILE_QA_TOOLING_CACHED.get().is_some() {
        return;
    }
    if MOBILE_QA_PREWARM_ACTIVE
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let value = probe_host_mobile_qa_tooling();
    let _ = MOBILE_QA_TOOLING_CACHED.set(value);
    MOBILE_QA_PREWARM_ACTIVE.store(false, Ordering::Release);
}

pub fn host_mobile_qa_tooling_present() -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    if let Some(&cached) = MOBILE_QA_TOOLING_CACHED.get() {
        return cached;
    }
    if MOBILE_QA_PREWARM_ACTIVE.load(Ordering::Acquire) {
        return false;
    }
    *MOBILE_QA_TOOLING_CACHED.get_or_init(probe_host_mobile_qa_tooling)
}

fn host_mobile_qa_tooling_present_with(
    is_macos: bool,
    adb: &Path,
    xcrun: &Path,
    timeout: Duration,
) -> bool {
    if !is_macos {
        return false;
    }
    if is_executable_file(adb) {
        return true;
    }
    if !is_executable_file(xcrun) {
        return false;
    }
    xcrun_finds_simctl_with_timeout(xcrun, timeout)
}

fn xcrun_finds_simctl_with_timeout(xcrun: &Path, timeout: Duration) -> bool {
    let Ok(mut child) = Command::new(xcrun)
        .args(["--find", "simctl"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    wait_child_with_timeout(&mut child, timeout).is_some_and(|status| status.success())
}

pub fn ios_input_tooling_present() -> bool {
    cfg!(target_os = "macos") && tool_path("axe").is_file()
}

pub fn android_adb_tooling_present() -> bool {
    is_executable_file(&tool_path("adb"))
}

pub fn idb_companion_present() -> bool {
    cfg!(target_os = "macos") && is_executable_file(&tool_path("idb"))
}

pub fn prewarm_live_surface_tooling() {
    let _ = android_adb_tooling_present();
    let _ = idb_companion_present();
    if !cfg!(target_os = "macos") {
        return;
    }
    if IOS_SIMCTL_PREWARM_ACTIVE
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let xcrun = tool_path("xcrun");
    if is_executable_file(&xcrun) {
        let meta = std::fs::metadata(&xcrun).ok();
        let mtime = meta.as_ref().and_then(|m| m.modified().ok());
        let len = meta.as_ref().map_or(0, std::fs::Metadata::len);
        let outcome = ios_simctl_probe_outcome_with(true, &xcrun, TOOL_PROBE_TIMEOUT);
        if outcome != ToolProbeOutcome::Timeout {
            let ok = outcome == ToolProbeOutcome::Available;
            let cache = IOS_SIMCTL_CACHE.get_or_init(|| Mutex::new(None));
            if let Ok(mut guard) = cache.lock() {
                *guard = Some((xcrun, mtime, len, ok));
            }
        }
    }
    IOS_SIMCTL_PREWARM_ACTIVE.store(false, Ordering::Release);
}

pub fn ios_simctl_tooling_present_cached() -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    let xcrun = tool_path("xcrun");
    if !is_executable_file(&xcrun) {
        return false;
    }
    let meta = std::fs::metadata(&xcrun).ok();
    let mtime = meta.as_ref().and_then(|m| m.modified().ok());
    let len = meta.as_ref().map_or(0, std::fs::Metadata::len);
    let cache = IOS_SIMCTL_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock()
        && let Some((cached_path, cached_mtime, cached_len, cached_ok)) = guard.as_ref()
        && *cached_path == xcrun
        && *cached_mtime == mtime
        && *cached_len == len
    {
        return *cached_ok;
    }
    if IOS_SIMCTL_PREWARM_ACTIVE
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        std::thread::spawn(move || {
            let outcome = ios_simctl_probe_outcome_with(true, &xcrun, TOOL_PROBE_TIMEOUT);
            if outcome != ToolProbeOutcome::Timeout {
                let ok = outcome == ToolProbeOutcome::Available;
                let cache = IOS_SIMCTL_CACHE.get_or_init(|| Mutex::new(None));
                if let Ok(mut guard) = cache.lock() {
                    *guard = Some((xcrun, mtime, len, ok));
                }
            }
            IOS_SIMCTL_PREWARM_ACTIVE.store(false, Ordering::Release);
        });
    }
    false
}

pub fn ios_simctl_tooling_present() -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    let xcrun = tool_path("xcrun");
    if !is_executable_file(&xcrun) {
        return false;
    }
    let meta = std::fs::metadata(&xcrun).ok();
    let mtime = meta.as_ref().and_then(|m| m.modified().ok());
    let len = meta.as_ref().map_or(0, std::fs::Metadata::len);
    let cache = IOS_SIMCTL_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock()
        && let Some((cached_path, cached_mtime, cached_len, cached_ok)) = guard.as_ref()
        && *cached_path == xcrun
        && *cached_mtime == mtime
        && *cached_len == len
    {
        return *cached_ok;
    }
    match ios_simctl_probe_outcome_with(true, &xcrun, TOOL_PROBE_TIMEOUT) {
        ToolProbeOutcome::Available => {
            if let Ok(mut guard) = cache.lock() {
                *guard = Some((xcrun, mtime, len, true));
            }
            true
        }
        ToolProbeOutcome::Missing => {
            if let Ok(mut guard) = cache.lock() {
                *guard = Some((xcrun, mtime, len, false));
            }
            false
        }
        ToolProbeOutcome::Timeout => false,
    }
}

pub fn ios_simctl_probe_outcome_with(
    is_macos: bool,
    xcrun: &Path,
    timeout: Duration,
) -> ToolProbeOutcome {
    if !is_macos || !is_executable_file(xcrun) {
        return ToolProbeOutcome::Missing;
    }
    let Ok(mut child) = Command::new(xcrun)
        .args(["--find", "simctl"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return ToolProbeOutcome::Missing;
    };
    match wait_child_with_timeout(&mut child, timeout) {
        Some(status) if status.success() => ToolProbeOutcome::Available,
        Some(_) => ToolProbeOutcome::Missing,
        None => ToolProbeOutcome::Timeout,
    }
}

pub fn ios_simctl_tooling_present_with(is_macos: bool, xcrun: &Path, timeout: Duration) -> bool {
    ios_simctl_probe_outcome_with(is_macos, xcrun, timeout) == ToolProbeOutcome::Available
}

pub fn tool_path(program: &str) -> PathBuf {
    let on_path = env::var_os("PATH").and_then(|path| {
        env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(program))
            .find(|path| path.is_file())
    });
    if program == "axe" {
        return on_path
            .or_else(|| {
                let disable_host =
                    env::var_os("AFDESK_DISABLE_HOST_AXE").as_deref() == Some(OsStr::new("1"));
                if !cfg!(target_os = "macos") || disable_host {
                    return None;
                }
                ["/opt/homebrew/bin/axe", "/usr/local/bin/axe"]
                    .into_iter()
                    .map(PathBuf::from)
                    .find(|path| path.is_file())
            })
            .unwrap_or_else(|| PathBuf::from(program));
    }
    let sdk_tool = match program {
        "adb" => "platform-tools/adb",
        "emulator" => "emulator/emulator",
        _ => return on_path.unwrap_or_else(|| PathBuf::from(program)),
    };
    on_path
        .or_else(|| {
            let configured = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
                .into_iter()
                .filter_map(env::var_os)
                .map(PathBuf::from);
            let defaults = env::home_dir()
                .into_iter()
                .flat_map(|home| [home.join("Library/Android/sdk"), home.join("Android/Sdk")]);
            configured
                .chain(defaults)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(sdk_tool))
                .find(|path| path.is_file())
        })
        .unwrap_or_else(|| PathBuf::from(program))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    fn write_script(path: &Path, body: &str, mode: u32) {
        fs::write(path, body).expect("write script");
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod script");
    }

    #[test]
    fn host_mobile_qa_requires_executable_adb_and_times_out_hung_xcrun() {
        let dir = std::env::temp_dir().join(format!(
            "af-qa-tooling-test-{}-{}",
            std::process::id(),
            af_desk_db::write::new_uuid()
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        let adb_non_exec = dir.join("adb-noexec");
        let adb_exec = dir.join("adb-exec");
        let xcrun_ok = dir.join("xcrun-ok");
        let xcrun_fail = dir.join("xcrun-fail");
        let xcrun_hang = dir.join("xcrun-hang");
        write_script(&adb_non_exec, "#!/bin/sh\nexit 0\n", 0o644);
        write_script(&adb_exec, "#!/bin/sh\nexit 0\n", 0o755);
        write_script(&xcrun_ok, "#!/bin/sh\nexit 0\n", 0o755);
        write_script(&xcrun_fail, "#!/bin/sh\nexit 1\n", 0o755);
        write_script(&xcrun_hang, "#!/bin/sh\nexec sleep 5\n", 0o755);

        assert!(!host_mobile_qa_tooling_present_with(
            true,
            &adb_non_exec,
            &xcrun_fail,
            Duration::from_millis(500)
        ));
        assert!(host_mobile_qa_tooling_present_with(
            true,
            &adb_non_exec,
            &xcrun_ok,
            Duration::from_millis(500)
        ));
        assert!(host_mobile_qa_tooling_present_with(
            true,
            &adb_exec,
            &xcrun_fail,
            Duration::from_millis(500)
        ));
        assert!(!host_mobile_qa_tooling_present_with(
            false,
            &adb_exec,
            &xcrun_ok,
            Duration::from_millis(500)
        ));
        assert!(!host_mobile_qa_tooling_present_with(
            true,
            &adb_non_exec,
            &xcrun_hang,
            Duration::from_millis(150)
        ));

        let mut ok_child = Command::new("/bin/sh")
            .args(["-c", "printf '6\\n'"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn ok child");
        let (status, out) = wait_child_output_with_timeout(&mut ok_child, Duration::from_secs(1))
            .expect("ok child output");
        assert!(status.success());
        assert_eq!(String::from_utf8_lossy(&out).trim(), "6");

        let start = Instant::now();
        let mut leaky_pipe = Command::new("/bin/sh")
            .args(["-c", "sleep 1 & exit 0"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn leaky pipe");
        assert!(
            wait_child_output_with_timeout(&mut leaky_pipe, Duration::from_millis(150)).is_none()
        );
        assert!(start.elapsed() < Duration::from_millis(700));

        let _ = fs::remove_dir_all(&dir);
    }
}
