use std::collections::{BTreeMap, BTreeSet};
#[cfg(unix)]
use std::io::ErrorKind;
#[cfg(unix)]
use std::process::Stdio;
use std::time::Duration;

const PGID_POLL_INTERVAL: Duration = Duration::from_millis(20);
const OWNER_CHECK_INTERVAL: Duration = Duration::from_millis(100);
#[cfg(unix)]
const KILLED_GROUP_WAIT: Duration = Duration::from_millis(250);

/// Returns `true` only when `pgid` can safely be targeted for `-pgid` process-group signaling.
pub fn is_safe_child_pgid(pgid: u32) -> bool {
    pgid > 1 && pgid <= i32::MAX as u32 && pgid != std::process::id()
}

#[cfg(unix)]
fn signal_process_target(target: &str, signal: &str) -> bool {
    let sig_arg = format!("-{signal}");
    for kill_bin in ["/bin/kill", "/usr/bin/kill"] {
        match std::process::Command::new(kill_bin)
            .args([sig_arg.as_str(), "--", target])
            .env("LC_ALL", "C")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            Ok(status) => return status.success(),
            Err(err) => {
                if err.kind() == ErrorKind::NotFound {
                    continue;
                }
                return false;
            }
        }
    }
    false
}

#[cfg(unix)]
pub fn signal_process_group(pgid: u32, signal: &str) -> bool {
    if !is_safe_child_pgid(pgid) {
        return false;
    }
    let target = format!("-{pgid}");
    signal_process_target(&target, signal)
}

#[cfg(unix)]
pub fn signal_process(pid: u32, signal: &str) -> bool {
    if !is_safe_child_pgid(pid) {
        return false;
    }
    let target = pid.to_string();
    signal_process_target(&target, signal)
}

#[cfg(unix)]
pub fn is_process_group_alive(pgid: u32) -> bool {
    if !is_safe_child_pgid(pgid) {
        return false;
    }
    let target = format!("-{pgid}");
    for kill_bin in ["/bin/kill", "/usr/bin/kill"] {
        match std::process::Command::new(kill_bin)
            .args(["-0", "--", target.as_str()])
            .env("LC_ALL", "C")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
        {
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                return crate::lock::interpret_kill_probe(out.status.success(), &stderr);
            }
            Err(err) => {
                if err.kind() == ErrorKind::NotFound {
                    continue;
                }
                return false;
            }
        }
    }
    false
}

#[cfg(unix)]
async fn finish_reap_process_group_async(pgid: u32, grace: Duration) {
    if !is_safe_child_pgid(pgid) {
        return;
    }
    let deadline = tokio::time::Instant::now() + grace;
    while is_process_group_alive(pgid) && has_running_group_member(pgid).await {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            let _ = signal_process_group(pgid, "KILL");
            return;
        }
        tokio::time::sleep(PGID_POLL_INTERVAL.min(deadline - now)).await;
    }
}

#[cfg(unix)]
fn finish_reap_process_group_blocking(pgid: u32, grace: Duration) {
    if !is_safe_child_pgid(pgid) {
        return;
    }
    let deadline = std::time::Instant::now() + grace;
    while is_process_group_alive(pgid) {
        let now = std::time::Instant::now();
        if now >= deadline {
            let _ = signal_process_group(pgid, "KILL");
            return;
        }
        std::thread::sleep(PGID_POLL_INTERVAL.min(deadline - now));
    }
}

#[cfg(unix)]
pub async fn reap_process_group_async(pgid: u32, grace: Duration) {
    if !is_safe_child_pgid(pgid) || !is_process_group_alive(pgid) {
        return;
    }
    let _ = signal_process_group(pgid, "TERM");
    finish_reap_process_group_async(pgid, grace).await;
}

#[cfg(unix)]
async fn has_running_group_member(pgid: u32) -> bool {
    let group = pgid.to_string();
    for ps_bin in ["/bin/ps", "/usr/bin/ps"] {
        let listed = tokio::process::Command::new(ps_bin)
            .args(["-ax", "-o", "pgid=", "-o", "stat="])
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .await;
        match listed {
            Ok(out) if out.status.success() => {
                return String::from_utf8_lossy(&out.stdout).lines().any(|line| {
                    let mut columns = line.split_whitespace();
                    columns.next() == Some(group.as_str())
                        && columns.next().is_some_and(|stat| !stat.starts_with('Z'))
                });
            }
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            _ => return true,
        }
    }
    true
}

