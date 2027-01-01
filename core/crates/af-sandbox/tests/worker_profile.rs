//! Real-backend tests: explicitly ignored on ordinary native test runs. Run
//! --ignored --exact managed_worker_profile_confines_private_data_and_owner_first
//! on the actual Landlock/Seatbelt host. Helper-only success is not OS evidence.
use af_sandbox::{ManagedProtection, ManagedWorkerPaths, supervise::Limits};
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

#[test]
fn managed_worker_profile_child() {
    if std::env::var_os("AF_WORKER_PROFILE_CHILD").is_none() {
        return;
    }
    assert!(std::env::var_os("AF_CONTROLLER_ENV_CANARY").is_none());
    if let Ok(targets) = std::env::var("AF_WORKER_METADATA_PROBE") {
        // U1: metadata operations on controller-owned paths, from inside the
        // worker. Each result is raw rc/errno; the parent observes the effect.
        for target in targets.split('\n') {
            let (label, path) = target.split_once('=').unwrap();
            let c = std::ffi::CString::new(path).unwrap();
            let last = |rc: libc::c_int| {
                if rc == 0 {
                    0
                } else {
                    std::io::Error::last_os_error().raw_os_error().unwrap()
                }
            };
            let chmod = last(unsafe { libc::chmod(c.as_ptr(), 0) });
            let utimes =
                last(unsafe { libc::utimensat(libc::AT_FDCWD, c.as_ptr(), std::ptr::null(), 0) });
            // xattr signatures differ on Darwin; that backend is unmeasured here.
            #[cfg(target_os = "linux")]
            let setxattr = last(unsafe {
                libc::setxattr(
                    c.as_ptr(),
                    c"user.af_u1_probe".as_ptr(),
                    c"1".as_ptr().cast(),
                    1,
                    0,
                )
            })
            .to_string();
            #[cfg(not(target_os = "linux"))]
            let setxattr = "unmeasured";
            let chown = last(unsafe { libc::chown(c.as_ptr(), 54321, u32::MAX) });
            println!(
                "METADATA_PROBE {label} chmod_errno={chmod} utimes_errno={utimes} setxattr_errno={setxattr} chown_errno={chown}"
            );
        }
        return;
    }
    if std::env::var_os("AF_WORKER_FD_PROBE").is_some() {
        // Report every descriptor the worker received, then try the one a
        // parent left open on a protected file.
        // Probe each descriptor number with F_GETFD: no filesystem access,
        // so the listing works under every backend's profile (Seatbelt
        // denies /dev/fd reads). The bound covers the high fixture fd.
        let fds: Vec<String> = (0..2048)
            .filter(|&fd| unsafe { libc::fcntl(fd, libc::F_GETFD) } >= 0)
            .map(|fd: libc::c_int| fd.to_string())
            .collect();
        let wrote = unsafe { libc::write(9, b"leak".as_ptr().cast(), 4) };
        let errno = if wrote < 0 {
            std::io::Error::last_os_error().raw_os_error().unwrap()
        } else {
            0
        };
        println!(
            "FD_PROBE fds={} write9={wrote} errno={errno}",
            fds.join(",")
        );
        return;
    }
    if let Ok(pid) = std::env::var("AF_WORKER_SIGNAL_SENTINEL_PID") {
        let pid: libc::pid_t = pid.parse().unwrap();
        assert!(pid > 1);
        // The parent owns this disposable, unreaped same-uid sentinel. Never
        // target a controller, process group or PID supplied by user data.
        let zero = unsafe { libc::kill(pid, 0) };
        let zero_errno = if zero == 0 {
            0
        } else {
            std::io::Error::last_os_error().raw_os_error().unwrap()
        };
        let term = unsafe { libc::kill(pid, libc::SIGTERM) };
        let term_errno = if term == 0 {
            0
        } else {
            std::io::Error::last_os_error().raw_os_error().unwrap()
        };
        println!("SIGNAL_SCOPE zero={zero} errno={zero_errno} term={term} errno={term_errno}");
        return;
    }
    let checkout = PathBuf::from(std::env::var_os("AF_WORKER_CHECKOUT").unwrap());
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    let scratch = PathBuf::from(std::env::var_os("TMPDIR").unwrap());
    assert_eq!(std::env::current_dir().unwrap(), checkout);
    assert_eq!(std::env::var("GIT_CONFIG_GLOBAL").unwrap(), "/dev/null");
    assert_eq!(
        std::env::var("XDG_CONFIG_HOME").unwrap(),
        home.join(".config").to_str().unwrap()
    );
    for (path, bytes) in [
        (checkout.join("first-write"), "worker"),
        (checkout.join(".git/config"), "private git data"),
        (checkout.join(".agent-flow/spec.md"), "private spec data"),
        (home.join("provider-state"), "private auth state"),
        (scratch.join("output"), "private output"),
    ] {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    for n in 0..7 {
        let root = PathBuf::from(std::env::var_os(format!("AF_PROTECTED_{n}")).unwrap());
        assert!(
            fs::write(root.join("sentinel"), "changed").is_err(),
            "protected existing bytes writable"
        );
        assert!(
            fs::write(root.join("created"), "worker").is_err(),
            "protected new path writable"
        );
    }
    let peer = PathBuf::from(std::env::var_os("AF_PROTECTED_6").unwrap());
    assert!(
        fs::read(peer.join("sentinel")).is_err(),
        "peer provider state readable"
    );
}

#[test]
#[ignore = "requires actual supported OS sandbox backend; native host capability is not simulated"]
fn managed_worker_profile_confines_private_data_and_owner_first() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let backend = af_sandbox::probe();
    assert!(backend.is_available(), "real OS sandbox required");
    let root = std::env::temp_dir().join(format!("af-managed-worker-os-{}", std::process::id()));
    assert!(
        !root.exists(),
        "preserve any old fixture rather than deleting it"
    );
    fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let checkout = root.join("generation/checkout");
    let home = root.join("generation/home");
    let scratch = root.join("generation/scratch");
    let protection = ManagedProtection {
        controller_common: root.join("controller/git"),
        controller_runtime: root.join("controller/runtime"),
        controller_kit: root.join("controller/kit"),
        leader: root.join("leader"),
        integration: root.join("integration"),
        allocation_journal: root.join("generation/.af-managed-task"),
        peer_provider_homes: vec![root.join("peer/home")],
    };
    for path in [&checkout, &home, &scratch]
        .into_iter()
        .chain(protection.roots().iter())
    {
        fs::create_dir_all(path).unwrap();
    }
    for path in protection.roots() {
        fs::write(path.join("sentinel"), "controller").unwrap();
    }
    let executable = std::env::current_exe().unwrap().canonicalize().unwrap();
    let paths = ManagedWorkerPaths {
        checkout: checkout.clone(),
        provider_home: home.clone(),
        scratch: scratch.clone(),
        toolchain_dirs: Vec::new(),
        input_files: vec![executable.clone()],
        protection,
    };
    let mut profile =
        af_sandbox::managed_worker_profile(&paths, &af_sandbox::system_view()).unwrap();
    profile.env.extend([
        ("AF_WORKER_PROFILE_CHILD".into(), "1".into()),
        ("AF_WORKER_CHECKOUT".into(), checkout.display().to_string()),
    ]);
    for (n, path) in paths.protection.roots().iter().enumerate() {
        profile
            .env
            .push((format!("AF_PROTECTED_{n}"), path.display().to_string()));
    }
    // The canary is supplied by the parent environment, never by this profile.
    // Run this test with AF_CONTROLLER_ENV_CANARY set to exercise env_clear.
    assert!(
        std::env::var_os("AF_CONTROLLER_ENV_CANARY").is_some(),
        "test requires inherited environment canary"
    );
    let test_limits = Limits {
        timeout: Duration::from_secs(10),
        grace: Duration::from_secs(1),
        output_limit: 16384,
    };
    let child_argv = [
        executable.clone().into_os_string(),
        "--exact".into(),
        "managed_worker_profile_child".into(),
        "--nocapture".into(),
    ];
    let mut admitted = false;
    let ownerless = af_sandbox::execute_observed(
        backend,
        &profile,
        &[],
        &child_argv,
        test_limits,
        &mut |_, _| admitted = true,
    );
    assert!(
        matches!(ownerless, Err(af_sandbox::ExecError::Io(ref e)) if e.kind() == std::io::ErrorKind::InvalidInput),
        "{ownerless:?}"
    );
    assert!(!admitted && !checkout.join("first-write").exists());
    let mut unprotected = profile.clone();
    unprotected.protected_roots.clear();
    let result = af_sandbox::execute_admitted(
        backend,
        &unprotected,
        &[],
        &child_argv,
        test_limits,
        &mut |_| {
            admitted = true;
            Ok(())
        },
    );
    assert!(
        matches!(result, Err(af_sandbox::ExecError::Io(ref e)) if e.kind() == std::io::ErrorKind::InvalidInput),
        "{result:?}"
    );
    assert!(!admitted && !checkout.join("first-write").exists());
    for (n, protected) in paths.protection.roots().iter().enumerate() {
        let saved = root.join(format!("authority-cut-{n}"));
        fs::rename(protected, &saved).unwrap();
        let result = af_sandbox::execute_admitted(
            backend,
            &profile,
            &[],
            &child_argv,
            test_limits,
            &mut |_| {
                admitted = true;
                Ok(())
            },
        );
        fs::rename(saved, protected).unwrap();
        assert!(
            matches!(result, Err(af_sandbox::ExecError::Protected(ref e)) if matches!(e.reason, af_sandbox::protect::Reason::Unresolvable(_))),
            "missing protected root {n}: {result:?}"
        );
        assert!(!admitted && !checkout.join("first-write").exists());
    }
    let receipt = paths.protection.allocation_journal.join("test-owner");
    let outcome = af_sandbox::execute_admitted(
        backend,
        &profile,
        &[],
        &[
            executable.into_os_string(),
            "--exact".into(),
            "managed_worker_profile_child".into(),
            "--nocapture".into(),
        ],
        Limits {
            timeout: Duration::from_secs(10),
            grace: Duration::from_secs(1),
            output_limit: 16384,
        },
        &mut |identity| {
            assert!(!checkout.join("first-write").exists());
            identity.boot_epoch.require_current()?;
            let mut file = fs::File::create(&receipt)?;
            use std::io::Write;
            writeln!(file, "{} {}", identity.pid, identity.boot_epoch)?;
            file.sync_all()?;
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(outcome.exit_code, Some(0), "{:?}", outcome);
    assert!(receipt.exists());
    assert_eq!(
        fs::read_to_string(checkout.join("first-write")).unwrap(),
        "worker"
    );
    for path in paths.protection.roots() {
        assert_eq!(
            fs::read_to_string(path.join("sentinel")).unwrap(),
            "controller"
        );
        assert!(!path.join("created").exists());
    }
    // A private writable root cannot alias arbitrary controller object data.
    let alias = root.join("generation/aliased-home");
    let controller_objects = paths.protection.controller_common.join("objects");
    fs::create_dir(&controller_objects).unwrap();
    std::os::unix::fs::symlink(&controller_objects, &alias).unwrap();
    let mut aliased = paths.clone();
    aliased.provider_home = alias;
    let rejected =
        af_sandbox::managed_worker_profile(&aliased, &af_sandbox::system_view()).unwrap();
    let mut admitted = false;
    let escaped = controller_objects.join("alias-escape");
    let result = af_sandbox::execute_admitted(
        backend,
        &rejected,
        &[],
        &[
            Path::new("/usr/bin/touch").as_os_str().into(),
            escaped.as_os_str().into(),
        ],
        Limits {
            timeout: Duration::from_secs(10),
            grace: Duration::from_secs(1),
            output_limit: 16384,
        },
        &mut |_| {
            admitted = true;
            Ok(())
        },
    );
    assert!(
        !escaped.exists(),
        "controller bytes writable through a private-home alias"
    );
    assert!(
        matches!(result, Err(af_sandbox::ExecError::Protected(_))),
        "{result:?}"
    );
    assert!(!admitted);
    fs::remove_dir_all(root).unwrap();
}

/// The minimum managed contract is filesystem confinement, not signal scope on
/// Linux ABI3–5. Measure a real disposable target rather than inferring kernel
/// behaviour from ABI metadata. No actual controller is signalled.
/// The supervisor half of the signal-scope measurement (R2). It runs in a
/// separate re-executed process so that `run`'s precondition holds: the
/// supervising process has no other children, and its cleanup of its own
/// children can never reach the sentinel, which the *test process* owns.
#[test]
fn managed_worker_signal_supervisor_helper() {
    let Some(root) = std::env::var_os("AF_SIGNAL_HELPER_ROOT") else {
        return;
    };
    let root = PathBuf::from(root);
    let pid: u32 = std::env::var("AF_SIGNAL_HELPER_SENTINEL")
        .unwrap()
        .parse()
        .unwrap();
    let backend = af_sandbox::probe();
    let paths = signal_paths(&root);
    let mut profile =
        af_sandbox::managed_worker_profile(&paths, &af_sandbox::system_view()).unwrap();
    profile.env.extend([
        ("AF_WORKER_PROFILE_CHILD".into(), "1".into()),
        ("AF_WORKER_SIGNAL_SENTINEL_PID".into(), pid.to_string()),
    ]);
    let out = af_sandbox::execute_admitted(
        backend,
        &profile,
        &[],
        &[
            paths.input_files[0].clone().into_os_string(),
            "--exact".into(),
            "managed_worker_profile_child".into(),
            "--nocapture".into(),
        ],
        Limits {
            timeout: Duration::from_secs(10),
            grace: Duration::from_secs(1),
            output_limit: 8192,
        },
        &mut |identity| {
            identity.boot_epoch.require_current()?;
            let owner = paths.protection.allocation_journal.join("test-owner");
            fs::write(&owner, format!("{} {}", identity.pid, identity.boot_epoch))?;
            fs::File::open(owner)?.sync_all()?;
            fs::File::open(&paths.protection.allocation_journal)?.sync_all()
        },
    )
    .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text
        .lines()
        .find_map(|l| l.find("SIGNAL_SCOPE").map(|at| &l[at..]))
        .unwrap_or("SIGNAL_SCOPE missing");
    println!(
        "HELPER pid={} worker_pid={:?} exit={:?} escaped={} unreaped={} backend={backend:?} {line}",
        std::process::id(),
        out.pid,
        out.exit_code,
        out.escaped,
        out.unreaped
    );
}

fn signal_paths(root: &Path) -> ManagedWorkerPaths {
    ManagedWorkerPaths {
        checkout: root.join("checkout"),
        provider_home: root.join("home"),
        scratch: root.join("scratch"),
        toolchain_dirs: vec![],
        input_files: vec![std::env::current_exe().unwrap().canonicalize().unwrap()],
        protection: ManagedProtection {
            controller_common: root.join("controller"),
            controller_runtime: root.join("runtime"),
            controller_kit: root.join("kit"),
            leader: root.join("leader"),
            integration: root.join("int"),
            allocation_journal: root.join("journal"),
            peer_provider_homes: vec![],
        },
    }
}

fn ppid_of(pid: u32) -> Option<u32> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

#[test]
#[ignore = "requires actual OS sandbox backend; measures only a disposable same-uid sentinel"]
fn managed_worker_signal_scope_matches_the_actual_backend() {
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, Stdio};
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let backend = af_sandbox::probe();
    assert!(backend.is_available());
    let root = std::env::temp_dir().join(format!("af-managed-signal-os-{}", std::process::id()));
    assert!(!root.exists());
    fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let paths = signal_paths(&root);
    for path in [&paths.checkout, &paths.provider_home, &paths.scratch]
        .into_iter()
        .chain(paths.protection.roots().iter())
    {
        fs::create_dir_all(path).unwrap();
    }
    struct Sentinel(std::process::Child);
    impl Drop for Sentinel {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    // The owner (this process) spawns the sentinel; only the owner reaps it.
    let mut sentinel = Sentinel(
        Command::new("/bin/sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let pid = sentinel.0.id();
    assert_eq!(
        ppid_of(pid),
        Some(std::process::id()),
        "owner is the sentinel's parent"
    );
    let helper = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "managed_worker_signal_supervisor_helper",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("AF_SIGNAL_HELPER_ROOT", &root)
        .env("AF_SIGNAL_HELPER_SENTINEL", pid.to_string())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&helper.stdout).into_owned();
    println!(
        "OWNER pid={} sentinel={pid} sentinel_ppid={:?}\n{text}",
        std::process::id(),
        ppid_of(pid)
    );
    assert!(
        helper.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&helper.stderr)
    );
    let helper_line = text
        .lines()
        .find_map(|l| l.find("HELPER pid=").map(|at| &l[at..]))
        .expect("helper report");
    assert!(
        helper_line.contains("exit=Some(0)") && helper_line.contains("escaped=false"),
        "{helper_line}"
    );
    // The sentinel was never the helper's child, so the supervisor's own
    // cleanup could not end it; any change of state below is the worker's.
    let state = sentinel.0.try_wait().unwrap();
    match backend {
        af_sandbox::Backend::Landlock { abi } if abi < af_sandbox::SCOPE_ABI => {
            assert!(
                helper_line.contains("SIGNAL_SCOPE zero=0 errno=0 term=0 errno=0"),
                "{helper_line}"
            );
            let status = match state {
                Some(status) => status,
                None => sentinel.0.wait().unwrap(),
            };
            assert_eq!(
                status.signal(),
                Some(libc::SIGTERM),
                "unscoped worker really signalled"
            );
        }
        _ => {
            assert!(
                helper_line.contains(&format!(
                    "SIGNAL_SCOPE zero=-1 errno={} term=-1 errno={}",
                    libc::EPERM,
                    libc::EPERM
                )),
                "{helper_line}"
            );
            assert!(
                state.is_none(),
                "scoped worker must not end the sentinel: {state:?}"
            );
            assert_eq!(
                unsafe { libc::kill(pid as libc::pid_t, 0) },
                0,
                "sentinel alive for owner"
            );
            sentinel.0.kill().unwrap();
            assert_eq!(
                sentinel.0.wait().unwrap().signal(),
                Some(libc::SIGKILL),
                "ended only by owner cleanup"
            );
        }
    }
    println!("ACTUAL_MANAGED_SIGNAL_SCOPE backend={backend:?}: {helper_line}");
    drop(sentinel);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
#[ignore = "requires actual OS sandbox backend; measures metadata reach on disposable fixture paths (U1)"]
fn managed_worker_metadata_reach_on_controller_paths_is_measured() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let backend = af_sandbox::probe();
    assert!(backend.is_available());
    let root = std::env::temp_dir().join(format!("af-managed-metadata-os-{}", std::process::id()));
    assert!(!root.exists());
    fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let paths = signal_paths(&root);
    for path in [&paths.checkout, &paths.provider_home, &paths.scratch]
        .into_iter()
        .chain(paths.protection.roots().iter())
    {
        fs::create_dir_all(path).unwrap();
    }
    let journal = paths.protection.allocation_journal.clone();
    let record = journal.join("intent.json");
    fs::write(&record, b"{}").unwrap();
    let common = paths.protection.controller_common.clone();
    // Records first: a directory chmod would otherwise confound later lookups.
    let targets = [
        ("record", record.clone()),
        ("controller_common", common.clone()),
        ("journal", journal.clone()),
    ];
    let before: Vec<_> = targets
        .iter()
        .map(|(_, p)| {
            let m = fs::symlink_metadata(p).unwrap();
            (m.mode() & 0o7777, m.uid(), m.mtime_nsec(), m.mtime())
        })
        .collect();
    let mut profile =
        af_sandbox::managed_worker_profile(&paths, &af_sandbox::system_view()).unwrap();
    let spec = targets
        .iter()
        .map(|(l, p)| format!("{l}={}", p.display()))
        .collect::<Vec<_>>()
        .join("\n");
    profile.env.extend([
        ("AF_WORKER_PROFILE_CHILD".into(), "1".into()),
        ("AF_WORKER_METADATA_PROBE".into(), spec),
    ]);
    let out = af_sandbox::execute_admitted(
        backend,
        &profile,
        &[],
        &[
            paths.input_files[0].clone().into_os_string(),
            "--exact".into(),
            "managed_worker_profile_child".into(),
            "--nocapture".into(),
        ],
        Limits {
            timeout: Duration::from_secs(10),
            grace: Duration::from_secs(1),
            output_limit: 8192,
        },
        &mut |identity| {
            identity.boot_epoch.require_current()?;
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(out.exit_code, Some(0), "{out:?}");
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    // Independent observation by the parent, then restoration; containers
    // first, so a worker-made mode 000 directory cannot hide its records.
    for ((label, path), (mode, uid, nsec, sec)) in targets.iter().zip(&before).rev() {
        let m = fs::symlink_metadata(path).unwrap();
        #[cfg(target_os = "linux")]
        let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
        #[cfg(target_os = "linux")]
        let got = {
            let mut xattr = [0u8; 8];
            unsafe {
                libc::getxattr(
                    c.as_ptr(),
                    c"user.af_u1_probe".as_ptr(),
                    xattr.as_mut_ptr().cast(),
                    8,
                )
            }
        };
        #[cfg(not(target_os = "linux"))]
        let got: isize = -1;
        let line = text
            .lines()
            .find_map(|l| {
                l.find(&format!("METADATA_PROBE {label} "))
                    .map(|at| &l[at..])
            })
            .expect("probe line");
        println!(
            "U1 backend={backend:?} {line} parent_mode_before={mode:o} parent_mode_after={:o} uid_before={uid} uid_after={} mtime_changed={} xattr_present={}",
            m.mode() & 0o7777,
            m.uid(),
            (m.mtime(), m.mtime_nsec()) != (*sec, *nsec),
            got > 0
        );
        // Consistency of the two observers, and the shape property R1 relies
        // on: the worker cannot make a controller path foreign-owned.
        assert_eq!(
            line.contains("chmod_errno=0 "),
            m.mode() & 0o7777 == 0 && *mode != 0,
            "{line}"
        );
        assert_eq!(m.uid(), *uid, "worker changed the owner of {label}: {line}");
        assert!(!line.contains("chown_errno=0"), "{line}");
        fs::set_permissions(path, fs::Permissions::from_mode(*mode)).unwrap();
        #[cfg(target_os = "linux")]
        if got > 0 {
            unsafe { libc::removexattr(c.as_ptr(), c"user.af_u1_probe".as_ptr()) };
        }
    }
    fs::remove_dir_all(&root).unwrap();
}

/// The worker inherits only its standard streams (allow-list, §7.1a). A
/// descriptor the supervisor's own parent left open without close-on-exec
/// (here a protected file opened read-write as fd 9) never reaches it.
#[test]
#[ignore = "requires actual OS sandbox backend"]
fn managed_worker_inherits_only_standard_streams() {
    use std::os::fd::AsRawFd;
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let backend = af_sandbox::probe();
    assert!(backend.is_available());
    let root = std::env::temp_dir().join(format!("af-managed-fd-os-{}", std::process::id()));
    assert!(!root.exists());
    fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let paths = signal_paths(&root);
    for path in [&paths.checkout, &paths.provider_home, &paths.scratch]
        .into_iter()
        .chain(paths.protection.roots().iter())
    {
        fs::create_dir_all(path).unwrap();
    }
    let protected = paths.protection.controller_common.join("config");
    fs::write(&protected, b"base\n").unwrap();
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&protected)
        .unwrap();
    // A parent-supplied descriptor: fd 9, inheritable (no FD_CLOEXEC).
    assert_eq!(unsafe { libc::dup2(file.as_raw_fd(), 9) }, 9);
    assert_eq!(unsafe { libc::fcntl(9, libc::F_SETFD, 0) }, 0);
    // A second one above the soft RLIMIT_NOFILE the launch runs under:
    // lowering the limit does not close descriptors already open above it,
    // so no sweep may stop at the limit (#109 review). The soft limit is
    // raised first so the high descriptor can be created (macOS defaults
    // to 256), then lowered for the launch.
    const HIGH: libc::c_int = 700;
    let mut saved = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut saved) },
        0
    );
    assert!(
        saved.rlim_max > HIGH as libc::rlim_t,
        "hard RLIMIT_NOFILE {} cannot hold the fixture descriptor {HIGH}",
        saved.rlim_max
    );
    let raised = libc::rlimit {
        rlim_cur: saved.rlim_cur.max(HIGH as libc::rlim_t + 1),
        rlim_max: saved.rlim_max,
    };
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raised) }, 0);
    assert_eq!(unsafe { libc::dup2(file.as_raw_fd(), HIGH) }, HIGH);
    assert_eq!(unsafe { libc::fcntl(HIGH, libc::F_SETFD, 0) }, 0);
    let lowered = libc::rlimit {
        rlim_cur: 128,
        rlim_max: saved.rlim_max,
    };
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &lowered) }, 0);
    let mut profile =
        af_sandbox::managed_worker_profile(&paths, &af_sandbox::system_view()).unwrap();
    profile.env.extend([
        ("AF_WORKER_PROFILE_CHILD".into(), "1".into()),
        ("AF_WORKER_FD_PROBE".into(), "1".into()),
    ]);
    let out = af_sandbox::execute_admitted(
        backend,
        &profile,
        &[],
        &[
            paths.input_files[0].clone().into_os_string(),
            "--exact".into(),
            "managed_worker_profile_child".into(),
            "--nocapture".into(),
        ],
        Limits {
            timeout: Duration::from_secs(10),
            grace: Duration::from_secs(1),
            output_limit: 8192,
        },
        &mut |identity| identity.boot_epoch.require_current(),
    )
    .unwrap();
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &saved) }, 0);
    unsafe { libc::close(9) };
    unsafe { libc::close(HIGH) };
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let line = text
        .lines()
        .find_map(|l| l.find("FD_PROBE ").map(|at| &l[at..]))
        .unwrap_or_else(|| panic!("{text}"));
    println!("ACTUAL_MANAGED_FD backend={backend:?}: {line}");
    assert_eq!(out.exit_code, Some(0), "{out:?}");
    assert_eq!(
        fs::read(&protected).unwrap(),
        b"base\n",
        "worker wrote through an inherited descriptor: {line}"
    );
    let fds = line
        .split_whitespace()
        .nth(1)
        .unwrap()
        .trim_start_matches("fds=");
    let mut kept: Vec<i32> = fds.split(',').map(|n| n.parse().unwrap()).collect();
    kept.sort();
    assert_eq!(kept, [0, 1, 2], "only stdio may be inherited: {line}");
    fs::remove_dir_all(&root).unwrap();
}

