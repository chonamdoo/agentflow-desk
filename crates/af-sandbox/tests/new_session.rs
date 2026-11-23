use af_sandbox::supervise::{output_in_new_session, start_time_of, still_running};
use std::io;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn output_in_new_session_survives_parent_session_exit_while_stopped() {
    const ROLE: &str = "AF_TEST_NEW_SESSION_ROLE";
    const DIR: &str = "AF_TEST_NEW_SESSION_DIR";
    const TEST_NAME: &str = "output_in_new_session_survives_parent_session_exit_while_stopped";

    if let Ok(role) = std::env::var(ROLE) {
        let dir = PathBuf::from(std::env::var(DIR).unwrap());
        let pid = std::process::id();
        let raw = libc::pid_t::try_from(pid).unwrap();
        // SAFETY: query current process group and session id for test assertions.
        let (pgid, sid) = unsafe { (libc::getpgrp(), libc::getsid(0)) };
        assert_eq!(pgid, raw);
        assert_eq!(sid, raw);
        match role.as_str() {
            "controller" => {
                let mut helper = Command::new(std::env::current_exe().unwrap());
                helper
                    .args(["--exact", TEST_NAME])
                    .env(ROLE, "helper")
                    .env(DIR, &dir)
                    .stdin(Stdio::inherit());
                let _ = output_in_new_session(helper).unwrap();
                return;
            }
            "helper" => {
                let start = start_time_of(pid).unwrap();
                let ready_tmp = dir.join("helper.tmp");
                std::fs::write(&ready_tmp, format!("{pid} {start}")).unwrap();
                std::fs::rename(&ready_tmp, dir.join("helper.ready")).unwrap();
                let deadline = Instant::now() + Duration::from_secs(10);
                while !dir.join("release").exists() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(10));
                }
                std::fs::write(dir.join("helper.done"), format!("{pid}")).unwrap();
                return;
            }
            other => panic!("unexpected test role: {other}"),
        }
    }

    let dir = std::env::temp_dir().join(format!("af-new-session-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut ctrl_cmd = Command::new(std::env::current_exe().unwrap());
    ctrl_cmd
        .args(["--exact", TEST_NAME])
        .env(ROLE, "controller")
        .env(DIR, &dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: `setsid()` in a freshly forked child test controller creates its own session.
    unsafe {
        ctrl_cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut controller = Some(ctrl_cmd.spawn().unwrap());
    let ctrl_id = controller.as_ref().unwrap().id();
    let ctrl_pid = libc::pid_t::try_from(ctrl_id).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !dir.join("helper.ready").exists() {
        assert!(Instant::now() < deadline, "helper did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
    let info = std::fs::read_to_string(dir.join("helper.ready")).unwrap();
    let mut parts = info.split_whitespace();
    let helper_pid: u32 = parts.next().unwrap().parse().unwrap();
    let helper_start: u64 = parts.next().unwrap().parse().unwrap();
    let helper_raw = libc::pid_t::try_from(helper_pid).unwrap();
    assert_ne!(helper_pid, ctrl_id);

    struct Cleanup {
        controller: Option<Child>,
        helper_pid: u32,
        helper_start: u64,
        dir: PathBuf,
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            if still_running(self.helper_pid, self.helper_start)
                && let Ok(raw) = libc::pid_t::try_from(self.helper_pid)
            {
                // SAFETY: terminate a still-running test-owned helper verified by start_time.
                unsafe {
                    let _ = libc::kill(raw, libc::SIGKILL);
                }
            }
            if let Some(mut ctrl) = self.controller.take() {
                let _ = ctrl.kill();
                let _ = ctrl.wait();
            }
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
    let mut cleanup = Cleanup {
        controller: controller.take(),
        helper_pid,
        helper_start,
        dir: dir.clone(),
    };

    // SAFETY: signaling test-owned subprocesses by verified PID/PGID.
    unsafe {
        assert_eq!(libc::kill(helper_raw, libc::SIGSTOP), 0);
    }
    std::thread::sleep(Duration::from_millis(50));
    // SAFETY: signaling test-owned session-leader controller PGID with SIGINT.
    unsafe {
        assert_eq!(libc::kill(-ctrl_pid, libc::SIGINT), 0);
    }
    let _ = cleanup.controller.take().unwrap().wait().unwrap();
    std::thread::sleep(Duration::from_millis(50));
    assert!(still_running(helper_pid, helper_start));
    // SAFETY: sending SIGCONT to the stopped helper owned by this test.
    let cont_rc = unsafe { libc::kill(helper_raw, libc::SIGCONT) };
    assert_eq!(cont_rc, 0);
    std::fs::write(dir.join("release"), b"go").unwrap();
    let done_deadline = Instant::now() + Duration::from_secs(10);
    while !dir.join("helper.done").exists() {
        assert!(Instant::now() < done_deadline, "helper did not finish");
        std::thread::sleep(Duration::from_millis(10));
    }
}
