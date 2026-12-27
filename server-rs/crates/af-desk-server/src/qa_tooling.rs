use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

const TOOL_PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const TOOL_PROBE_POLL_INTERVAL: Duration = Duration::from_millis(25);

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

pub fn host_mobile_qa_tooling_present() -> bool {
    static CACHED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CACHED.get_or_init(|| {
        let adb = tool_path("adb");
        let xcrun = tool_path("xcrun");
        host_mobile_qa_tooling_present_with(
            cfg!(target_os = "macos"),
            &adb,
            &xcrun,
            TOOL_PROBE_TIMEOUT,
        )
    })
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
        write_script(&xcrun_hang, "#!/bin/sh\nsleep 5\nexit 0\n", 0o755);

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

        let _ = fs::remove_dir_all(&dir);
    }
}