const LSTART_COLUMNS: usize = 5;

#[derive(Debug, Clone)]
pub struct ProcessRow {
    pub pid: u32,
    pub parent: u32,
    pub group: u32,
    pub ended: bool,
    pub started: String,
    pub command: String,
}

fn parse_process_row(line: &str) -> Option<ProcessRow> {
    let mut columns = line.split_whitespace();
    let mut number = || columns.next()?.parse().ok();
    let (pid, parent, group) = (number()?, number()?, number()?);
    let ended = columns.next()?.starts_with('Z');
    Some(ProcessRow {
        pid,
        parent,
        group,
        ended,
        started: columns
            .by_ref()
            .take(LSTART_COLUMNS)
            .collect::<Vec<_>>()
            .join(" "),
        command: columns.collect::<Vec<_>>().join(" "),
    })
}

pub async fn list_processes() -> Option<Vec<ProcessRow>> {
    #[cfg(unix)]
    for ps_bin in ["/bin/ps", "/usr/bin/ps"] {
        let Ok(listed) = tokio::process::Command::new(ps_bin)
            .args(["-ax", "-o", "pid=,ppid=,pgid=,stat=,lstart=,comm="])
            .env("TZ", "UTC")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .await
        else {
            continue;
        };
        return listed.status.success().then(|| {
            String::from_utf8_lossy(&listed.stdout)
                .lines()
                .filter_map(parse_process_row)
                .collect()
        });
    }
    None
}

#[derive(Debug)]
enum RootProcess {
    NotSeen,
    Started(String),
    Ended,
}

#[derive(Debug)]
pub struct DescendantGroups {
    root: u32,
    root_process: RootProcess,
    members: BTreeMap<u32, BTreeSet<(u32, String)>>,
}

impl DescendantGroups {
    pub fn of(root: u32) -> Self {
        Self {
            root,
            root_process: RootProcess::NotSeen,
            members: BTreeMap::new(),
        }
    }

    pub fn root_ended(&mut self) {
        self.root_process = RootProcess::Ended;
    }

    pub async fn refresh(&mut self) -> bool {
        let Some(rows) = list_processes().await else {
            return false;
        };
        self.absorb(&rows);
        true
    }

    fn absorb(&mut self, rows: &[ProcessRow]) {
        let members_of = |group: u32| {
            rows.iter()
                .filter(|row| row.group == group && !row.ended)
                .map(|row| (row.pid, row.started.clone()))
                .collect::<BTreeSet<_>>()
        };
        self.members.retain(|group, known| {
            let now = members_of(*group);
            let still_ours = !known.is_disjoint(&now);
            *known = now;
            still_ours
        });
        let root_now = rows
            .iter()
            .find(|row| row.pid == self.root && !row.ended && is_safe_child_pgid(row.pid));
        match (&self.root_process, root_now) {
            (RootProcess::NotSeen, Some(now)) => {
                self.root_process = RootProcess::Started(now.started.clone());
            }
            (RootProcess::Started(started), Some(now)) if *started == now.started => {}
            _ => {
                self.root_process = RootProcess::Ended;
                return;
            }
        }
        let mut family = BTreeSet::from([self.root]);
        loop {
            let before = family.len();
            let children: Vec<u32> = rows
                .iter()
                .filter(|row| family.contains(&row.parent))
                .map(|row| row.pid)
                .collect();
            family.extend(children);
            if family.len() == before {
                break;
            }
        }
        for row in rows {
            if row.pid == row.group
                && row.pid != self.root
                && family.contains(&row.pid)
                && is_safe_child_pgid(row.group)
            {
                let now = members_of(row.group);
                if !now.is_empty() {
                    self.members.insert(row.group, now);
                }
            }
        }
    }

    fn signal(&self, signal: &str) {
        #[cfg(unix)]
        for group in self.members.keys() {
            let _ = signal_process_group(*group, signal);
        }
        #[cfg(not(unix))]
        let _ = signal;
    }

