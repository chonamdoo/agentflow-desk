#![cfg(target_os = "linux")]

use std::fs;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use af_sandbox::cgroup::{self, Leaf, Root, Scope};

const IN_SCOPE_ENV: &str = "AF_CGROUP_IN_USER_SCOPE";
const HELPER_MODE_ENV: &str = "AF_CGROUP_TEST_HELPER";
const HELPER_DIR_ENV: &str = "AF_CGROUP_HELPER_DIR";
const HELPER_RUN_ENV: &str = "AF_CGROUP_HELPER_RUN";
const HELPER_LEAF_ENV: &str = "AF_CGROUP_HELPER_LEAF";
const HELPER_ROOT_ENV: &str = "AF_CGROUP_HELPER_ROOT";

static SEQ: AtomicU64 = AtomicU64::new(0);

/// Ensures spawned child processes are killed and reaped even if an assertion
/// panics before explicit wait().
struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self(Some(child))
    }

    fn id(&self) -> u32 {
        self.0.as_ref().expect("child already waited").id()
    }

    fn wait_bounded(&mut self) -> std::io::Result<std::process::ExitStatus> {
        match self.wait_timeout(Duration::from_secs(5))? {
            Some(status) => Ok(status),
            None => {
                if let Some(mut child) = self.0.take() {
                    let _ = child.kill();
                }
                Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "child did not exit within 5s timeout",
                ))
            }
        }
    }

    fn wait_timeout(
        &mut self,
        timeout: Duration,
    ) -> std::io::Result<Option<std::process::ExitStatus>> {
        let child = self.0.as_mut().expect("child already waited");
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = child.try_wait()? {
                self.0 = None;
                return Ok(Some(status));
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

struct TestEnv {
    root_path: PathBuf,
    state_dir: PathBuf,
    root: Root,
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
    for sub in &subdirs {
        force_cleanup_cgroup_tree(sub);
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        let events = fs::read_to_string(dir.join("cgroup.events")).unwrap_or_default();
        if !events.contains("populated 1") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = fs::remove_dir(dir);
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        if let Ok(scopes) = self.root.scopes() {
            for run in scopes {
                if let Ok(Some(scope)) = self.root.open_scope(&run) {
                    let _ = scope.thaw();
                    let _ = scope.kill(Instant::now() + Duration::from_secs(5));
                    let _ = scope.remove();
                }
            }
        }
        // Independent fallback teardown in case the SUT failed mid-test.
        if self.root_path.exists() {
            force_cleanup_cgroup_tree(&self.root_path);
        }
        let _ = fs::remove_dir_all(&self.state_dir);
    }
}

fn cgroup2_mount_point() -> Option<PathBuf> {
    let mountinfo = fs::read_to_string("/proc/self/mountinfo").ok()?;
    for line in mountinfo.lines() {
        let Some((left, right)) = line.split_once(" - ") else {
            continue;
        };
        let mut rparts = right.split_whitespace();
        if rparts.next() != Some("cgroup2") {
            continue;
        }
        let lparts: Vec<&str> = left.split_whitespace().collect();
        if lparts.len() >= 5 && lparts[3] == "/" {
            return Some(PathBuf::from(lparts[4]));
        }
    }
    None
}

fn self_cgroup_rel() -> Option<String> {
    let text = fs::read_to_string("/proc/self/cgroup").ok()?;
    text.lines()
        .find_map(|line| line.strip_prefix("0::"))
        .map(|s| s.trim_end_matches(['\r', '\n']).to_owned())
}

fn is_writable_dir(path: &Path) -> bool {
    let probe = path.join(format!(
        ".k1-probe-{}-{}",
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
        panic!(
            "AF_CGROUP_TEST_ROOT={} is not a writable directory",
            p.display()
        );
    }
    let mount = cgroup2_mount_point()?;
    let rel = self_cgroup_rel()?;
    let uid = unsafe { libc::geteuid() };
    let afdesk_dev = mount.join("afdesk-dev");
    if (uid == 0 || rel == "/afdesk-dev" || rel.starts_with("/afdesk-dev/"))
        && afdesk_dev.is_dir()
        && is_writable_dir(&afdesk_dev)
    {
        return Some(afdesk_dev);
    }
    let rel_trimmed = rel.trim_start_matches('/');
    let self_dir = if rel_trimmed.is_empty() {
        mount.clone()
    } else {
        mount.join(rel_trimmed)
    };
    if let Some(parent) = self_dir.parent()
        && rel.contains(".service/")
        && is_writable_dir(parent)
    {
        return Some(parent.to_path_buf());
    }
    if uid == 0 && is_writable_dir(&mount) {
        return Some(mount);
    }
    None
}

fn ensure_delegated_and_run(test_name: &str, f: impl FnOnce(&TestEnv)) {
    if handle_helper_if_set() {
        return;
    }
    if let Some(parent) = delegated_parent() {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let root_path = parent.join(format!("afdesk-k1-test-{pid}-{seq}"));
        let state_dir = std::env::temp_dir().join(format!("afdesk-k1-state-{pid}-{seq}"));
        fs::create_dir_all(&state_dir).expect("create temp state dir");
        let root = Root::init(&state_dir, Some(&root_path)).unwrap_or_else(|e| {
            panic!(
                "Root::init failed at {} (cgroup2 unavailable or missing Grade A capabilities): {e}",
                root_path.display()
            )
        });
        let env = TestEnv {
            root_path,
            state_dir,
            root,
        };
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
    let mut child = Command::new("systemd-run")
        .args([
            "--user",
            "--scope",
            "--quiet",
            &format!("--setenv={IN_SCOPE_ENV}=1"),
            "--",
        ])
        .arg(&exe)
        .args(["--exact", test_name, "--nocapture"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| {
            panic!(
                "caller is not root or inside a delegated cgroup ({:?}), and systemd-run --user failed: {e}",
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
            let reap_deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < reap_deadline {
                if child.try_wait().ok().flatten().is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let out_b = out_rx
                .recv_timeout(Duration::from_secs(2))
                .unwrap_or_default();
            let err_b = err_rx
                .recv_timeout(Duration::from_secs(2))
                .unwrap_or_default();
            let out = String::from_utf8_lossy(&out_b).into_owned();
            let err = String::from_utf8_lossy(&err_b).into_owned();
            panic!(
                "delegated systemd-run of {test_name} timed out after 30s:\nstdout:\n{out}\nstderr:\n{err}"
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let stdout_bytes = out_rx
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_default();
    let stderr_bytes = err_rx
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_default();
    let stdout = String::from_utf8_lossy(&stdout_bytes);
    let stderr = String::from_utf8_lossy(&stderr_bytes);
    assert!(
        status.success() && stdout.contains("1 passed"),
        "delegated run of {test_name} did not execute and pass 1 test (status={:?}):\nstdout:\n{stdout}\nstderr:\n{stderr}",
        status.code(),
    );
}

fn handle_helper_if_set() -> bool {
    let Ok(mode) = std::env::var(HELPER_MODE_ENV) else {
        return false;
    };
    let dir = PathBuf::from(std::env::var_os(HELPER_DIR_ENV).expect("HELPER_DIR"));
    match mode.as_str() {
        "escaped_children" => helper_escaped_children(&dir),
        "sleep" => loop {
            std::thread::sleep(Duration::from_secs(60));
        },
        "fork_loop" => helper_fork_loop(&dir),
        "write_marker" => {
            fs::write(dir.join("marker"), b"written").expect("write marker");
            std::process::exit(0);
        }
        "exit_zombie" => unsafe { libc::_exit(0) },
        "check_self_leaf" => {
            let root_path = PathBuf::from(std::env::var_os(HELPER_ROOT_ENV).expect("HELPER_ROOT"));
            let run_id = std::env::var(HELPER_RUN_ENV).expect("HELPER_RUN");
            let leaf_name = std::env::var(HELPER_LEAF_ENV).expect("HELPER_LEAF");
            let root = Root::from_template(&root_path)
                .expect("from_template")
                .expect("some root");
            let got = cgroup::self_leaf(&root).expect("self_leaf");
            assert_eq!(got, Some((run_id, leaf_name)));
            fs::write(dir.join("self_leaf_ok"), b"ok").expect("write self_leaf_ok");
            loop {
                std::thread::sleep(Duration::from_secs(60));
            }
        }
        other => panic!("unknown helper mode: {other}"),
    }
    #[allow(unreachable_code)]
    true
}

fn helper_escaped_children(dir: &Path) {
    unsafe {
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
    }
    let mut pids = Vec::new();

    let p1 = unsafe { libc::fork() };
    assert!(p1 >= 0, "fork p1 failed");
    if p1 == 0 {
        if unsafe { libc::setsid() } == -1 {
            unsafe { libc::_exit(2) };
        }
        unsafe {
            libc::signal(libc::SIGHUP, libc::SIG_IGN);
        }
        loop {
            std::thread::sleep(Duration::from_secs(60));
        }
    }
    pids.push(p1);

    let (rfd, wfd) = pipe_fds();
    let p2 = unsafe { libc::fork() };
    assert!(p2 >= 0, "fork p2 failed");
    if p2 == 0 {
        unsafe {
            libc::close(rfd);
        }
        if unsafe { libc::setsid() } == -1 {
            unsafe {
                libc::close(wfd);
                libc::_exit(2);
            }
        }
        let g = unsafe { libc::fork() };
        if g < 0 {
            unsafe { libc::_exit(1) };
        }
        if g == 0 {
            unsafe {
                libc::close(wfd);
                libc::signal(libc::SIGHUP, libc::SIG_IGN);
                let _ = libc::chdir(c"/".as_ptr());
                let devnull = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR);
                if devnull >= 0 {
                    libc::dup2(devnull, 0);
                    libc::dup2(devnull, 1);
                    libc::dup2(devnull, 2);
                    if devnull > 2 {
                        libc::close(devnull);
                    }
                }
            }
            loop {
                std::thread::sleep(Duration::from_secs(60));
            }
        }
        let bytes = g.to_ne_bytes();
        unsafe {
            libc::write(wfd, bytes.as_ptr().cast(), bytes.len());
            libc::close(wfd);
            libc::_exit(0);
        }
    }
    unsafe {
        libc::close(wfd);
    }
    let mut buf = [0u8; std::mem::size_of::<libc::pid_t>()];
    let n = unsafe { libc::read(rfd, buf.as_mut_ptr().cast(), buf.len()) };
    unsafe {
        libc::close(rfd);
        let mut st = 0;
        libc::waitpid(p2, &mut st, 0);
    }
    assert_eq!(n as usize, buf.len(), "read grandchild pid");
    let gpid = libc::pid_t::from_ne_bytes(buf);
    pids.push(gpid);

    let text = format!("{}\n{}\n", pids[0], pids[1]);
    fs::write(dir.join("pids.tmp"), text.as_bytes()).expect("write pids.tmp");
    fs::rename(dir.join("pids.tmp"), dir.join("pids")).expect("rename pids");
    unsafe { libc::_exit(0) };
}

fn helper_fork_loop(dir: &Path) {
    let counter_path = dir.join("forks");
    let mut count: u64 = 0;
    loop {
        let pid = unsafe { libc::fork() };
        if pid == 0 {
            std::thread::sleep(Duration::from_millis(50));
            unsafe { libc::_exit(0) };
        } else if pid > 0 {
            count += 1;
            let _ = fs::write(&counter_path, count.to_string());
            let mut st = 0;
            unsafe { while libc::waitpid(-1, &mut st, libc::WNOHANG) > 0 {} }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn pipe_fds() -> (libc::c_int, libc::c_int) {
    let mut fds = [0 as libc::c_int; 2];
    let rc = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) };
    assert_eq!(rc, 0, "pipe2 failed");
    (fds[0], fds[1])
}

fn spawn_helper_in_leaf(test_name: &str, mode: &str, dir: &Path, leaf: &Leaf) -> Child {
    let exe = std::env::current_exe().expect("current_exe");
    let mut cmd = Command::new(exe);
    cmd.args(["--exact", test_name, "--nocapture"])
        .env(HELPER_MODE_ENV, mode)
        .env(HELPER_DIR_ENV, dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let leaf_owned = leaf.try_clone().expect("clone leaf");
    // SAFETY: pre_exec calls Leaf::join_self(), which performs pure
    // async-signal-safe syscalls without allocation.
    unsafe {
        cmd.pre_exec(move || leaf_owned.join_self());
    }
    cmd.spawn().expect("spawn helper in leaf")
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

fn proc_state(pid: u32) -> Option<char> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().next()?.chars().next()
}

#[test]
fn escaped_children_stay() {
    ensure_delegated_and_run("escaped_children_stay", |env| {
        assert!(Root::from_template(&env.state_dir).unwrap().is_some());
        let missing_run = env.state_dir.join("no-such-run");
        fs::create_dir(&missing_run).unwrap();
        assert!(Root::from_run(&missing_run).unwrap().is_none());

        // Verify Root::from_run loads a pinned run scope.json with state_root,
        // and Root::ensure_from_run recreates a vanished cgroup2 root cleanly.
        let run_dir = env.state_dir.join("fake-run");
        fs::create_dir(&run_dir).unwrap();
        let vanished = env.root_path.join("recreate-check");
        fs::write(
            run_dir.join("scope.json"),
            format!(
                r#"{{"schema":1,"root":"{}","grade":"A","state_root":"{}"}}"#,
                vanished.display(),
                env.state_dir.display()
            ),
        )
        .unwrap();
        assert_eq!(
            Root::from_run(&run_dir).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
        assert!(!vanished.exists(), "from_run must not create missing root");
        let recreated = Root::ensure_from_run(&run_dir)
            .expect("ensure_from_run")
            .expect("some recreated root");
        assert_eq!(recreated.path(), vanished.as_path());
        drop(recreated);
        fs::remove_dir(&vanished).expect("clean recreated root");

        let scope: Scope = env.root.scope("test-escaped").expect("create scope");
        let leaf: Leaf = scope.leaf("worker-1").expect("create leaf");
        let dir = env.state_dir.join("work-escaped");
        fs::create_dir_all(&dir).unwrap();

        let mut child = ChildGuard::new(spawn_helper_in_leaf(
            "escaped_children_stay",
            "escaped_children",
            &dir,
            &leaf,
        ));
        let child_pid = child.id();
        let status = child.wait_bounded().expect("wait initial helper");
        assert!(status.success());

        assert!(wait_until(Duration::from_secs(3), || {
            dir.join("pids").exists()
        }));
        let pids_txt = fs::read_to_string(dir.join("pids")).unwrap();
        let pids: Vec<u32> = pids_txt
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| l.trim().parse::<u32>().expect("pid"))
            .collect();
        assert_eq!(pids.len(), 2);

        std::thread::sleep(Duration::from_millis(100));
        let members = leaf.members().expect("leaf members");
        assert!(
            !members.contains(&child_pid),
            "exited initial helper must not be in members: {members:?}"
        );
        for p in &pids {
            assert!(
                members.contains(p),
                "escaped descendant {p} missing from leaf.members(): {members:?}"
            );
        }
        assert!(scope.populated().expect("populated"));
        assert!(
            env.root
                .scopes()
                .expect("scopes")
                .contains(&"test-escaped".to_owned())
        );

        assert!(
            scope
                .kill(Instant::now() + Duration::from_secs(5))
                .expect("kill")
        );
        assert!(scope.remove().expect("remove"));
    });
}

#[test]
fn kill_empties() {
    ensure_delegated_and_run("kill_empties", |env| {
        let scope = env.root.scope("test-kill").expect("scope");
        let leaf = scope.leaf("worker-1").expect("leaf");
        let dir = env.state_dir.join("work-kill");
        fs::create_dir_all(&dir).unwrap();

        let exe = std::env::current_exe().expect("current_exe");
        let mut cmd = Command::new(exe);
        cmd.args(["--exact", "kill_empties", "--nocapture"])
            .env(HELPER_MODE_ENV, "check_self_leaf")
            .env(HELPER_DIR_ENV, &dir)
            .env(HELPER_ROOT_ENV, &env.state_dir)
            .env(HELPER_RUN_ENV, "test-kill")
            .env(HELPER_LEAF_ENV, "worker-1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let leaf_owned = leaf.try_clone().expect("clone leaf");
        unsafe {
            cmd.pre_exec(move || leaf_owned.join_self());
        }
        let mut child = ChildGuard::new(cmd.spawn().expect("spawn"));
        let child_pid = child.id();

        assert!(wait_until(Duration::from_secs(3), || {
            dir.join("self_leaf_ok").exists()
                && leaf.members().is_ok_and(|m| m.contains(&child_pid))
        }));
        assert_eq!(
            cgroup::self_leaf(&env.root).expect("parent self_leaf"),
            None
        );
        assert!(scope.populated().expect("populated"));

        let emptied = scope
            .kill(Instant::now() + Duration::from_secs(5))
            .expect("kill");
        assert!(emptied, "kill() must return true");
        let reaped = child
            .wait_timeout(Duration::from_secs(5))
            .expect("wait_timeout after kill");
        assert!(
            reaped.is_some(),
            "killed child must exit promptly (avoid hang on regression)"
        );
        assert!(!scope.populated().expect("populated after kill"));
        assert!(leaf.members().expect("members after kill").is_empty());
        assert!(scope.remove().expect("remove"));
        assert!(
            !env.root
                .scopes()
                .expect("scopes")
                .contains(&"test-kill".to_owned())
        );
    });
}

#[test]
fn wait_frozen_is_stable() {
    ensure_delegated_and_run("wait_frozen_is_stable", |env| {
        let scope = env.root.scope("test-freeze").expect("scope");
        let leaf = scope.leaf("worker-1").expect("leaf");
        let dir = env.state_dir.join("work-freeze");
        fs::create_dir_all(&dir).unwrap();

        let mut child = ChildGuard::new(spawn_helper_in_leaf(
            "wait_frozen_is_stable",
            "fork_loop",
            &dir,
            &leaf,
        ));
        let read_forks = || -> u64 {
            fs::read_to_string(dir.join("forks"))
                .ok()
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(0)
        };
        assert!(
            wait_until(Duration::from_secs(3), || read_forks() >= 5),
            "fork loop did not start forking"
        );

        scope.freeze_nowait().expect("freeze_nowait");
        let frozen_ok = scope
            .wait_frozen(Instant::now() + Duration::from_secs(5))
            .expect("wait_frozen");
        assert!(frozen_ok, "wait_frozen must return true");
        assert!(scope.frozen().expect("frozen"));

        let snapshot = leaf.members().expect("snapshot members");
        assert!(!snapshot.is_empty());
        let forks_at_freeze = read_forks();

        let end = Instant::now() + Duration::from_secs(1);
        while Instant::now() < end {
            assert_eq!(
                leaf.members().expect("members during freeze"),
                snapshot,
                "members changed while frozen"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(read_forks(), forks_at_freeze, "forks occurred while frozen");

        scope.thaw().expect("thaw");
        assert!(!scope.frozen().expect("not frozen after thaw"));
        assert!(
            wait_until(Duration::from_secs(2), || read_forks() > forks_at_freeze),
            "fork loop did not resume after thaw"
        );

        assert!(
            scope
                .kill(Instant::now() + Duration::from_secs(5))
                .expect("kill")
        );
        let _ = child.wait_bounded();
        assert!(scope.remove().expect("remove"));
    });
}

#[test]
fn late_joiner_arrives_frozen() {
    ensure_delegated_and_run("late_joiner_arrives_frozen", |env| {
        let scope = env.root.scope("test-late-joiner").expect("scope");
        let leaf = scope.leaf("worker-1").expect("leaf");
        assert!(!scope.populated().expect("initially empty"));

        scope.freeze_nowait().expect("freeze empty scope");

        let dir = env.state_dir.join("work-late");
        fs::create_dir_all(&dir).unwrap();
        let marker = dir.join("marker");

        // `Command::spawn` blocks on the CLOEXEC exec-error pipe until `exec`
        // completes; because `pre_exec` freezes the child right after
        // `join_self()`, spawn in a helper thread and observe membership via
        // `leaf.members()` before thawing, with a bounded channel timeout.
        let leaf_for_spawn = leaf.try_clone().expect("clone leaf");
        let dir_for_spawn = dir.clone();
        let (tx, rx) = mpsc::channel();
        let _spawner = std::thread::spawn(move || {
            let child = spawn_helper_in_leaf(
                "late_joiner_arrives_frozen",
                "write_marker",
                &dir_for_spawn,
                &leaf_for_spawn,
            );
            let _ = tx.send(child);
        });

        assert!(
            wait_until(Duration::from_secs(3), || {
                marker.exists() || leaf.members().is_ok_and(|m| !m.is_empty())
            }),
            "late joiner did not appear in leaf.members()"
        );
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            !marker.exists(),
            "late joiner in frozen scope must NOT execute file write before thaw"
        );
        assert!(scope.frozen().expect("scope marked frozen"));

        scope.thaw().expect("thaw");
        let mut child = ChildGuard::new(
            rx.recv_timeout(Duration::from_secs(5))
                .expect("spawned child did not return after thaw"),
        );
        assert!(
            wait_until(Duration::from_secs(3), || marker.exists()),
            "late joiner did not write marker after thaw"
        );
        assert_eq!(fs::read(&marker).unwrap(), b"written");
        let status = child.wait_bounded().expect("wait child");
        assert!(status.success());
        assert!(scope.remove().expect("remove"));
    });
}

#[test]
fn scope_empty_uses_populated() {
    ensure_delegated_and_run("scope_empty_uses_populated", |env| {
        let scope = env.root.scope("test-populated").expect("scope");
        let leaf = scope.leaf("worker-1").expect("leaf");
        let dir = env.state_dir.join("work-pop");
        fs::create_dir_all(&dir).unwrap();

        let mut child = ChildGuard::new(spawn_helper_in_leaf(
            "scope_empty_uses_populated",
            "sleep",
            &dir,
            &leaf,
        ));
        let child_pid = child.id();
        assert!(wait_until(Duration::from_secs(3), || {
            leaf.members().is_ok_and(|m| m.contains(&child_pid))
        }));
        assert!(
            scope.members().expect("scope own members").is_empty(),
            "scope's own cgroup.procs must be empty when worker is in leaf"
        );
        assert!(
            scope.populated().expect("scope populated"),
            "Scope::populated() must be true when leaf has live process"
        );

        assert!(
            scope
                .kill(Instant::now() + Duration::from_secs(5))
                .expect("kill")
        );
        let _ = child.wait_bounded();
        assert!(!scope.populated().expect("populated false after kill"));
        assert!(scope.remove().expect("remove"));

        let scope2 = env.root.scope("test-zombie-pop").expect("scope2");
        let leaf2 = scope2.leaf("worker-1").expect("leaf2");
        let mut zchild = ChildGuard::new(spawn_helper_in_leaf(
            "scope_empty_uses_populated",
            "exit_zombie",
            &dir,
            &leaf2,
        ));
        let zpid = zchild.id();
        assert!(
            wait_until(Duration::from_secs(3), || proc_state(zpid) == Some('Z')),
            "child did not become zombie Z (state={:?})",
            proc_state(zpid)
        );
        assert!(leaf2.members().expect("zombie leaf members").is_empty());
        assert!(
            !scope2.populated().expect("zombie-only scope populated"),
            "leaf with only a zombie must report populated 0"
        );
        assert!(scope2.remove().expect("remove zombie scope"));
        let _ = zchild.wait_bounded();
    });
}
