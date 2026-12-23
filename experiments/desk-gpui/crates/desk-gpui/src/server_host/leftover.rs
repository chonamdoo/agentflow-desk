use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use desk_protocol::{
    BotMessagePhase, DeskClient, DeskError, DiscoveredDesk, SessionStatus, Snapshot,
    discover_local_desk,
};

use super::{
    DesktopBackendRecord, ManagedDeskServer, RECOVERY_POLL_INTERVAL, SHUTDOWN_GRACE_PERIOD,
    SIGKILL_REAP_TIMEOUT, cleanup_recovered_locks, inspect_process, read_desktop_backend_record,
    send_signal_to_child, verify_backend_identity,
};

const WATCH_FLAG: &str = "--watch-leftover-server";
const WATCH_INTERVAL: Duration = Duration::from_secs(2);
const IDLE_CHECKS_BEFORE_STOP: u32 = 2;
const ACTIVITY_TIMEOUT: Duration = Duration::from_secs(5);
const ADOPTED_CHECK_INTERVAL: Duration = Duration::from_secs(2);
const RECENT_BOT_MESSAGES: usize = 20;
const OWNER_LOCK: &str = "owner.lock";
const STARTUP_LOCK: &str = "startup.lock";
const STARTUP_LOCK_WAIT: Duration = Duration::from_secs(30);
const AF_BOARD_WATCH: [&str; 3] = ["status", "--all", "--watch"];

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
        !is_running(&self.record)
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
    let record = recorded_server(home).filter(|record| record.pid == discovered.server_pid)?;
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

pub(super) fn recorded_server(home: &Path) -> Option<DesktopBackendRecord> {
    let record = read_desktop_backend_record(home)?;
    let live = inspect_process(record.pid);
    verify_backend_identity(&record, home, live.as_ref()).then_some(record)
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
    let Some(record) = recorded_server(home) else {
        return Ok(());
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut idle_checks = 0;
    loop {
        thread::sleep(WATCH_INTERVAL);
        if !is_running(&record) {
            return Ok(());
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

fn is_running(record: &DesktopBackendRecord) -> bool {
    let live = inspect_process(record.pid);
    verify_backend_identity(record, &record.home, live.as_ref())
}

fn stop_server(record: &DesktopBackendRecord, grace_period: Duration) {
    for (signal, limit) in [("-TERM", grace_period), ("-KILL", SIGKILL_REAP_TIMEOUT)] {
        if is_running(record) {
            send_signal_to_child(record.pid, signal, true);
        }
        if wait_until_gone(record, limit) {
            cleanup_recovered_locks(&record.home, record.pid);
            return;
        }
    }
}

fn wait_until_gone(record: &DesktopBackendRecord, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while is_running(record) {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(RECOVERY_POLL_INTERVAL);
    }
    true
}

async fn has_work_or_is_unknown(home: &Path, server_pid: u32) -> bool {
    match tokio::time::timeout(ACTIVITY_TIMEOUT, has_work(home, server_pid)).await {
        Ok(Ok(working)) => working,
        Ok(Err(_)) | Err(_) => true,
    }
}

async fn has_work(home: &Path, server_pid: u32) -> Result<bool> {
    if lists_worker(&process_listing()?, server_pid) {
        return Ok(true);
    }
    let client = DeskClient::new(discover_local_desk(Some(home)).await?.config)?;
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
    for bot in bots {
        let recent = client
            .list_bot_messages_page(&bot.bot_id, None, None, RECENT_BOT_MESSAGES)
            .await?;
        if recent.messages.iter().any(|message| {
            matches!(
                message.phase,
                BotMessagePhase::Pending | BotMessagePhase::Pass1 | BotMessagePhase::Pass2
            )
        }) {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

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