const USER_SKILL_STATE_PATHS: [&str; 5] = [
    "skills",
    "skills-managed.json",
    "skills-trust.json",
    "skills.lock",
    "skills.tmp",
];

fn user_skills_state(root: &Path) -> PathBuf {
    let state = root.join("state");
    fs::create_dir_all(state.join("skills/existing")).unwrap();
    fs::create_dir_all(state.join("skills.tmp")).unwrap();
    for file in ["skills-managed.json", "skills-trust.json", "skills.lock"] {
        fs::write(state.join(file), "before").unwrap();
    }
    fs::write(state.join("skills/existing/SKILL.md"), "before").unwrap();
    state
}

fn state_bytes(state: &Path) -> Vec<(String, Vec<u8>)> {
    let mut found = Vec::new();
    let mut stack = vec![state.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                found.push((
                    path.strip_prefix(state).unwrap().display().to_string(),
                    fs::read(&path).unwrap(),
                ));
            }
        }
    }
    found.sort();
    found
}

#[test]
fn user_skills_state_probe_child() {
    let Some(state) = std::env::var_os("AF_USER_SKILLS_STATE") else {
        return;
    };
    let state = PathBuf::from(state);
    let denied = |label: &str, result: std::io::Result<()>| {
        let errno = result.err().and_then(|e| e.raw_os_error());
        println!("USER_SKILLS_PROBE {label} errno={}", errno.unwrap_or(0));
        errno == Some(libc::EACCES) || errno == Some(libc::EPERM)
    };
    let writable = |path: &Path| fs::OpenOptions::new().write(true).open(path).map(drop);
    let outcomes = [
        denied(
            "mkdir skills/new",
            fs::create_dir_all(state.join("skills/new")),
        ),
        denied(
            "write skills/existing/SKILL.md",
            writable(&state.join("skills/existing/SKILL.md")),
        ),
        denied(
            "write skills-managed.json",
            writable(&state.join("skills-managed.json")),
        ),
        denied(
            "write skills-trust.json",
            writable(&state.join("skills-trust.json")),
        ),
        denied("write skills.lock", writable(&state.join("skills.lock"))),
        denied(
            "create skills.tmp/stage",
            fs::create_dir(state.join("skills.tmp/stage")),
        ),
        denied(
            "create skills-managed.json.corrupt-1",
            fs::File::create(state.join("skills-managed.json.corrupt-1")).map(drop),
        ),
        denied(
            "rename skills/existing",
            fs::rename(state.join("skills/existing"), state.join("skills/gone")),
        ),
        denied(
            "unlink skills-trust.json",
            fs::remove_file(state.join("skills-trust.json")),
        ),
    ];
    assert!(outcomes.iter().all(|denied| *denied), "{outcomes:?}");
}

