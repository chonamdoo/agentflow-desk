//! N1 launch admission (§7.1a); ledger #31/#186 process supervision kept.
use af_sandbox::supervise::{self, Limits};
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let n = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let p = std::env::temp_dir().join(format!("af-admission-{}-{n}", std::process::id()));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn limits() -> Limits {
    Limits {
        timeout: Duration::from_secs(3),
        grace: Duration::from_millis(100),
        output_limit: 4096,
    }
}

#[test]
fn owner_receipt_is_durable_before_the_workers_first_write() {
    let _serial = SERIAL.lock().unwrap();
    let f = Fixture::new();
    let owner = f.0.join("owner");
    let marker = f.0.join("first-write");
    let mut command = Command::new("/bin/sh");
    command.current_dir(&f.0).args([
        "-c",
        "if test -s owner; then printf owned > first-write; else printf unowned > first-write; fi",
    ]);
    let mut wrote_before_owner = false;
    let outcome = supervise::run_admitted(command, limits(), || Ok(()), &mut |identity| {
        let pid = identity.pid;
        let start = identity.start_time;
        let deadline = Instant::now() + Duration::from_millis(200);
        while !marker.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        wrote_before_owner = marker.exists();
        let mut out = File::create(&owner).unwrap();
        writeln!(out, "{pid} {} {pid}", start).unwrap();
        out.sync_all().unwrap();
        File::open(&f.0).unwrap().sync_all().unwrap();
        Ok(())
    })
    .unwrap();
    assert_eq!(outcome.exit_code, Some(0));
    assert!(
        !wrote_before_owner,
        "worker performed its first write before its owner receipt"
    );
    assert_eq!(fs::read_to_string(&marker).unwrap(), "owned");
}

#[test]
fn refusing_ownership_never_executes_the_worker() {
    let _serial = SERIAL.lock().unwrap();
    let f = Fixture::new();
    let marker = f.0.join("first-write");
    let mut command = Command::new("/bin/sh");
    command
        .current_dir(&f.0)
        .args(["-c", "printf leaked > first-write"]);
    let mut identity = None;
    let result = supervise::run_admitted(command, limits(), || Ok(()), &mut |id| {
        identity = Some(id);
        Err(std::io::Error::from_raw_os_error(libc::EIO))
    })
    .unwrap_err();
    assert_eq!(result.raw_os_error(), Some(libc::EIO));
    assert!(!marker.exists());
    let id = identity.unwrap();
    assert!(!supervise::still_running(id.pid, id.start_time));
}

#[test]
fn a_panicking_owner_callback_closes_the_gate_without_hanging() {
    let _serial = SERIAL.lock().unwrap();
    let f = Fixture::new();
    let marker = f.0.join("first-write");
    let mut command = Command::new("/bin/sh");
    command
        .current_dir(&f.0)
        .args(["-c", "printf leaked > first-write"]);
    let started = Instant::now();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = supervise::run_admitted(command, limits(), || Ok(()), &mut |_| {
            panic!("owner publication panic")
        });
    }));
    assert!(result.is_err());
    assert!(!marker.exists());
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[cfg(target_os = "linux")]
#[test]
fn controller_death_while_publishing_owner_never_executes_the_worker() {
    const MODE: &str = "AF_ADMISSION_HELPER_DIRECTORY";
    if let Some(directory) = std::env::var_os(MODE) {
        let directory = PathBuf::from(directory);
        let mut command = Command::new("/bin/sh");
        command
            .current_dir(&directory)
            .args(["-c", "printf leaked > first-write"]);
        let _ = supervise::run_admitted(command, limits(), || Ok(()), &mut |id| {
            let mut f = File::create(directory.join("owner-ready.tmp")).unwrap();
            writeln!(f, "{} {} {}", id.pid, id.start_time, id.pgid).unwrap();
            f.sync_all().unwrap();
            fs::rename(
                directory.join("owner-ready.tmp"),
                directory.join("owner-ready"),
            )
            .unwrap();
            File::open(&directory).unwrap().sync_all().unwrap();
            loop {
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        panic!("helper must be killed before releasing exec");
    }
    let _serial = SERIAL.lock().unwrap();
    // SAFETY: this test owns its only child. Reparent the waiting worker to
    // this test process after the simulated controller's SIGKILL.
    assert_eq!(
        unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) },
        0
    );
    let f = Fixture::new();
    struct Reap(std::process::Child);
    impl Drop for Reap {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut controller = Reap(
        Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "controller_death_while_publishing_owner_never_executes_the_worker",
                "--nocapture",
            ])
            .env(MODE, &f.0)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    let ready = f.0.join("owner-ready");
    let deadline = Instant::now() + Duration::from_secs(3);
    while !ready.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(ready.exists(), "controller reached ownership publication");
    let text = fs::read_to_string(&ready).unwrap();
    let fields: Vec<u64> = text
        .split_whitespace()
        .map(|v| v.parse().unwrap())
        .collect();
    let pid = u32::try_from(fields[0]).unwrap();
    let start = fields[1];
    assert_eq!(fields[0], fields[2]);
    assert!(supervise::still_running(pid, start));
    controller.0.kill().unwrap();
    let status = controller.0.wait().unwrap();
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(status.signal(), Some(libc::SIGKILL));
    let deadline = Instant::now() + Duration::from_secs(3);
    while supervise::still_running(pid, start) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!supervise::still_running(pid, start));
    // SAFETY: the identified worker is our reparented, exited child.
    let mut status = 0;
    assert_eq!(
        unsafe { libc::waitpid(i32::try_from(pid).unwrap(), &mut status, 0) },
        i32::try_from(pid).unwrap()
    );
    assert!(!f.0.join("first-write").exists());
}

