use std::path::{Path, PathBuf};

use af_boundary::binding::{OwnerLiveness, OwnerProcess};
use af_install::kitjson::KitRecord;

const MAX_DEPTH: usize = 8;
const SHELLS: [&str; 8] = ["sh", "bash", "zsh", "dash", "fish", "ksh", "env", "af"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ancestor {
    Host,
    Shell,
    Other,
}

fn classify(exe: &Path, host: &str, pin: Option<&Path>) -> Ancestor {
    let name = |p: Option<&Path>| {
        p.and_then(Path::file_name)
            .and_then(|n| n.to_str())
            .map(str::to_owned)
    };
    let own = name(Some(exe));
    let parent = exe.parent();
    let versioned = name(parent).as_deref() == Some("versions")
        && name(parent.and_then(Path::parent)).as_deref() == Some(host);
    if own.as_deref() == Some(host) || versioned || pin == Some(exe) {
        Ancestor::Host
    } else if own.is_some_and(|n| SHELLS.contains(&n.as_str())) {
        Ancestor::Shell
    } else {
        Ancestor::Other
    }
}

#[cfg(target_os = "macos")]
fn exe_of(pid: u32) -> Option<PathBuf> {
    af_sandbox::groups::proc_exe(i32::try_from(pid).ok()?)
}

#[cfg(target_os = "linux")]
fn exe_of(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

#[cfg(target_os = "macos")]
fn parent_of(pid: u32) -> Option<u32> {
    u32::try_from(af_sandbox::groups::proc_parent(i32::try_from(pid).ok()?)?).ok()
}

#[cfg(target_os = "linux")]
fn parent_of(pid: u32) -> Option<u32> {
    af_sandbox::supervise::proc_stat_of(pid).map(|stat| stat.ppid)
}

fn pid_ns() -> Option<String> {
    let link = std::fs::read_link("/proc/self/ns/pid").ok()?;
    link.to_str().map(str::to_owned)
}

pub fn identify(pid: u32) -> Option<OwnerProcess> {
    Some(OwnerProcess {
        pid,
        start_time: af_sandbox::supervise::start_time_of(pid)?,
        boot: af_sandbox::epoch::current().ok()?.to_string(),
        pid_ns: pid_ns(),
    })
}

pub fn observe(record: &KitRecord, host: &str) -> Option<OwnerProcess> {
    let pin = record
        .value
        .get("providers")
        .and_then(|p| p.get(host))
        .and_then(|p| p["path"].as_str())
        .and_then(|p| std::fs::canonicalize(p).ok());
    let mut pid = parent_of(std::process::id())?;
    for _ in 0..MAX_DEPTH {
        if pid <= 1 {
            return None;
        }
        match classify(&exe_of(pid)?, host, pin.as_deref()) {
            Ancestor::Host => return identify(pid),
            Ancestor::Shell => pid = parent_of(pid)?,
            Ancestor::Other => return None,
        }
    }
    None
}

pub fn liveness(process: Option<&OwnerProcess>) -> OwnerLiveness {
    let Some(process) = process else {
        return OwnerLiveness::Unknown;
    };
    let same_boot = af_sandbox::epoch::current().is_ok_and(|boot| boot.to_string() == process.boot);
    if !same_boot || pid_ns() != process.pid_ns {
        return OwnerLiveness::Unknown;
    }
    if af_sandbox::still_running(process.pid, process.start_time) {
        return OwnerLiveness::Running;
    }
    if af_sandbox::supervise::start_time_of(process.pid).is_some() {
        return OwnerLiveness::Gone;
    }
    let absent = i32::try_from(process.pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
        .is_some_and(|pid| rustix::process::test_kill_process(pid) == Err(rustix::io::Errno::SRCH));
    if absent {
        OwnerLiveness::Gone
    } else {
        OwnerLiveness::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn only_a_host_executable_or_a_shell_on_the_way_to_one_is_recognised() {
        let pin = Path::new("/opt/cask/codex-aarch64-apple-darwin");
        for (exe, host, expected) in [
            ("/home/u/.local/bin/claude", "claude", Ancestor::Host),
            (
                "/home/u/.local/share/claude/versions/2.1.358",
                "claude",
                Ancestor::Host,
            ),
            (
                "/opt/cask/codex-aarch64-apple-darwin",
                "codex",
                Ancestor::Host,
            ),
            ("/bin/zsh", "claude", Ancestor::Shell),
            ("/home/u/.local/bin/claude", "codex", Ancestor::Other),
            ("/usr/bin/python3", "claude", Ancestor::Other),
            ("/opt/tool/versions/3", "claude", Ancestor::Other),
        ] {
            assert_eq!(classify(Path::new(exe), host, Some(pin)), expected, "{exe}");
        }
    }

    #[test]
    fn only_a_process_proven_gone_in_this_boot_is_gone() {
        let mut child = Command::new("/bin/sleep")
            .arg("60")
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        let live = identify(child.id()).unwrap();
        assert_eq!(liveness(Some(&live)), OwnerLiveness::Running);
        let reused = OwnerProcess {
            start_time: live.start_time + 1,
            ..live.clone()
        };
        assert_eq!(liveness(Some(&reused)), OwnerLiveness::Gone);
        let other_boot = OwnerProcess {
            boot: "linux:00000000000000000000000000000001".into(),
            ..live.clone()
        };
        let other_ns = OwnerProcess {
            pid_ns: Some("pid:[1]".into()),
            ..live.clone()
        };
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(liveness(Some(&live)), OwnerLiveness::Gone);
        assert_eq!(liveness(Some(&other_boot)), OwnerLiveness::Unknown);
        assert_eq!(liveness(Some(&other_ns)), OwnerLiveness::Unknown);
        assert_eq!(liveness(None), OwnerLiveness::Unknown);
    }
}
