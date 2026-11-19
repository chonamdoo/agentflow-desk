#![cfg(target_os = "linux")]

use std::ffi::CStr;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use af_sandbox::cgroup::Root;
use af_sandbox::supervise::{self, LeafAdmission, Limits, StdioMode, still_running};

const IN_SCOPE_ENV: &str = "AF_ADMIT_IN_USER_SCOPE";
const HELPER_MODE_ENV: &str = "AF_ADMIT_HELPER_MODE";
const HELPER_DIR_ENV: &str = "AF_ADMIT_HELPER_DIR";
const HELPER_ROOT_ENV: &str = "AF_ADMIT_HELPER_ROOT";
const HELPER_RUN_ENV: &str = "AF_ADMIT_HELPER_RUN";
const HELPER_LEAF_ENV: &str = "AF_ADMIT_HELPER_LEAF";
const HELPER_OTHER_LEAF_ENV: &str = "AF_ADMIT_HELPER_OTHER_LEAF";
const HELPER_EXTRA_ENV: &str = "AF_ADMIT_HELPER_EXTRA";
const HELPER_STDIO_ENV: &str = "AF_ADMIT_HELPER_STDIO";

static SEQ: AtomicU64 = AtomicU64::new(0);

fn default_limits() -> Limits {
    Limits {
        timeout: Duration::from_secs(15),
        grace: Duration::from_secs(2),
        output_limit: 64 * 1024,
    }
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self(Some(child))
    }

    fn id(&self) -> u32 {
        self.0.as_ref().expect("child already waited").id()
    }

    fn wait_timeout(
        &mut self,
        timeout: Duration,
    ) -> std::io::Result<Option<std::process::ExitStatus>> {
        let child = self.0.as_mut().expect("child already waited");
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(st) = child.try_wait()? {
                self.0 = None;
                return Ok(Some(st));
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline {
                if child.try_wait().ok().flatten().is_some() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

fn cgroup2_mount_point() -> Option<PathBuf> {
    let text = fs::read_to_string("/proc/self/mountinfo").ok()?;
    for line in text.split('\n') {
        let Some((left, right)) = line.split_once(" - ") else {
            continue;
        };
        if right.split([' ', '\t']).next() != Some("cgroup2") {
            continue;
        }
        let fields: Vec<&str> = left.split([' ', '\t']).filter(|s| !s.is_empty()).collect();
        if fields.len() >= 5 && fields[3] == "/" {
            return Some(PathBuf::from(fields[4]));
        }
    }
    None
}

fn self_cgroup_rel() -> Option<String> {
    let text = fs::read_to_string("/proc/self/cgroup").ok()?;
    text.split('\n')
        .find_map(|line| line.strip_prefix("0::"))
        .map(str::to_owned)
}

fn is_writable_dir(path: &Path) -> bool {
    let probe = path.join(format!(
        ".k2-probe-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    match fs::create_dir(&probe) {
        Ok(()) => {
            let _ = fs::remove_dir(&probe);
            true
        }
        Err(_) => false,
    }
}

fn delegated_parent() -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("AF_CGROUP_TEST_ROOT") {
        let p = PathBuf::from(custom);
        if p.is_dir() && is_writable_dir(&p) {
            return Some(p);
        }
        panic!("AF_CGROUP_TEST_ROOT={} is not writable", p.display());
    }
    let mount = cgroup2_mount_point()?;
    let rel = self_cgroup_rel()?;
    let uid = unsafe { libc::geteuid() };
    let self_dir = mount.join(rel.trim_start_matches('/'));
    if let Some(parent) = self_dir.parent()
        && parent != mount
        && is_writable_dir(parent)
    {
        return Some(parent.to_path_buf());
    }
    if uid == 0 && is_writable_dir(&mount) {
        return Some(mount);
    }
    None
}

fn force_cleanup_cgroup_tree(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            subdirs.push(entry.path());
        }
    }
    let _ = fs::write(dir.join("cgroup.freeze"), b"0");
    let _ = fs::write(dir.join("cgroup.kill"), b"1");
    for sub in subdirs {
        force_cleanup_cgroup_tree(&sub);
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        match fs::remove_dir(dir) {
            Ok(()) => return,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(_) => {
                let _ = fs::write(dir.join("cgroup.kill"), b"1");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

struct TestEnv {
    root_path: PathBuf,
    state_dir: PathBuf,
    root: Root,
}

impl TestEnv {
    fn new(parent: &Path, label: &str) -> Self {
        let id = format!(
            "afdesk-k2-{label}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let root_path = parent.join(&id);
        let state_dir = std::env::temp_dir().join(&id);
        let _ = fs::remove_dir_all(&state_dir);
        fs::create_dir_all(&state_dir).expect("create state_dir");
        let root = Root::init(&state_dir, Some(&root_path)).expect("Root::init");
        Self {
            root_path,
            state_dir,
            root,
        }
    }
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        if let Ok(scopes) = self.root.scopes() {
            for run in scopes {
                if let Ok(Some(scope)) = self.root.open_scope(&run) {
                    let _ = scope.thaw();
                    let _ = scope.kill(Instant::now() + Duration::from_secs(3));
                    let _ = scope.remove();
                }
            }
        }
        if fs::remove_dir(&self.root_path).is_err() {
            force_cleanup_cgroup_tree(&self.root_path);
        }
        let _ = fs::remove_dir_all(&self.state_dir);
    }
}

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    pred()
}

fn ensure_delegated_and_run(test_name: &str, f: impl FnOnce(&TestEnv)) {
    if handle_helper_if_set() {
        return;
    }
    if let Some(parent) = delegated_parent() {
        let env = TestEnv::new(&parent, test_name);
        f(&env);
        return;
    }
    if std::env::var_os(IN_SCOPE_ENV).is_some() {
        panic!(
            "cgroup2 delegation unavailable even inside user scope (self={:?}); tests must not skip",
            self_cgroup_rel()
        );
    }

    let exe = std::env::current_exe().expect("current_exe");
    let mut cmd = Command::new("systemd-run");
    cmd.args([
        "--user",
        "--scope",
        "--quiet",
        &format!("--setenv={IN_SCOPE_ENV}=1"),
    ]);
    if let Ok(disable) = std::env::var("AF_TEST_DISABLE") {
        cmd.arg(format!("--setenv=AF_TEST_DISABLE={disable}"));
    }
    cmd.arg("--")
        .arg(&exe)
        .args(["--exact", test_name, "--nocapture"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().unwrap_or_else(|e| {
        panic!(
            "caller not in delegated cgroup ({:?}) and systemd-run --user failed: {e}",
            self_cgroup_rel()
        )
    });
    let mut out_pipe = child.stdout.take().expect("piped stdout");
    let mut err_pipe = child.stderr.take().expect("piped stderr");
    let (out_tx, out_rx) = mpsc::channel();
    let (err_tx, err_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out_pipe.read_to_end(&mut buf);
        let _ = out_tx.send(buf);
    });
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = err_pipe.read_to_end(&mut buf);
        let _ = err_tx.send(buf);
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(st) = child.try_wait().expect("try_wait systemd-run") {
            break st;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let out_b = out_rx
                .recv_timeout(Duration::from_secs(2))
                .unwrap_or_default();
            let err_b = err_rx
                .recv_timeout(Duration::from_secs(2))
                .unwrap_or_default();
            panic!(
                "systemd-run of {test_name} timed out after 30s:\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&out_b),
                String::from_utf8_lossy(&err_b)
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let out_b = out_rx
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_default();
    let err_b = err_rx
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_default();
    let stdout = String::from_utf8_lossy(&out_b);
    let stderr = String::from_utf8_lossy(&err_b);
    assert!(
        status.success() && stdout.contains("1 passed"),
        "delegated run of {test_name} did not pass (status={:?}):\nstdout:\n{stdout}\nstderr:\n{stderr}",
        status.code()
    );
}

fn self_helper_cmd(test_name: &str, mode: &str, dir: &Path) -> Command {
    let exe = std::env::current_exe().expect("current_exe");
    let mut cmd = Command::new(exe);
    cmd.args(["--exact", test_name, "--nocapture"])
        .env(HELPER_MODE_ENV, mode)
        .env(HELPER_DIR_ENV, dir);
    cmd
}

fn handle_helper_if_set() -> bool {
    let Ok(mode) = std::env::var(HELPER_MODE_ENV) else {
        return false;
    };
    let dir = PathBuf::from(std::env::var_os(HELPER_DIR_ENV).expect("HELPER_DIR"));
    match mode.as_str() {
        "sleep_and_mark" => {
            fs::write(dir.join("started"), format!("{}\n", std::process::id())).unwrap();
            std::thread::sleep(Duration::from_secs(2));
            fs::write(dir.join("finished"), "ok\n").unwrap();
            std::process::exit(0);
        }
        "print_self_cgroup" => {
            let cg = fs::read_to_string("/proc/self/cgroup").unwrap();
            print!("{cg}");
            std::process::exit(0);
        }
        "touch_marker" => {
            fs::write(dir.join("executed"), "yes\n").unwrap();
            std::process::exit(0);
        }
        "sleep_forever" => {
            let pid = std::process::id();
            let st = supervise::start_time_of(pid).unwrap_or(0);
            fs::write(dir.join("child.id"), format!("{pid} {st}\n")).unwrap();
            loop {
                std::thread::sleep(Duration::from_secs(60));
            }
        }
        "spawn_setsid_grandchild_and_exit" => {
            let mut gc = Command::new("sleep");
            gc.arg("60")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            unsafe {
                gc.pre_exec(|| {
                    if libc::setsid() == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            let child = gc.spawn().expect("spawn grandchild");
            let gpid = child.id();
            let gst = supervise::start_time_of(gpid).unwrap_or(0);
            fs::write(dir.join("grandchild.id"), format!("{gpid} {gst}\n")).unwrap();
            std::process::exit(0);
        }
        "supervisor_host" => {
            let state_dir = PathBuf::from(std::env::var_os(HELPER_ROOT_ENV).expect("HELPER_ROOT"));
            let run = std::env::var(HELPER_RUN_ENV).expect("HELPER_RUN");
            let leaf_name = std::env::var(HELPER_LEAF_ENV).expect("HELPER_LEAF");
            let child_mode = std::env::var(HELPER_EXTRA_ENV).expect("HELPER_EXTRA");
            let stdio = match std::env::var(HELPER_STDIO_ENV).as_deref() {
                Ok("inherit") => StdioMode::Inherit,
                _ => StdioMode::Pipe,
            };
            let root = Root::from_template(&state_dir).unwrap().expect("root");
            let scope = root.scope(&run).unwrap();
            let leaf = scope.leaf(&leaf_name).unwrap();
            let cmd = self_helper_cmd("child_survives_exec", &child_mode, &dir);
            let opts = LeafAdmission {
                leaf: &leaf,
                stdio,
                confine: false,
                join_timeout: Duration::from_secs(5),
            };
            let outcome = supervise::run_admitted_in_leaf(
                cmd,
                Limits {
                    timeout: Duration::from_secs(30),
                    grace: Duration::from_secs(2),
                    output_limit: 16 * 1024,
                },
                opts,
                &mut |id| {
                    fs::write(
                        dir.join("admitted.id"),
                        format!("{} {}\n", id.pid, id.start_time),
                    )
                },
            )
            .expect("run_admitted_in_leaf");
            std::process::exit(outcome.exit_code.unwrap_or(0));
        }
        "parent_spawns_supervisor" => {
            let state_dir = PathBuf::from(std::env::var_os(HELPER_ROOT_ENV).expect("HELPER_ROOT"));
            let run = std::env::var(HELPER_RUN_ENV).expect("HELPER_RUN");
            let leaf_name = std::env::var(HELPER_LEAF_ENV).expect("HELPER_LEAF");
            let mut sup = self_helper_cmd("parent_death_ends_leaf", "supervisor_host", &dir);
            sup.env(HELPER_ROOT_ENV, &state_dir)
                .env(HELPER_RUN_ENV, &run)
                .env(HELPER_LEAF_ENV, &leaf_name)
                .env(HELPER_EXTRA_ENV, "sleep_forever")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let mut sup_child = sup.spawn().expect("spawn supervisor");
            fs::write(dir.join("supervisor.pid"), format!("{}\n", sup_child.id())).unwrap();
            let _ = sup_child.wait();
            std::process::exit(0);
        }
        "try_migrate_and_write" => {
            let wt = PathBuf::from(std::env::var_os(HELPER_EXTRA_ENV).expect("wt"));
            let target_procs =
                PathBuf::from(std::env::var_os(HELPER_OTHER_LEAF_ENV).expect("target_procs"));
            // 1. Writing inside worktree MUST succeed.
            fs::write(wt.join("work.txt"), "worker-wrote-ok\n").expect("write worktree");
            // 2. Writing "0" to another cgroup's cgroup.procs MUST fail with EACCES.
            let res = fs::OpenOptions::new()
                .write(true)
                .open(&target_procs)
                .and_then(|mut f| f.write_all(b"0"));
            let self_err = res.err().and_then(|e| e.raw_os_error()).unwrap_or(0);
            let self_cg = self_cgroup_rel().unwrap_or_default();
            // 3. Grandchild must also get EACCES.
            let mut gc = self_helper_cmd("worker_cannot_migrate", "grandchild_try_migrate", &dir);
            gc.env(HELPER_OTHER_LEAF_ENV, &target_procs);
            let gc_out = gc.output().expect("grandchild output");
            let gc_stdout = String::from_utf8_lossy(&gc_out.stdout);
            let gc_text = gc_stdout
                .lines()
                .find_map(|l| l.strip_prefix("GC_RES="))
                .unwrap_or("")
                .to_owned();
            println!("SELF_ERR={self_err}");
            println!("SELF_CG={self_cg}");
            println!("GC={gc_text}");
            std::process::exit(0);
        }
        "grandchild_try_migrate" => {
            let target_procs =
                PathBuf::from(std::env::var_os(HELPER_OTHER_LEAF_ENV).expect("target_procs"));
            let res = fs::OpenOptions::new()
                .write(true)
                .open(&target_procs)
                .and_then(|mut f| f.write_all(b"0"));
            let err = res.err().and_then(|e| e.raw_os_error()).unwrap_or(0);
            let cg = self_cgroup_rel().unwrap_or_default();
            println!("GC_RES={err}|{cg}");
            std::process::exit(0);
        }
        "alias_mount_runner" => {
            // Runs inside `sudo -n unshare -m` with root privileges.
            let alias_mount = dir.join("alias-cgroup2");
            let wt = dir.join("worktree");
            fs::create_dir_all(&alias_mount).unwrap();
            fs::create_dir_all(&wt).unwrap();
            let status = Command::new("mount")
                .args(["-t", "cgroup2", "none"])
                .arg(&alias_mount)
                .status()
                .expect("mount alias cgroup2");
            assert!(status.success(), "mount -t cgroup2 failed");

            let run_result = std::panic::catch_unwind(|| {
                let mountinfo = fs::read_to_string("/proc/self/mountinfo").unwrap();
                assert!(
                    mountinfo.contains(&alias_mount.to_string_lossy().to_string()),
                    "alias mount must appear in /proc/self/mountinfo"
                );
                let base = PathBuf::from("/sys/fs/cgroup");
                let env = TestEnv::new(&base, "alias");
                let scope = env.root.scope("alias-run").unwrap();
                let leaf_a = scope.leaf("leaf-a").unwrap();
                let leaf_b = scope.leaf("leaf-b").unwrap();

                let rel_b = env
                    .root
                    .path()
                    .strip_prefix(&base)
                    .unwrap()
                    .join("run-alias-run")
                    .join("leaf-b")
                    .join("cgroup.procs");
                let primary_procs = base.join(&rel_b);
                let alias_procs = alias_mount.join(&rel_b);
                assert!(primary_procs.exists(), "primary_procs missing");
                assert!(alias_procs.exists(), "alias_procs missing");

                let mut cmd = self_helper_cmd(
                    "worker_cannot_migrate_via_alias_mount",
                    "try_alias_migrate",
                    &dir,
                );
                cmd.env(HELPER_EXTRA_ENV, &wt)
                    .env(HELPER_LEAF_ENV, &primary_procs)
                    .env(HELPER_OTHER_LEAF_ENV, &alias_procs);
                let outcome = supervise::run_admitted_in_leaf(
                    cmd,
                    default_limits(),
                    LeafAdmission {
                        leaf: &leaf_a,
                        stdio: StdioMode::Pipe,
                        confine: true,
                        join_timeout: Duration::from_secs(5),
                    },
                    &mut |_| Ok(()),
                )
                .expect("run_admitted_in_leaf");
                assert_eq!(
                    outcome.exit_code,
                    Some(0),
                    "stderr={}",
                    String::from_utf8_lossy(&outcome.stderr)
                );
                let out = String::from_utf8_lossy(&outcome.stdout);
                assert!(
                    out.contains(&format!("PRIMARY_ERR={}", libc::EACCES)),
                    "primary cgroup2 write must fail with EACCES: {out}"
                );
                assert!(
                    out.contains(&format!("ALIAS_ERR={}", libc::EACCES)),
                    "alias cgroup2 write must fail with EACCES: {out}"
                );
                assert_eq!(fs::read_to_string(wt.join("work.txt")).unwrap(), "ok\n");
                let _ = leaf_b.remove();
                let _ = scope.remove();
            });
            let _ = Command::new("umount").arg(&alias_mount).status();
            let _ = fs::remove_dir(&alias_mount);
            match run_result {
                Ok(()) => std::process::exit(0),
                Err(_) => std::process::exit(1),
            }
        }
        "try_alias_migrate" => {
            let wt = PathBuf::from(std::env::var_os(HELPER_EXTRA_ENV).expect("wt"));
            let primary = PathBuf::from(std::env::var_os(HELPER_LEAF_ENV).expect("primary"));
            let alias = PathBuf::from(std::env::var_os(HELPER_OTHER_LEAF_ENV).expect("alias"));
            fs::write(wt.join("work.txt"), "ok\n").expect("write worktree");
            let p_err = fs::OpenOptions::new()
                .write(true)
                .open(&primary)
                .and_then(|mut f| f.write_all(b"0"))
                .err()
                .and_then(|e| e.raw_os_error())
                .unwrap_or(0);
            let a_err = fs::OpenOptions::new()
                .write(true)
                .open(&alias)
                .and_then(|mut f| f.write_all(b"0"))
                .err()
                .and_then(|e| e.raw_os_error())
                .unwrap_or(0);
            println!("PRIMARY_ERR={p_err}");
            println!("ALIAS_ERR={a_err}");
            std::process::exit(0);
        }
        "spawn_moved_outside_and_exit" => {
            let outside_procs =
                PathBuf::from(std::env::var_os(HELPER_OTHER_LEAF_ENV).expect("outside_procs"));
            let mut sub = Command::new("sleep");
            sub.arg("60")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let procs_clone = outside_procs.clone();
            unsafe {
                sub.pre_exec(move || {
                    if libc::setsid() == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    let mut f = fs::OpenOptions::new().write(true).open(&procs_clone)?;
                    f.write_all(b"0")?;
                    Ok(())
                });
            }
            let child = sub.spawn().expect("spawn outside child");
            let pid = child.id();
            let st = supervise::start_time_of(pid).unwrap_or(0);
            fs::write(dir.join("outside.id"), format!("{pid} {st}\n")).unwrap();
            std::process::exit(0);
        }
        "tty_echo_child" => {
            let is_tty = unsafe { libc::isatty(0) };
            let mut line = String::new();
            std::io::stdin().read_line(&mut line).expect("read_line");
            println!(
                "ISATTY={is_tty} ECHO={}",
                line.trim_end_matches(['\r', '\n'])
            );
            std::io::stdout().flush().unwrap();
            std::process::exit(0);
        }
        other => panic!("unknown helper mode: {other}"),
    }
}

fn read_pid_start(path: &Path) -> Option<(u32, u64)> {
    let text = fs::read_to_string(path).ok()?;
    let mut parts = text.split_whitespace();
    let pid = parts.next()?.parse().ok()?;
    let st = parts.next()?.parse().ok()?;
    Some((pid, st))
}

#[test]
fn child_survives_exec() {
    ensure_delegated_and_run("child_survives_exec", |env| {
        let scope = env.root.scope("survive").unwrap();
        let leaf = scope.leaf("worker-1").unwrap();
        let dir = env.state_dir.join("work");
        fs::create_dir_all(&dir).unwrap();

        let observed_alive_after_1s = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&observed_alive_after_1s);
        let leaf_obs = leaf.try_clone().unwrap();

        let cmd = self_helper_cmd("child_survives_exec", "sleep_and_mark", &dir);
        let outcome = supervise::run_admitted_in_leaf(
            cmd,
            default_limits(),
            LeafAdmission {
                leaf: &leaf,
                stdio: StdioMode::Pipe,
                confine: false,
                join_timeout: Duration::from_secs(5),
            },
            &mut move |id| {
                let f = Arc::clone(&flag);
                let l = leaf_obs.try_clone()?;
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(1));
                    if still_running(id.pid, id.start_time)
                        && l.members().is_ok_and(|m| m.contains(&id.pid))
                    {
                        f.store(true, Ordering::SeqCst);
                    }
                });
                Ok(())
            },
        )
        .expect("run_admitted_in_leaf");

        assert_eq!(
            outcome.exit_code,
            Some(0),
            "child must complete normally: {outcome:?}"
        );
        assert!(
            observed_alive_after_1s.load(Ordering::SeqCst),
            "admitted child must still be alive 1s after exec (main-thread fork)"
        );
        assert!(
            dir.join("finished").exists(),
            "child must have completed 2s sleep"
        );
    });
}

#[test]
fn child_is_in_leaf_before_exec() {
    ensure_delegated_and_run("child_is_in_leaf_before_exec", |env| {
        let scope = env.root.scope("inleaf").unwrap();
        let leaf = scope.leaf("worker-1").unwrap();
        let dir = env.state_dir.join("work");
        fs::create_dir_all(&dir).unwrap();

        let cmd = self_helper_cmd("child_is_in_leaf_before_exec", "print_self_cgroup", &dir);
        let outcome = supervise::run_admitted_in_leaf(
            cmd,
            default_limits(),
            LeafAdmission {
                leaf: &leaf,
                stdio: StdioMode::Pipe,
                confine: false,
                join_timeout: Duration::from_secs(5),
            },
            &mut |_| Ok(()),
        )
        .expect("run_admitted_in_leaf");

        assert_eq!(outcome.exit_code, Some(0));
        let stdout = String::from_utf8_lossy(&outcome.stdout);
        let cg_line = stdout
            .split('\n')
            .find_map(|l| l.strip_prefix("0::"))
            .expect("0:: entry in /proc/self/cgroup");
        assert!(
            cg_line.ends_with("/run-inleaf/worker-1"),
            "child must already be in leaf before exec, got {cg_line:?}"
        );
    });
}

#[test]
fn join_seen_while_frozen() {
    ensure_delegated_and_run("join_seen_while_frozen", |env| {
        let scope = env.root.scope("frozen-join").unwrap();
        let leaf = scope.leaf("worker-1").unwrap();
        let dir = env.state_dir.join("work");
        fs::create_dir_all(&dir).unwrap();

        scope.freeze_nowait().expect("freeze_nowait");
        assert!(
            scope
                .wait_frozen(Instant::now() + Duration::from_secs(3))
                .expect("wait_frozen")
        );

        let mut seen_while_frozen = false;
        let cmd = self_helper_cmd("join_seen_while_frozen", "touch_marker", &dir);
        let outcome = supervise::run_admitted_in_leaf(
            cmd,
            default_limits(),
            LeafAdmission {
                leaf: &leaf,
                stdio: StdioMode::Pipe,
                confine: false,
                join_timeout: Duration::from_secs(5),
            },
            &mut |id| {
                assert!(
                    scope.frozen()?,
                    "scope must still be frozen during admission"
                );
                assert!(
                    leaf.members()?.contains(&id.pid),
                    "parent must observe child pid in leaf.members() while frozen"
                );
                assert!(
                    !dir.join("executed").exists(),
                    "frozen child must not have exec'd yet"
                );
                seen_while_frozen = true;
                scope.thaw()?;
                Ok(())
            },
        )
        .expect("run_admitted_in_leaf");

        assert!(
            seen_while_frozen,
            "admit callback must have observed frozen join"
        );
        assert_eq!(outcome.exit_code, Some(0));
        assert!(dir.join("executed").exists());
    });
}

#[test]
fn no_exec_without_admit() {
    ensure_delegated_and_run("no_exec_without_admit", |env| {
        let scope = env.root.scope("no-admit").unwrap();
        let leaf = scope.leaf("worker-1").unwrap();
        let dir = env.state_dir.join("work");
        fs::create_dir_all(&dir).unwrap();

        let cmd = self_helper_cmd("no_exec_without_admit", "touch_marker", &dir);
        let res = supervise::run_admitted_in_leaf(
            cmd,
            default_limits(),
            LeafAdmission {
                leaf: &leaf,
                stdio: StdioMode::Pipe,
                confine: false,
                join_timeout: Duration::from_secs(5),
            },
            &mut |_id| {
                // Kill the leaf without sending admission byte and refuse admission.
                let _ = leaf.kill(Instant::now() + Duration::from_secs(3));
                Err(std::io::Error::other("admission refused"))
            },
        );
        assert!(res.is_err(), "refused admission must return Err");
        std::thread::sleep(Duration::from_millis(100));
        assert!(
            !dir.join("executed").exists(),
            "child command must NEVER execute without admission byte"
        );
        let _ = leaf.remove();
        let _ = scope.remove();
    });
}

#[test]
fn supervisor_sigkill_kills_child() {
    ensure_delegated_and_run("supervisor_sigkill_kills_child", |env| {
        let scope = env.root.scope("sup-kill").unwrap();
        let leaf = scope.leaf("worker-1").unwrap();
        let dir = env.state_dir.join("work");
        fs::create_dir_all(&dir).unwrap();

        let mut sup_cmd =
            self_helper_cmd("supervisor_sigkill_kills_child", "supervisor_host", &dir);
        sup_cmd
            .env(HELPER_ROOT_ENV, &env.state_dir)
            .env(HELPER_RUN_ENV, "sup-kill")
            .env(HELPER_LEAF_ENV, "worker-1")
            .env(HELPER_EXTRA_ENV, "sleep_forever")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut sup = ChildGuard::new(sup_cmd.spawn().expect("spawn supervisor"));

        assert!(
            wait_until(Duration::from_secs(5), || dir.join("child.id").exists()),
            "child did not start"
        );
        let (child_pid, child_st) = read_pid_start(&dir.join("child.id")).expect("child.id");
        assert!(still_running(child_pid, child_st));
        assert!(leaf.members().unwrap().contains(&child_pid));

        // SIGKILL the supervisor directly.
        unsafe {
            libc::kill(libc::pid_t::try_from(sup.id()).unwrap(), libc::SIGKILL);
        }
        let _ = sup.wait_timeout(Duration::from_secs(3));

        assert!(
            wait_until(Duration::from_secs(1), || !still_running(
                child_pid, child_st
            )),
            "direct child must die within 1s of supervisor SIGKILL (PR_SET_PDEATHSIG)"
        );
    });
}

#[test]
fn supervisor_exit_empties_leaf() {
    ensure_delegated_and_run("supervisor_exit_empties_leaf", |env| {
        let scope = env.root.scope("exit-empty").unwrap();
        let leaf = scope.leaf("worker-1").unwrap();
        let dir = env.state_dir.join("work");
        fs::create_dir_all(&dir).unwrap();

        let cmd = self_helper_cmd(
            "supervisor_exit_empties_leaf",
            "spawn_setsid_grandchild_and_exit",
            &dir,
        );
        let outcome = supervise::run_admitted_in_leaf(
            cmd,
            default_limits(),
            LeafAdmission {
                leaf: &leaf,
                stdio: StdioMode::Pipe,
                confine: false,
                join_timeout: Duration::from_secs(5),
            },
            &mut |_| Ok(()),
        )
        .expect("run_admitted_in_leaf");

        assert_eq!(outcome.exit_code, Some(0));
        let (gpid, gst) = read_pid_start(&dir.join("grandchild.id")).expect("grandchild.id");
        assert!(
            !still_running(gpid, gst),
            "setsid grandchild must be killed on supervisor exit"
        );
        assert!(
            !scope.populated().expect("populated"),
            "scope must be empty after supervisor exit"
        );
        assert!(
            scope.open_leaf("worker-1").expect("open_leaf").is_none(),
            "leaf directory must be removed after supervisor exit"
        );
    });
}

#[test]
fn parent_death_ends_leaf() {
    ensure_delegated_and_run("parent_death_ends_leaf", |env| {
        let scope = env.root.scope("parent-death").unwrap();
        let _leaf = scope.leaf("worker-1").unwrap();
        let dir = env.state_dir.join("work");
        fs::create_dir_all(&dir).unwrap();

        let mut parent_cmd =
            self_helper_cmd("parent_death_ends_leaf", "parent_spawns_supervisor", &dir);
        parent_cmd
            .env(HELPER_ROOT_ENV, &env.state_dir)
            .env(HELPER_RUN_ENV, "parent-death")
            .env(HELPER_LEAF_ENV, "worker-1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut parent = ChildGuard::new(parent_cmd.spawn().expect("spawn intermediate parent"));

        assert!(
            wait_until(Duration::from_secs(5), || dir.join("child.id").exists()),
            "child did not start under intermediate parent -> supervisor"
        );
        let (child_pid, child_st) = read_pid_start(&dir.join("child.id")).expect("child.id");
        assert!(still_running(child_pid, child_st));

        // SIGKILL the supervisor's parent!
        unsafe {
            libc::kill(libc::pid_t::try_from(parent.id()).unwrap(), libc::SIGKILL);
        }
        let _ = parent.wait_timeout(Duration::from_secs(3));

        assert!(
            wait_until(Duration::from_secs(2), || {
                scope.open_leaf("worker-1").is_ok_and(|l| l.is_none())
                    && !scope.populated().unwrap_or(true)
            }),
            "leaf must be emptied and removed within 2s of supervisor parent SIGKILL"
        );
        assert!(!still_running(child_pid, child_st));
    });
}

#[test]
fn worker_cannot_migrate() {
    ensure_delegated_and_run("worker_cannot_migrate", |env| {
        let scope = env.root.scope("migrate").unwrap();
        let leaf_a = scope.leaf("worker-1").unwrap();
        let leaf_b = scope.leaf("worker-2").unwrap();
        let dir = env.state_dir.join("work");
        let wt = env.state_dir.join("worktree");
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(&wt).unwrap();

        let target_procs = env
            .root
            .path()
            .join("run-migrate")
            .join("worker-2")
            .join("cgroup.procs");
        assert!(target_procs.exists());

        let mut cmd = self_helper_cmd("worker_cannot_migrate", "try_migrate_and_write", &dir);
        cmd.env(HELPER_EXTRA_ENV, &wt)
            .env(HELPER_OTHER_LEAF_ENV, &target_procs);
        let outcome = supervise::run_admitted_in_leaf(
            cmd,
            default_limits(),
            LeafAdmission {
                leaf: &leaf_a,
                stdio: StdioMode::Pipe,
                confine: true,
                join_timeout: Duration::from_secs(5),
            },
            &mut |_| Ok(()),
        )
        .expect("run_admitted_in_leaf");

        assert_eq!(
            outcome.exit_code,
            Some(0),
            "stderr={}",
            String::from_utf8_lossy(&outcome.stderr)
        );
        let stdout = String::from_utf8_lossy(&outcome.stdout);
        assert!(
            stdout.contains(&format!("SELF_ERR={}", libc::EACCES)),
            "confined child writing to another leaf's cgroup.procs must get EACCES: {stdout}"
        );
        assert!(
            stdout.contains("/run-migrate/worker-1"),
            "confined child must stay in worker-1: {stdout}"
        );
        let gc_line = stdout
            .lines()
            .find_map(|l| l.strip_prefix("GC="))
            .expect("GC= line");
        assert!(
            gc_line.starts_with(&format!("{}|", libc::EACCES))
                && gc_line.ends_with("/run-migrate/worker-1"),
            "grandchild must also get EACCES and stay in worker-1: {gc_line:?}"
        );
        assert_eq!(
            fs::read_to_string(wt.join("work.txt")).unwrap(),
            "worker-wrote-ok\n"
        );
        let _ = leaf_b.remove();
    });
}

#[test]
fn worker_cannot_migrate_via_alias_mount() {
    if handle_helper_if_set() {
        return;
    }
    let dir = std::env::temp_dir().join(format!(
        "afdesk-k2-alias-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let exe = std::env::current_exe().expect("current_exe");
    let mut cmd = if unsafe { libc::geteuid() } == 0 {
        let mut c = Command::new("unshare");
        c.args(["-m", "--"]);
        c
    } else {
        let mut c = Command::new("sudo");
        c.args(["-n", "unshare", "-m", "--"]);
        c
    };
    cmd.arg(&exe)
        .args([
            "--exact",
            "worker_cannot_migrate_via_alias_mount",
            "--nocapture",
        ])
        .env(HELPER_MODE_ENV, "alias_mount_runner")
        .env(HELPER_DIR_ENV, &dir);
    if let Ok(disable) = std::env::var("AF_TEST_DISABLE") {
        cmd.env("AF_TEST_DISABLE", disable);
    }
    let out = cmd
        .output()
        .expect("spawn alias_mount_runner via unshare -m");
    let _ = fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "alias mount test failed (status={:?}):\nstdout:\n{}\nstderr:\n{}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn kill_does_not_touch_outside_leaf() {
    ensure_delegated_and_run("kill_does_not_touch_outside_leaf", |env| {
        let scope = env.root.scope("no-touch-out").unwrap();
        let leaf = scope.leaf("worker-1").unwrap();
        let outside_scope = env.root.scope("outside-run").unwrap();
        let outside_leaf = outside_scope.leaf("bystander").unwrap();
        let dir = env.state_dir.join("work");
        fs::create_dir_all(&dir).unwrap();

        // 1. Sibling bystander sharing the supervisor's process group (outside the leaf).
        let pg_bystander = ChildGuard::new(
            Command::new("sleep")
                .arg("60")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn pg bystander"),
        );
        let b_pid = pg_bystander.id();
        let b_st = supervise::start_time_of(b_pid).expect("bystander start_time");

        // 2. Child (unconfined) spawns a setsid descendant moved to outside_leaf, then exits.
        let outside_procs = env
            .root
            .path()
            .join("run-outside-run")
            .join("bystander")
            .join("cgroup.procs");
        let mut cmd = self_helper_cmd(
            "kill_does_not_touch_outside_leaf",
            "spawn_moved_outside_and_exit",
            &dir,
        );
        cmd.env(HELPER_OTHER_LEAF_ENV, &outside_procs);

        let outcome = supervise::run_admitted_in_leaf(
            cmd,
            default_limits(),
            LeafAdmission {
                leaf: &leaf,
                stdio: StdioMode::Inherit,
                confine: false,
                join_timeout: Duration::from_secs(5),
            },
            &mut |_| Ok(()),
        )
        .expect("run_admitted_in_leaf");
        assert_eq!(outcome.exit_code, Some(0));

        let (moved_pid, moved_st) = read_pid_start(&dir.join("outside.id")).expect("outside.id");
        assert!(
            still_running(moved_pid, moved_st),
            "process moved outside the leaf must NOT be killed by Grade A leaf cleanup"
        );
        assert!(
            still_running(b_pid, b_st),
            "outside process sharing supervisor process group must NOT be killed"
        );

        // Teardown outside test processes cleanly.
        let _ = outside_leaf.kill(Instant::now() + Duration::from_secs(3));
        let _ = outside_scope.remove();
        drop(pg_bystander);
    });
}

fn open_pty() -> (OwnedFd, PathBuf) {
    unsafe {
        let master = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC);
        assert!(master >= 0, "posix_openpt failed");
        assert_eq!(libc::grantpt(master), 0, "grantpt failed");
        assert_eq!(libc::unlockpt(master), 0, "unlockpt failed");
        let name_ptr = libc::ptsname(master);
        assert!(!name_ptr.is_null(), "ptsname failed");
        let slave_path = PathBuf::from(CStr::from_ptr(name_ptr).to_string_lossy().into_owned());
        (OwnedFd::from_raw_fd(master), slave_path)
    }
}

#[test]
fn tty_roundtrip() {
    ensure_delegated_and_run("tty_roundtrip", |env| {
        let scope = env.root.scope("tty").unwrap();
        let _leaf = scope.leaf("worker-1").unwrap();
        let dir = env.state_dir.join("work");
        fs::create_dir_all(&dir).unwrap();

        let (master_fd, slave_path) = open_pty();
        let slave_path_c = std::ffi::CString::new(slave_path.to_string_lossy().as_bytes()).unwrap();

        let mut sup_cmd = self_helper_cmd("tty_roundtrip", "supervisor_host", &dir);
        sup_cmd
            .env(HELPER_ROOT_ENV, &env.state_dir)
            .env(HELPER_RUN_ENV, "tty")
            .env(HELPER_LEAF_ENV, "worker-1")
            .env(HELPER_EXTRA_ENV, "tty_echo_child")
            .env(HELPER_STDIO_ENV, "inherit");
        unsafe {
            sup_cmd.pre_exec(move || {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                let sfd = libc::open(slave_path_c.as_ptr(), libc::O_RDWR);
                if sfd < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                let _ = libc::ioctl(sfd, libc::TIOCSCTTY as _, 0);
                for target in [0, 1, 2] {
                    if libc::dup2(sfd, target) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                if sfd > 2 {
                    libc::close(sfd);
                }
                Ok(())
            });
        }
        let mut sup = ChildGuard::new(sup_cmd.spawn().expect("spawn tty supervisor"));

        let mut master_write = File::from(master_fd.try_clone().unwrap());
        let mut master_read = File::from(master_fd);
        // Set nonblocking on master_read via reader thread with channel timeout.
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let mut acc = String::new();
            loop {
                match master_read.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        acc.push_str(&String::from_utf8_lossy(&buf[..n]));
                        if acc.contains("ECHO=hello-k2-tty") {
                            break;
                        }
                    }
                }
            }
            let _ = tx.send(acc);
        });

        assert!(
            wait_until(Duration::from_secs(5), || dir.join("admitted.id").exists()),
            "tty child was not admitted"
        );
        master_write
            .write_all(b"hello-k2-tty\n")
            .expect("write to pty master");
        master_write.flush().unwrap();

        let status = sup
            .wait_timeout(Duration::from_secs(5))
            .expect("wait tty supervisor")
            .expect("tty supervisor timed out");
        assert!(status.success(), "tty supervisor exited with {status:?}");
        drop(master_write);
        let transcript = rx.recv_timeout(Duration::from_secs(3)).unwrap_or_default();
        assert!(
            transcript.contains("ISATTY=1") && transcript.contains("ECHO=hello-k2-tty"),
            "expected ISATTY=1 and ECHO=hello-k2-tty over PTY, got {transcript:?}"
        );
    });
}