#[test]
fn closed_standard_descriptors_do_not_replace_the_admission_channel() {
    const MODE: &str = "AF_ADMISSION_CLOSED_STDIO_ROOT";
    if let Some(root) = std::env::var_os(MODE) {
        let root = PathBuf::from(root);
        // SAFETY: isolated helper owns these descriptors; the parent test's
        // standard streams remain open. Exercise actual Command redirection.
        for fd in 0..=2 {
            unsafe { libc::close(fd) };
        }
        let mut command = Command::new("/bin/sh");
        command.current_dir(&root).args([
            "-c",
            "if test -s owner; then printf owned > first-write; else printf unowned > first-write; fi",
        ]);
        let result = supervise::run_admitted(command, limits(), || Ok(()), &mut |id| {
            fs::write(
                root.join("owner"),
                format!("{} {} {}", id.pid, id.start_time, id.pgid),
            )
        });
        let good = result.is_ok_and(|outcome| outcome.exit_code == Some(0))
            && fs::read(root.join("first-write")).is_ok_and(|s| s == b"owned");
        std::process::exit(if good { 91 } else { 92 });
    }
    let _serial = SERIAL.lock().unwrap();
    let f = Fixture::new();
    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "closed_standard_descriptors_do_not_replace_the_admission_channel",
            "--nocapture",
        ])
        .env(MODE, &f.0)
        .status()
        .unwrap();
    assert_eq!(
        status.code(),
        Some(91),
        "held worker must receive admission with closed stdio"
    );
    assert_eq!(fs::read(f.0.join("first-write")).unwrap(), b"owned");
}

#[test]
fn pre_admission_chdir_failure_keeps_the_actual_spawn_errno() {
    let _serial = SERIAL.lock().unwrap();
    let f = Fixture::new();
    let mut command = Command::new("/bin/true");
    command.current_dir(f.0.join("missing-cwd"));
    let mut called = false;
    let outcome = supervise::run_admitted(command, limits(), || Ok(()), &mut |_| {
        called = true;
        Ok(())
    })
    .unwrap();
    assert!(!called);
    assert_eq!(outcome.spawn_errno, Some(libc::ENOENT), "{outcome:?}");
}

#[test]
fn admission_refusal_is_distinct_from_a_spawn_errno() {
    let _serial = SERIAL.lock().unwrap();
    let f = Fixture::new();
    let marker = f.0.join("must-not-execute");
    let mut command = Command::new("/bin/sh");
    command
        .current_dir(&f.0)
        .args(["-c", "touch must-not-execute"]);
    let mut called = false;
    let outcome = supervise::run_admitted(command, limits(), || Ok(()), &mut |_| {
        called = true;
        Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "existing launch owner",
        ))
    });
    assert!(called);
    assert!(!marker.exists());
    assert!(
        matches!(outcome, Err(ref e) if e.kind() == std::io::ErrorKind::AlreadyExists),
        "{outcome:?}"
    );
}

