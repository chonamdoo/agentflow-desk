use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use desk_protocol::{
    BotChatMessage, DeskClient, DeskError, DiscoveredDesk, SessionStatus, Snapshot,
    discover_local_desk,
};

#[cfg(unix)]
use super::send_signal_to_child;
use super::{
    DesktopBackendRecord, ManagedDeskServer, RECOVERY_POLL_INTERVAL, SHUTDOWN_GRACE_PERIOD,
    SIGKILL_REAP_TIMEOUT, cleanup_recovered_locks, read_desktop_backend_record,
    try_inspect_process, verify_backend_identity,
};

const WATCH_FLAG: &str = "--watch-leftover-server";
const WATCH_INTERVAL: Duration = Duration::from_secs(2);
const IDLE_CHECKS_BEFORE_STOP: u32 = 2;
const ACTIVITY_TIMEOUT: Duration = Duration::from_secs(5);
const ADOPTED_CHECK_INTERVAL: Duration = Duration::from_secs(2);
const RECENT_BOT_MESSAGES: usize = 20;
const BOT_ANSWER_DAYS: u32 = 90;
const OWNER_LOCK: &str = "owner.lock";
const STARTUP_LOCK: &str = "startup.lock";
const STARTUP_LOCK_WAIT: Duration = Duration::from_secs(30);
const AF_BOARD_WATCH: [&str; 3] = ["status", "--all", "--watch"];

pub(super) enum RecordedServer {
    Matched(DesktopBackendRecord),
    MissingOrMismatch,
    LookupFailed(anyhow::Error),
}

enum ProcessLiveness {
    Running,
    Exited,
    Unknown,
}

pub(super) struct AdoptedServer {
    record: DesktopBackendRecord,
    checked_at: Instant,
}

impl AdoptedServer {
    pub(super) fn has_exited(&mut self) -> bool {
        if self.checked_at.elapsed() < ADOPTED_CHECK_INTERVAL {
            return false;
        }
        self.checked_at = Instant::now();
        matches!(process_liveness(&self.record), ProcessLiveness::Exited)
    }

    pub(super) fn stop(&self, grace_period: Duration) {
        stop_server(&self.record, grace_period);
    }
}

pub(super) async fn wait_for_startup_turn(home: &Path) -> Option<File> {
    let lock = open_lock(home, STARTUP_LOCK)?;
    let deadline = Instant::now() + STARTUP_LOCK_WAIT;
    loop {
        match lock.try_lock() {
            Ok(()) => return Some(lock),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                tokio::time::sleep(RECOVERY_POLL_INTERVAL).await;
            }
            Err(_) => return None,
        }
    }
}

pub(super) fn claim_ownership(home: &Path) -> Option<File> {
    try_lock(home, OWNER_LOCK)
}

pub(super) fn adopt(home: &Path, discovered: &DiscoveredDesk) -> Option<ManagedDeskServer> {
    let RecordedServer::Matched(record) = recorded_server(home) else {
        return None;
    };
    if record.pid != discovered.server_pid {
        return None;
    }
    let owner_lock = claim_ownership(home)?;
    Some(ManagedDeskServer {
        child: None,
        pid: record.pid,
        grace_period: SHUTDOWN_GRACE_PERIOD,
        owns_process_group: true,
        home_dir: Some(home.to_path_buf()),
        adopted: Some(AdoptedServer {
            record,
            checked_at: Instant::now(),
        }),
        owner_lock: Some(owner_lock),
    })
}

pub(crate) fn keep_or_replace(
    held: &mut Option<ManagedDeskServer>,
    found: Option<ManagedDeskServer>,
    found_pid: Option<u32>,
) -> Option<ManagedDeskServer> {
    let held_pid = held.as_ref().map(ManagedDeskServer::pid);
    if held_pid.is_none() || held_pid != found_pid {
        let mut replaced = std::mem::replace(held, found);
        if let (Some(next), Some(old)) = (held.as_mut(), replaced.as_mut())
            && next.home_dir == old.home_dir
        {
            next.owner_lock = next.owner_lock.take().or(old.owner_lock.take());
        }
        return replaced;
    }
    if let (Some(current), Some(mut again)) = (held.as_mut(), found) {
        current.owner_lock = current.owner_lock.take().or(again.owner_lock.take());
        again.adopted = None;
    }
    None
}