    pub async fn reap(mut self, hold: Duration, grace: Duration) {
        let started = tokio::time::Instant::now();
        let mut told = false;
        while self.refresh().await && !self.members.is_empty() {
            let waited = started.elapsed();
            if waited >= grace {
                self.signal("KILL");
                return;
            }
            if !told && waited >= hold {
                self.signal("TERM");
                told = true;
            }
            tokio::time::sleep(OWNER_CHECK_INTERVAL.min(grace - waited)).await;
        }
    }
}

#[cfg(unix)]
async fn group_ends_within(pgid: u32, wait: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + wait;
    while has_running_group_member(pgid).await {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return false;
        }
        tokio::time::sleep(PGID_POLL_INTERVAL.min(deadline - now)).await;
    }
    true
}

pub async fn reap_held_process_group(
    leader: &mut tokio::process::Child,
    pgid: u32,
    grace: Duration,
) {
    #[cfg(unix)]
    if is_safe_child_pgid(pgid) {
        for (signal, wait) in [("TERM", grace), ("KILL", KILLED_GROUP_WAIT)] {
            let _ = signal_process_group(pgid, signal);
            if group_ends_within(pgid, wait).await {
                break;
            }
        }
    }
    #[cfg(not(unix))]
    let _ = (pgid, grace);
    let _ = leader.wait().await;
}

pub async fn reap_child_process_group(pgid: Option<u32>, grace: Duration) {
    #[cfg(unix)]
    if let Some(pgid) = pgid {
        reap_process_group_async(pgid, grace).await;
    }
    #[cfg(not(unix))]
    let _ = (pgid, grace);
}

pub struct ProcessGroupGuard {
    pgid: Option<u32>,
    grace: Duration,
}

impl ProcessGroupGuard {
    pub fn new(pgid: Option<u32>, grace: Duration) -> Self {
        Self {
            pgid: pgid.filter(|&id| is_safe_child_pgid(id)),
            grace,
        }
    }

    pub fn disarm(&mut self) {
        self.pgid = None;
    }
}

impl Drop for ProcessGroupGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(pgid) = self.pgid.take() {
            let grace = self.grace;
            let _ = signal_process_group(pgid, "TERM");
            if is_process_group_alive(pgid) {
                if let Ok(handle) = tokio::runtime::Handle::try_current() {
                    handle.spawn(async move {
                        finish_reap_process_group_async(pgid, grace).await;
                    });
                } else {
                    let _ = std::thread::Builder::new()
                        .name("af-pgid-reap".to_string())
                        .spawn(move || finish_reap_process_group_blocking(pgid, grace));
                }
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::{DescendantGroups, parse_process_row};

    #[test]
    fn keeps_only_groups_that_still_hold_a_process_seen_under_the_root() {
        let mut groups = DescendantGroups::of(900);
        let mut owned_after = |listing: &str| {
            let rows: Vec<_> = listing.lines().filter_map(parse_process_row).collect();
            groups.absorb(&rows);
            groups.members.keys().copied().collect::<Vec<_>>()
        };
        let running = "900 1 900 S mon 1\n901 900 900 S mon 1\n902 901 902 S mon 2\n\
            903 902 902 S mon 3\n905 901 905 S mon 4\n904 1 904 S mon 1\n";
        assert_eq!(owned_after(running), [902, 905]);
        let root_gone = "903 1 902 S mon 3\n905 1 905 S tue 9\n904 1 904 S mon 1\n";
        assert_eq!(owned_after(root_gone), [902]);
        let numbers_reused = "900 1 900 S tue 9\n906 900 906 S tue 9\n902 1 902 S tue 9\n";
        assert!(owned_after(numbers_reused).is_empty());
    }

    #[test]
    fn a_root_that_ended_before_it_was_seen_is_not_taken_from_a_reused_number() {
        let reused = "900 1 900 S tue 9\n906 900 906 S tue 9\n";
        let rows: Vec<_> = reused.lines().filter_map(parse_process_row).collect();
        let mut groups = DescendantGroups::of(900);
        groups.root_ended();
        groups.absorb(&rows);
        assert!(groups.members.is_empty());
    }
}