/// R3: a supervisor refusal before the callback (here an interrupt) reports
/// its own reason, not the child's ECANCELED symptom. Runs in a re-executed
/// helper so the raised SIGINT and installed handlers stay out of this process.
#[test]
fn pre_callback_supervisor_refusal_reports_its_reason_not_ecanceled() {
    if let Some(dir) = std::env::var_os("AF_R3_HELPER_DIR") {
        let dir = PathBuf::from(dir);
        supervise::interrupt_handlers(true);
        unsafe { libc::raise(libc::SIGINT) };
        let mut command = Command::new("/bin/sh");
        command
            .current_dir(&dir)
            .args(["-c", "touch must-not-execute"]);
        let mut called = false;
        let result = supervise::run_admitted(command, limits(), || Ok(()), &mut |_| {
            called = true;
            Ok(())
        });
        println!(
            "R3 called={called} marker={} result={:?}",
            dir.join("must-not-execute").exists(),
            result
                .as_ref()
                .map(|o| o.spawn_errno)
                .map_err(|e| e.raw_os_error())
        );
        return;
    }
    let _serial = SERIAL.lock().unwrap();
    let f = Fixture::new();
    let out = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "pre_callback_supervisor_refusal_reports_its_reason_not_ecanceled",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("AF_R3_HELPER_DIR", &f.0)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let line = text
        .lines()
        .find_map(|l| l.find("R3 called=").map(|at| &l[at..]))
        .unwrap_or_else(|| panic!("{text}{}", String::from_utf8_lossy(&out.stderr)));
    assert!(!f.0.join("must-not-execute").exists(), "{line}");
    assert_eq!(
        line,
        format!(
            "R3 called=false marker=false result=Err(Some({}))",
            libc::EINTR
        ),
        "parent refusal reason must win over the child's ECANCELED"
    );
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn verified_post_cleanup_hook_panic_reaps_direct_child() {
    let _serial = SERIAL.lock().unwrap();
    let admitted = std::sync::Arc::new(std::sync::Mutex::new(None::<(u32, u64)>));
    let mut cmd = Command::new("/bin/sleep");
    cmd.arg("30");
    let test_limits = Limits {
        timeout: Duration::from_millis(120),
        grace: Duration::from_secs(1),
        output_limit: 4096,
    };

    let kill_and_wait = |slot: &std::sync::Arc<std::sync::Mutex<Option<(u32, u64)>>>| {
        let (pid, start_time) = slot.lock().unwrap().expect("admitted child identity");
        let raw = i32::try_from(pid).unwrap();
        assert_eq!(unsafe { libc::kill(raw, libc::SIGKILL) }, 0);
        let deadline = Instant::now() + Duration::from_secs(3);
        while supervise::still_running(pid, start_time) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!supervise::still_running(pid, start_time));
        std::thread::sleep(Duration::from_millis(20));
    };

    #[cfg(target_os = "macos")]
    let res = {
        let f = Fixture::new();
        let root = af_sandbox::cgroup::Root::init(&f.0, None).unwrap();
        let scope = root.scope("01960000-0000-7000-8000-000000000001").unwrap();
        let leaf = scope.leaf("worker-1").unwrap();
        let hook_admitted = std::sync::Arc::clone(&admitted);
        let mut hook = |_leaf: &af_sandbox::cgroup::Leaf,
                        _reason: supervise::PostCleanupReason|
         -> std::io::Result<supervise::LeafCleanupStatus> {
            kill_and_wait(&hook_admitted);
            panic!("intentional verified post-cleanup hook panic");
        };
        let opts = supervise::LeafAdmission::new(
            &leaf,
            supervise::StdioMode::Pipe,
            false,
            Duration::from_secs(5),
        )
        .with_post_cleanup(&mut hook);
        supervise::run_admitted_in_leaf(cmd, test_limits, opts, &mut |id| {
            *admitted.lock().unwrap() = Some((id.pid, id.start_time));
            Ok(())
        })
    };

    #[cfg(target_os = "linux")]
    let res = {
        let keeper_slot = std::sync::Arc::new(std::sync::Mutex::new(
            None::<af_sandbox::groups::GroupKeeperIdentity>,
        ));
        let hook_admitted = std::sync::Arc::clone(&admitted);
        let hook_keeper = std::sync::Arc::clone(&keeper_slot);
        let mut hook = |_reason: supervise::PostCleanupReason| -> std::io::Result<supervise::LeafCleanupStatus> {
            kill_and_wait(&hook_admitted);
            if let Some(keeper) = *hook_keeper.lock().unwrap() {
                let _ = af_sandbox::groups::signal_verified_pid(
                    keeper.pid,
                    keeper.start_time,
                    rustix::process::Signal::KILL,
                    Instant::now() + Duration::from_secs(3),
                );
            }
            panic!("intentional verified post-cleanup hook panic");
        };
        let opts =
            supervise::GroupAdmission::new(supervise::StdioMode::Pipe).with_post_cleanup(&mut hook);
        let outcome = supervise::run_admitted_in_group(cmd, test_limits, opts, &mut |id| {
            *admitted.lock().unwrap() = Some((id.pid, id.start_time));
            *keeper_slot.lock().unwrap() = id.group_keeper;
            Ok(())
        });
        if let Some(keeper) = *keeper_slot.lock().unwrap() {
            if supervise::still_running(keeper.pid, keeper.start_time) {
                let _ = af_sandbox::groups::signal_verified_pid(
                    keeper.pid,
                    keeper.start_time,
                    rustix::process::Signal::KILL,
                    Instant::now() + Duration::from_secs(3),
                );
            }
            if let Ok(raw) = i32::try_from(keeper.pid) {
                let deadline = Instant::now() + Duration::from_secs(3);
                loop {
                    let mut st: libc::c_int = 0;
                    let rc = unsafe { libc::waitpid(raw, &mut st, libc::WNOHANG) };
                    if rc > 0 {
                        break;
                    }
                    if rc < 0 {
                        let err = std::io::Error::last_os_error().raw_os_error();
                        if err == Some(libc::EINTR) {
                            continue;
                        }
                        break;
                    }
                    if Instant::now() >= deadline {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
        outcome
    };

    let err = res.expect_err("panicking Verified hook must return Err");
    assert!(
        err.to_string()
            .contains("verified post-cleanup hook panicked"),
        "unexpected error: {err}"
    );
    let (pid, start_time) = admitted.lock().unwrap().expect("admitted child identity");
    assert!(!supervise::still_running(pid, start_time));
    let mut status: libc::c_int = 0;
    let raw = i32::try_from(pid).unwrap();
    let rc = unsafe { libc::waitpid(raw, &mut status, libc::WNOHANG) };
    assert_eq!(rc, -1);
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ECHILD)
    );
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn release_profile_verified_post_cleanup_hook_panic_reaps_direct_child() {
    let _serial = SERIAL.lock().unwrap();
    let f = Fixture::new();
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir.join("../..");
    let manifest_path = workspace_root.join("Cargo.toml");
    assert!(
        manifest_path.is_file(),
        "workspace manifest not found at {}",
        manifest_path.display()
    );
    let target_dir = f.0.join("target");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let build = Command::new(&cargo)
        .current_dir(&workspace_root)
        .env_remove("CARGO_BUILD_TARGET")
        .args([
            "build",
            "--release",
            "--locked",
            "--offline",
            "-p",
            "af-sandbox",
            "--example",
            "verified_panic_reap",
            "--manifest-path",
        ])
        .arg(&manifest_path)
        .arg("--target-dir")
        .arg(&target_dir)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "cargo build --release failed: status={:?}\nstdout:\n{}\nstderr:\n{}",
        build.status,
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    let bin = target_dir
        .join("release")
        .join("examples")
        .join("verified_panic_reap");
    assert!(
        bin.is_file(),
        "release example binary missing at {}",
        bin.display()
    );
    let out = Command::new(&bin).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "verified_panic_reap failed: status={:?}\nstdout:\n{stdout}\nstderr:\n{stderr}",
        out.status
    );
    assert!(
        stdout.contains("PASS: caught panic"),
        "missing PASS marker in stdout:\n{stdout}\nstderr:\n{stderr}"
    );
}