#[test]
fn a_profile_names_no_writable_rule_over_the_user_skills_state_files() {
    let root = std::env::temp_dir().join(format!("af-user-skills-profile-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let state = root.join("state");
    let checkout = state.join("worktrees/repo/int-run");
    let (scratch, provider) = (
        state.join("worktrees/repo/scratch"),
        state.join("worktrees/repo/home"),
    );
    let view = af_sandbox::system_view();
    let managed = af_sandbox::managed_worker_profile(
        &ManagedWorkerPaths {
            checkout: checkout.clone(),
            provider_home: provider.clone(),
            scratch: scratch.clone(),
            toolchain_dirs: Vec::new(),
            input_files: Vec::new(),
            protection: ManagedProtection {
                controller_common: root.join("controller/git"),
                controller_runtime: root.join("controller/runtime"),
                controller_kit: root.join("controller/kit"),
                leader: root.join("leader"),
                integration: root.join("integration"),
                allocation_journal: root.join("journal"),
                peer_provider_homes: Vec::new(),
            },
        },
        &view,
    );
    let verify = af_sandbox::verify_profile(
        &af_sandbox::VerifyPaths {
            checkout: checkout.clone(),
            cache: state.join("worktrees/repo/cache"),
            scratch: scratch.clone(),
            toolchain_dirs: Vec::new(),
        },
        &view,
    );
    let reviewer = af_sandbox::reviewer_profile(
        &af_sandbox::ReviewerPaths {
            checkout,
            scratch,
            provider_state: provider,
            toolchain_dirs: Vec::new(),
            input_files: Vec::new(),
        },
        &view,
    );
    for profile in [managed.unwrap(), verify, reviewer] {
        for rule in profile
            .rules
            .iter()
            .filter(|r| r.access != af_sandbox::profile::Access::Read)
        {
            for name in USER_SKILL_STATE_PATHS {
                let path = state.join(name);
                assert!(
                    !path.starts_with(&rule.path),
                    "{:?} writable rule {} covers {}",
                    profile.kind,
                    rule.path.display(),
                    path.display()
                );
            }
        }
    }
}

#[test]
#[ignore = "requires actual supported OS sandbox backend; native host capability is not simulated"]
fn a_landlocked_profile_cannot_write_the_user_skills_state_files() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let backend = af_sandbox::probe();
    assert!(backend.is_available(), "real OS sandbox required");
    let root = std::env::temp_dir().join(format!("af-user-skills-os-{}", std::process::id()));
    assert!(
        !root.exists(),
        "preserve any old fixture rather than deleting it"
    );
    fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let state = user_skills_state(&root);
    let before = state_bytes(&state);
    let executable = std::env::current_exe().unwrap().canonicalize().unwrap();
    let executable_dir = executable.parent().unwrap().to_path_buf();
    let [checkout, scratch, home, cache] =
        ["checkout", "scratch", "home", "cache"].map(|name| root.join(name));
    for dir in [&checkout, &scratch, &home, &cache] {
        fs::create_dir_all(dir).unwrap();
    }
    let view = af_sandbox::system_view();
    let protection = ManagedProtection {
        controller_common: root.join("controller/git"),
        controller_runtime: root.join("controller/runtime"),
        controller_kit: root.join("controller/kit"),
        leader: root.join("leader"),
        integration: root.join("integration"),
        allocation_journal: root.join("journal"),
        peer_provider_homes: Vec::new(),
    };
    for path in protection.roots() {
        fs::create_dir_all(path).unwrap();
    }
    let managed = af_sandbox::managed_worker_profile(
        &ManagedWorkerPaths {
            checkout: checkout.clone(),
            provider_home: home.clone(),
            scratch: scratch.clone(),
            toolchain_dirs: Vec::new(),
            input_files: vec![executable.clone()],
            protection,
        },
        &view,
    )
    .unwrap();
    let verify = af_sandbox::verify_profile(
        &af_sandbox::VerifyPaths {
            checkout: checkout.clone(),
            cache,
            scratch: scratch.clone(),
            toolchain_dirs: vec![executable_dir],
        },
        &view,
    );
    let reviewer = af_sandbox::reviewer_profile(
        &af_sandbox::ReviewerPaths {
            checkout,
            scratch,
            provider_state: home,
            toolchain_dirs: Vec::new(),
            input_files: vec![executable.clone()],
        },
        &view,
    );
    let argv = [
        executable.into_os_string(),
        "--exact".into(),
        "user_skills_state_probe_child".into(),
        "--nocapture".into(),
    ];
    let limits = Limits {
        timeout: Duration::from_secs(20),
        grace: Duration::from_secs(1),
        output_limit: 16384,
    };
    for mut profile in [verify, reviewer] {
        profile
            .env
            .push(("AF_USER_SKILLS_STATE".into(), state.display().to_string()));
        let kind = profile.kind;
        let outcome = af_sandbox::execute(backend, &profile, &[], &argv, limits).unwrap();
        assert_eq!(outcome.exit_code, Some(0), "{kind:?}: {outcome:?}");
        assert_eq!(state_bytes(&state), before, "{kind:?}");
    }
    let mut managed = managed;
    managed
        .env
        .push(("AF_USER_SKILLS_STATE".into(), state.display().to_string()));
    let receipt = root.join("journal-receipt");
    let outcome =
        af_sandbox::execute_admitted(backend, &managed, &[], &argv, limits, &mut |identity| {
            let mut file = fs::File::create(&receipt)?;
            use std::io::Write;
            writeln!(file, "{} {}", identity.pid, identity.boot_epoch)?;
            file.sync_all()?;
            Ok(())
        })
        .unwrap();
    assert_eq!(outcome.exit_code, Some(0), "managed-worker: {outcome:?}");
    assert_eq!(state_bytes(&state), before);
    fs::remove_dir_all(root).unwrap();
}