pub(super) fn recorded_server(home: &Path) -> RecordedServer {
    let Some(record) = read_desktop_backend_record(home) else {
        return RecordedServer::MissingOrMismatch;
    };
    let live = match try_inspect_process(record.pid) {
        Ok(live) => live,
        Err(err) => return RecordedServer::LookupFailed(err),
    };
    if verify_backend_identity(&record, home, live.as_ref()) {
        RecordedServer::Matched(record)
    } else {
        RecordedServer::MissingOrMismatch
    }
}

pub(super) fn spawn_watcher(home: &Path) -> Result<()> {
    let exe = std::env::current_exe().context("failed to locate the running app")?;
    let mut command = Command::new(exe);
    command
        .arg(WATCH_FLAG)
        .arg(home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    drop(
        command
            .spawn()
            .context("failed to start the leftover server watcher")?,
    );
    Ok(())
}

pub(crate) fn watched_home(mut args: impl Iterator<Item = OsString>) -> Option<PathBuf> {
    if args.nth(1)? != WATCH_FLAG {
        return None;
    }
    args.next().map(PathBuf::from)
}

pub(crate) fn watch(home: &Path) -> Result<()> {
    let record = match recorded_server(home) {
        RecordedServer::Matched(record) => record,
        RecordedServer::MissingOrMismatch => return Ok(()),
        RecordedServer::LookupFailed(err) => return Err(err),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut idle_checks = 0;
    loop {
        thread::sleep(WATCH_INTERVAL);
        match process_liveness(&record) {
            ProcessLiveness::Exited => return Ok(()),
            ProcessLiveness::Unknown => {
                idle_checks = 0;
                continue;
            }
            ProcessLiveness::Running => {}
        }
        let Some(_startup_turn) = try_lock(home, STARTUP_LOCK) else {
            idle_checks = 0;
            continue;
        };
        let Some(_owner_lock) = claim_ownership(home) else {
            return Ok(());
        };
        if runtime.block_on(has_work_or_is_unknown(home, record.pid)) {
            idle_checks = 0;
            continue;
        }
        idle_checks += 1;
        if idle_checks == IDLE_CHECKS_BEFORE_STOP {
            stop_server(&record, SHUTDOWN_GRACE_PERIOD);
            return Ok(());
        }
    }
}

fn open_lock(home: &Path, name: &str) -> Option<File> {
    let dir = home.join("desktop");
    fs::create_dir_all(&dir).ok()?;
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(name))
        .ok()
}

fn try_lock(home: &Path, name: &str) -> Option<File> {
    let lock = open_lock(home, name)?;
    lock.try_lock().ok()?;
    Some(lock)
}

fn process_liveness(record: &DesktopBackendRecord) -> ProcessLiveness {
    match try_inspect_process(record.pid) {
        Ok(live) if verify_backend_identity(record, &record.home, live.as_ref()) => {
            ProcessLiveness::Running
        }
        Ok(_) => ProcessLiveness::Exited,
        Err(_) => ProcessLiveness::Unknown,
    }
}

fn stop_server(record: &DesktopBackendRecord, grace_period: Duration) {
    if matches!(process_liveness(record), ProcessLiveness::Running) {
        #[cfg(unix)]
        send_signal_to_child(record.pid, "-TERM", true);
    }
    match wait_until_gone(record, grace_period) {
        ProcessLiveness::Exited => {
            cleanup_recovered_locks(&record.home, record.pid);
            return;
        }
        ProcessLiveness::Unknown => return,
        ProcessLiveness::Running => {}
    }
    #[cfg(unix)]
    send_signal_to_child(record.pid, "-KILL", true);
    if matches!(
        wait_until_gone(record, SIGKILL_REAP_TIMEOUT),
        ProcessLiveness::Exited
    ) {
        cleanup_recovered_locks(&record.home, record.pid);
    }
}

fn wait_until_gone(record: &DesktopBackendRecord, limit: Duration) -> ProcessLiveness {
    wait_until_gone_with(limit, RECOVERY_POLL_INTERVAL, || process_liveness(record))
}

fn wait_until_gone_with(
    limit: Duration,
    poll_interval: Duration,
    mut check: impl FnMut() -> ProcessLiveness,
) -> ProcessLiveness {
    let deadline = Instant::now() + limit;
    loop {
        let state = check();
        if matches!(state, ProcessLiveness::Exited) {
            return ProcessLiveness::Exited;
        }
        if Instant::now() >= deadline {
            return state;
        }
        thread::sleep(poll_interval);
    }
}

async fn has_work_or_is_unknown(home: &Path, server_pid: u32) -> bool {
    match tokio::time::timeout(ACTIVITY_TIMEOUT, has_work(home, server_pid)).await {
        Ok(Ok(working)) => working,
        Ok(Err(_)) | Err(_) => true,
    }
}

fn ensure_same_server_pid(discovered_pid: u32, watched_pid: u32) -> Result<()> {
    if discovered_pid != watched_pid {
        bail!("discovered server pid {discovered_pid} does not match watched pid {watched_pid}");
    }
    Ok(())
}

async fn has_work(home: &Path, server_pid: u32) -> Result<bool> {
    if lists_worker(&process_listing()?, server_pid) {
        return Ok(true);
    }
    let discovered = discover_local_desk(Some(home)).await?;
    ensure_same_server_pid(discovered.server_pid, server_pid)?;
    let client = DeskClient::new(discovered.config)?;
    if snapshot_has_work(&client.get_snapshot().await?) {
        return Ok(true);
    }
    Ok(bots_have_work(&client).await?)
}

fn process_listing() -> Result<String> {
    let listing = Command::new("ps")
        .args(["-axww", "-o", "ppid=,stat=,command="])
        .stdin(Stdio::null())
        .output()
        .context("failed to list processes")?;
    if !listing.status.success() {
        bail!("listing processes ended with {}", listing.status);
    }
    Ok(String::from_utf8_lossy(&listing.stdout).into_owned())
}

fn lists_worker(listing: &str, server_pid: u32) -> bool {
    listing.lines().any(|line| {
        let fields: Vec<_> = line.split_whitespace().collect();
        let [parent, state, command @ ..] = fields.as_slice() else {
            return false;
        };
        parent.parse::<u32>() == Ok(server_pid)
            && !state.starts_with('Z')
            && !command
                .windows(AF_BOARD_WATCH.len())
                .any(|part| part == AF_BOARD_WATCH)
    })
}

fn snapshot_has_work(snapshot: &Snapshot) -> bool {
    let conversations = snapshot.sessions.iter().any(|session| {
        matches!(
            session.status,
            SessionStatus::Starting
                | SessionStatus::Running
                | SessionStatus::Waiting
                | SessionStatus::Unknown
        )
    });
    let attached = snapshot.af.as_ref().and_then(|af| af.attach.as_ref());
    conversations || attached.is_some_and(|attach| !attach.active_runs.is_empty())
}

async fn bots_have_work(client: &DeskClient) -> Result<bool, DeskError> {
    let bots = match client.list_bots().await {
        Err(DeskError::HttpStatus {
            status: 403 | 404, ..
        }) => return Ok(false),
        bots => bots?,
    };
    if bots.is_empty() {
        return Ok(false);
    }
    let health = client.get_bot_skill_health_summary(BOT_ANSWER_DAYS).await?;
    if health.summary.open_orphaned_messages > 0 {
        return Ok(true);
    }
    for bot in bots {
        let recent = client
            .list_bot_messages_page(&bot.bot_id, None, None, RECENT_BOT_MESSAGES)
            .await?;
        if has_unfinished_message(&recent.messages) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn has_unfinished_message(messages: &[BotChatMessage]) -> bool {
    messages.iter().any(|message| !message.phase.is_final())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[cfg(unix)]
    use crate::server_host::record_desktop_backend;

    fn snapshot(sessions: Value, af: Value) -> Snapshot {
        serde_json::from_value(json!({
            "seq": 1,
            "runner": { "state": "connected" },
            "sessions": sessions,
            "af": af,
        }))
        .expect("snapshot")
    }

    #[test]
    fn any_provider_counts_as_work_only_while_it_is_working() {
        for provider in ["claude", "codex", "agy", "some-local-model"] {
            for (status, working) in [
                ("starting", true),
                ("running", true),
                ("waiting", true),
                ("a_newer_state", true),
                ("created", false),
                ("queued", false),
                ("idle", false),
                ("interrupted", false),
                ("completed", false),
                ("failed", false),
                ("stopped", false),
            ] {
                let sessions = json!([{ "id": "s1", "provider": provider, "status": status }]);
                assert_eq!(
                    snapshot_has_work(&snapshot(sessions, Value::Null)),
                    working,
                    "{provider} {status}"
                );
            }
        }
    }

    #[test]
    fn an_attached_agent_flow_run_counts_as_work() {
        let attached = json!({ "attach": { "running": true, "active_runs": ["r1"] } });
        let waiting = json!({ "attach": { "running": true, "active_runs": [] } });
        assert!(snapshot_has_work(&snapshot(json!([]), attached)));
        assert!(!snapshot_has_work(&snapshot(json!([]), waiting)));
    }

    #[test]
    fn a_bot_message_counts_as_work_until_it_is_done_or_failed() {
        for (phase, working) in [
            ("pending", true),
            ("pass1", true),
            ("pass2", true),
            ("a_newer_phase", true),
            ("done", false),
            ("failed", false),
        ] {
            let messages: Vec<BotChatMessage> = serde_json::from_value(json!([
                { "messageId": "m1", "role": "user", "phase": "done" },
                { "messageId": "m2", "role": "assistant", "phase": phase },
            ]))
            .expect("bot messages");
            assert_eq!(has_unfinished_message(&messages), working, "{phase}");
        }
        assert!(!has_unfinished_message(&[]));
    }

    #[cfg(unix)]
    fn live_server() -> ManagedDeskServer {
        let child = Command::new("sleep")
            .arg("30")
            .stdin(Stdio::null())
            .spawn()
            .expect("start a stand-in process");
        ManagedDeskServer::from_child_for_test(child)
    }

    #[cfg(unix)]
    #[test]
    fn finding_the_held_server_again_keeps_it_running() {
        let home = std::env::temp_dir().join(format!("af-leftover-keep-{}", std::process::id()));
        let mut held = Some(live_server());
        let pid = held.as_ref().map(ManagedDeskServer::pid);

        assert!(keep_or_replace(&mut held, None, pid).is_none());
        let again = ManagedDeskServer {
            child: None,
            pid: pid.expect("held pid"),
            grace_period: SHUTDOWN_GRACE_PERIOD,
            owns_process_group: true,
            home_dir: None,
            adopted: None,
            owner_lock: claim_ownership(&home),
        };
        assert!(keep_or_replace(&mut held, Some(again), pid).is_none());

        let current = held.as_mut().expect("the held server");
        assert_eq!(Some(current.pid()), pid);
        assert!(current.has_child());
        assert!(matches!(current.try_wait_exit(), Ok(None)));
        assert!(claim_ownership(&home).is_none(), "ownership was dropped");
        drop(held);
        assert!(claim_ownership(&home).is_some(), "ownership was kept");
        fs::remove_dir_all(&home).expect("remove test home");
    }

    #[cfg(unix)]
    #[test]
    fn another_server_replaces_the_held_one() {
        let mut held = Some(live_server());
        let first = held.as_ref().map(ManagedDeskServer::pid);
        let next = live_server();
        let second = Some(next.pid());

        let replaced = keep_or_replace(&mut held, Some(next), second);
        assert_eq!(replaced.as_ref().map(ManagedDeskServer::pid), first);
        assert_eq!(held.as_ref().map(ManagedDeskServer::pid), second);

        let replaced = keep_or_replace(&mut held, None, None);
        assert_eq!(replaced.as_ref().map(ManagedDeskServer::pid), second);
        assert!(held.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn replacing_a_held_server_hands_over_ownership() {
        let home = std::env::temp_dir().join(format!("af-leftover-hand-{}", std::process::id()));
        let mut old = live_server();
        old.owner_lock = claim_ownership(&home);
        let mut held = Some(old);
        let next = live_server();
        let next_pid = Some(next.pid());

        drop(keep_or_replace(&mut held, Some(next), next_pid));

        assert!(claim_ownership(&home).is_none(), "ownership was dropped");
        drop(held);
        assert!(claim_ownership(&home).is_some(), "ownership was kept");
        fs::remove_dir_all(&home).expect("remove test home");
    }

    #[cfg(unix)]
    #[test]
    fn a_server_started_through_links_is_still_recognised() {
        let root = std::env::temp_dir().join(format!("af-leftover-link-{}", std::process::id()));
        let real = root.join("real home");
        fs::create_dir_all(&real).expect("create the data folder");
        let home = root.join("linked home");
        std::os::unix::fs::symlink(&real, &home).expect("link the data folder");
        let program = root.join("server.sh");
        fs::write(&program, "read -r _\n").expect("write the stand-in server");
        let entry = root.join("linked server.sh");
        std::os::unix::fs::symlink(&program, &entry).expect("link the server");
        let mut child = Command::new("/bin/sh")
            .arg(&entry)
            .arg("--home")
            .arg(&home)
            .args(["--port", "0"])
            .stdin(Stdio::piped())
            .spawn()
            .expect("start the stand-in server");

        let record = record_desktop_backend(&home, child.id(), 0, &entry)
            .expect("record the stand-in server")
            .expect("inspect the stand-in server");

        assert!(matches!(
            process_liveness(&record),
            ProcessLiveness::Running
        ));
        for spelling in [&home, &real] {
            assert!(
                matches!(recorded_server(spelling), RecordedServer::Matched(_)),
                "{spelling:?}"
            );
        }

        child.kill().expect("stop the stand-in server");
        child.wait().expect("reap the stand-in server");
        assert!(matches!(process_liveness(&record), ProcessLiveness::Exited));
        fs::remove_dir_all(&root).expect("remove test root");
    }

    #[test]
    fn rediscovered_server_pid_mismatch_is_rejected() {
        assert!(ensure_same_server_pid(42, 42).is_ok());
        assert!(ensure_same_server_pid(99, 42).is_err());
    }

    #[test]
    fn wait_until_gone_keeps_waiting_through_unknown_liveness() {
        let mut checks = 0u32;
        let outcome =
            wait_until_gone_with(Duration::from_millis(60), Duration::from_millis(10), || {
                checks += 1;
                if checks < 3 {
                    ProcessLiveness::Unknown
                } else {
                    ProcessLiveness::Exited
                }
            });
        assert!(matches!(outcome, ProcessLiveness::Exited));
        assert!(checks >= 3, "expected retry after unknown, got {checks}");

        let started = Instant::now();
        let mut unknown_checks = 0u32;
        let persistent =
            wait_until_gone_with(Duration::from_millis(40), Duration::from_millis(10), || {
                unknown_checks += 1;
                ProcessLiveness::Unknown
            });
        assert!(matches!(persistent, ProcessLiveness::Unknown));
        assert!(unknown_checks >= 2);
        assert!(started.elapsed() >= Duration::from_millis(35));
    }

    #[test]
    fn only_live_children_that_do_work_keep_the_server() {
        let cases = [
            ("  42 S    /opt/bin/some-local-model chat", true),
            ("  42 Ss   /bin/zsh -l", true),
            ("  42 Z    (some-local-model)", false),
            ("  42 S    /opt/bin/af status --all --watch --events", false),
            ("  42 S    /opt/bin/af scope exec --run r1 -- worker", true),
            ("  43 S    /opt/bin/some-local-model chat", false),
            ("", false),
        ];
        for (listing, working) in cases {
            assert_eq!(lists_worker(listing, 42), working, "{listing}");
        }
    }

    #[test]
    fn only_the_watch_flag_starts_the_watcher() {
        let args = |rest: &[&str]| {
            watched_home(
                ["desk-gpui"]
                    .iter()
                    .chain(rest)
                    .map(OsString::from)
                    .collect::<Vec<_>>()
                    .into_iter(),
            )
        };
        assert_eq!(args(&[WATCH_FLAG, "/tmp/a"]), Some(PathBuf::from("/tmp/a")));
        assert_eq!(args(&[WATCH_FLAG]), None);
        assert_eq!(args(&["--home", "/tmp/a"]), None);
        assert_eq!(args(&[]), None);
    }
}
