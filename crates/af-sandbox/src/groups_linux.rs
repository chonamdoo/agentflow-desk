use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rustix::process::{Pid, PidfdFlags, Signal, getpgrp, pidfd_open, pidfd_send_signal};

use super::{
    GroupKeeperIdentity, GroupMember, GroupScan, ProcessGroup, ProcessOrigin, check_deadline,
};
use crate::supervise::{
    ProcStat, ProcessIdentity, close_inherited_fds_except_lease, list_proc_stats,
    proc_stat_checked, proc_stat_of,
};

pub(crate) struct GroupKeeper {
    pid: libc::pid_t,
    pidfd: Option<OwnedFd>,
    pub(crate) retained: bool,
}

impl GroupKeeper {
    pub(crate) fn start(
        leader: ProcessIdentity,
        worker_confirmation: RawFd,
        deadline: Instant,
    ) -> io::Result<(Self, GroupKeeperIdentity)> {
        check_deadline(deadline)?;
        let mut random = [0_u8; 12];
        // SAFETY: random은 지정한 길이만큼 쓸 수 있다.
        if unsafe { libc::getrandom(random.as_mut_ptr().cast(), random.len(), 0) }
            != random.len() as isize
        {
            return Err(io::Error::other(
                "cannot generate worker group keeper identity",
            ));
        }
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut name = *b"af-            \0";
        for (slot, byte) in name[3..15].iter_mut().zip(random) {
            *slot = alphabet[usize::from(byte & 63)];
        }
        let pgid = i32::try_from(leader.pgid).map_err(io::Error::other)?;
        // SAFETY: 자식은 시스템 호출과 async-signal-safe libc 함수만 사용한다.
        // lease를 제외한 상속 fd를 모두 닫고 호출 지점으로 돌아오지 않는다.
        let pid = unsafe { libc::fork() };
        if pid == 0 {
            // SAFETY: fork의 자식에서만 상속된 확인 파이프와 검증된 PGID를 넘긴다.
            unsafe { keeper_main(worker_confirmation, pgid, &name) }
        }
        if pid < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut keeper = Self {
            pid,
            pidfd: None,
            retained: false,
        };
        let raw_pid = Pid::from_raw(pid).expect("positive fork result");
        keeper.pidfd = Some(pidfd_open(raw_pid, PidfdFlags::empty())?);
        loop {
            check_deadline(deadline)?;
            let (Some(stat), Some(leader_stat)) = (
                proc_stat_checked(pid as u32)?,
                proc_stat_checked(leader.pid)?,
            ) else {
                return Err(io::Error::other(
                    "worker group keeper or leader disappeared",
                ));
            };
            if stat.ppid != std::process::id()
                || !live(&leader_stat)
                || leader_stat.pgrp != leader.pgid
                || leader_stat.start_time != leader.start_time
                || !keeper.live()
            {
                return Err(io::Error::other(
                    "cannot verify worker group keeper membership",
                ));
            }
            if stat.pgrp == leader.pgid
                && stat.sid == leader_stat.sid
                && stat.start_time >= leader.start_time
            {
                return Ok((
                    keeper,
                    GroupKeeperIdentity {
                        pid: pid as u32,
                        start_time: stat.start_time,
                        name: name[..15].try_into().expect("keeper name width"),
                    },
                ));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    pub(crate) fn live(&self) -> bool {
        self.pidfd.as_ref().is_some_and(pidfd_live)
    }
}

impl Drop for GroupKeeper {
    fn drop(&mut self) {
        if !self.retained
            && let Some(pidfd) = &self.pidfd
        {
            let _ = pidfd_send_signal(pidfd, Signal::KILL);
        }
        let deadline = Instant::now() + Duration::from_millis(100);
        loop {
            // SAFETY: 직접 생성한 자식만 기다린다.
            let result = unsafe { libc::waitpid(self.pid, std::ptr::null_mut(), libc::WNOHANG) };
            if result > 0
                || (result < 0 && io::Error::last_os_error().raw_os_error() != Some(libc::EINTR))
                || Instant::now() >= deadline
            {
                return;
            }
            if self.retained && self.live() {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

unsafe fn keeper_main(socket: libc::c_int, pgid: libc::pid_t, name: &[u8; 16]) -> ! {
    let mut signals = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
    let mut commit = 0_u8;
    // SAFETY: lease만 열어 둔다. keeper는 exec하거나 그룹을 옮기지 않는다.
    unsafe {
        if libc::sigfillset(signals.as_mut_ptr()) != 0
            || libc::sigprocmask(libc::SIG_SETMASK, signals.as_ptr(), std::ptr::null_mut()) != 0
            || (socket != 3 && libc::dup3(socket, 3, libc::O_CLOEXEC) < 0)
            || close_inherited_fds_except_lease().is_err()
            || libc::chdir(c"/".as_ptr()) != 0
            || libc::prctl(libc::PR_SET_NAME, name.as_ptr(), 0, 0, 0) != 0
            || libc::setpgid(0, pgid) != 0
            || libc::read(3, (&raw mut commit).cast(), 1) != 1
            || commit != 1
        {
            libc::_exit(1);
        }
        libc::close(3);
        loop {
            libc::pause();
        }
    }
}

pub struct ProcessTable {
    stats: HashMap<u32, ProcStat>,
}

impl ProcessTable {
    pub fn read(deadline: Instant) -> io::Result<Self> {
        let stats = list_proc_stats(deadline)?
            .into_iter()
            .map(|stat| (stat.pid, stat))
            .collect();
        Ok(Self { stats })
    }

    pub fn group_members(
        &self,
        group: ProcessGroup<'_>,
        deadline: Instant,
    ) -> io::Result<GroupScan> {
        if !valid_group(group) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid worker group",
            ));
        }
        let keeper = match verified_group_keeper(group) {
            Ok(keeper) => keeper,
            Err(_) => {
                return Ok(GroupScan {
                    uncertain: true,
                    ..GroupScan::default()
                });
            }
        };
        self.group_members_with(
            group,
            deadline,
            proc_stat_checked,
            |pid| group.origin.launch.is_some() && has_origin(pid, group.origin),
            || keeper.as_ref().is_some_and(pidfd_live),
        )
    }

    fn group_members_with(
        &self,
        group: ProcessGroup<'_>,
        deadline: Instant,
        read_stat: impl Fn(u32) -> io::Result<Option<ProcStat>>,
        has_member_origin: impl Fn(u32) -> bool,
        keeper_live: impl Fn() -> bool,
    ) -> io::Result<GroupScan> {
        let mut scan = GroupScan::default();
        let first_leader = match read_stat(group.pgid) {
            Ok(leader) => leader,
            Err(_) => {
                return Ok(GroupScan {
                    uncertain: true,
                    ..GroupScan::default()
                });
            }
        };
        let conflicting_leader = first_leader.is_some_and(|leader| !matches_leader(group, &leader));
        let mut candidates: HashSet<_> = group
            .witnessed_members
            .iter()
            .map(|&(pid, _)| pid)
            .collect();
        if !conflicting_leader {
            candidates.insert(group.pgid);
            candidates.extend(
                self.stats
                    .values()
                    .filter(|stat| is_group_member(group, stat))
                    .map(|stat| stat.pid),
            );
        }
        for pid in candidates {
            check_deadline(deadline)?;
            let current = if pid == group.pgid {
                first_leader
            } else {
                match read_stat(pid) {
                    Ok(stat) => stat,
                    Err(_) => {
                        scan.uncertain = true;
                        continue;
                    }
                }
            };
            let Some(current) = current else {
                continue;
            };
            if conflicting_leader || !is_group_member(group, &current) {
                continue;
            }
            let witnessed = has_member_witness(group, &current);
            if pid != group.pgid && !witnessed {
                let Some(observed) = self.stats.get(&pid) else {
                    scan.uncertain = true;
                    continue;
                };
                if observed.start_time != current.start_time || !is_group_member(group, observed) {
                    scan.uncertain = true;
                    continue;
                }
            }
            if keeper_live() && group.keeper.is_some_and(|keeper| keeper.pid == current.pid) {
                continue;
            }
            let leader = if pid == group.pgid {
                Some(current)
            } else {
                match read_stat(group.pgid) {
                    Ok(leader) => leader,
                    Err(_) => {
                        scan.uncertain = true;
                        continue;
                    }
                }
            };
            if leader.is_some_and(|leader| !matches_leader(group, &leader)) {
                continue;
            }
            let verified = if group.keeper.is_some() {
                original_leader_live(group, leader.as_ref()) || keeper_live() || witnessed
            } else if leader.is_some() || witnessed {
                true
            } else {
                group.sid.is_some()
                    && (matches!(
                        descends_from_supervisor(group, current, deadline, &read_stat),
                        Ok(true)
                    ) || has_member_origin(pid))
            };
            if verified {
                scan.members.push(GroupMember {
                    pid: current.pid,
                    start_time: current.start_time,
                    stopped: matches!(current.state, 'T' | 't'),
                    observed_leader: leader.is_some(),
                });
            } else {
                scan.uncertain = true;
            }
        }
        scan.keeper_live = keeper_live();
        check_deadline(deadline)?;
        Ok(scan)
    }

    pub fn worktree_descendants(
        &self,
        roots: &[PathBuf],
        child: (u32, u64),
        supervisor: (u32, u64),
        origin: ProcessOrigin<'_>,
        deadline: Instant,
    ) -> io::Result<Vec<(u32, u64)>> {
        if roots.is_empty() || child.0 <= 1 || child.1 == 0 {
            return Ok(Vec::new());
        }
        let mut canonical_roots = Vec::with_capacity(roots.len());
        for root in roots {
            check_deadline(deadline)?;
            canonical_roots.push(fs::canonicalize(root).unwrap_or_else(|_| root.clone()));
        }

        let mut protected = HashSet::from([supervisor.0]);
        let mut pid = std::process::id();
        while pid > 1 && protected.insert(pid) {
            let Some(stat) = self.stats.get(&pid) else {
                break;
            };
            pid = stat.ppid;
        }
        let matches_stamp = |(pid, start_time)| {
            self.stats
                .get(&pid)
                .is_some_and(|st| st.start_time == start_time)
        };
        let child_known = matches_stamp(child);
        let supervisor_known = origin.launch.is_none() && matches_stamp(supervisor);

        let mut descendants = Vec::new();
        for stat in self.stats.values() {
            check_deadline(deadline)?;
            if !live(stat) || protected.contains(&stat.pid) || stat.start_time < child.1 {
                continue;
            }
            let Ok(cwd) = fs::read_link(format!("/proc/{}/cwd", stat.pid)) else {
                continue;
            };
            let cwd = cwd
                .to_str()
                .and_then(|path| path.strip_suffix(" (deleted)"))
                .map_or(cwd.as_path(), std::path::Path::new);
            if !canonical_roots.iter().any(|root| cwd.starts_with(root)) {
                continue;
            }
            let mut descendant = has_origin(stat.pid, origin);
            let mut current = stat;
            for _ in 0..64 {
                if descendant {
                    break;
                }
                if (child_known && current.pid == child.0)
                    || (supervisor_known && current.ppid == supervisor.0)
                {
                    descendant = true;
                    break;
                }
                let Some(parent) = self.stats.get(&current.ppid) else {
                    break;
                };
                if parent.pid <= 1
                    || parent.pid == current.pid
                    || parent.start_time > current.start_time
                {
                    break;
                }
                current = parent;
            }
            if descendant {
                descendants.push((stat.pid, stat.start_time));
            }
        }
        Ok(descendants)
    }
}

fn descends_from_supervisor(
    group: ProcessGroup<'_>,
    mut current: ProcStat,
    deadline: Instant,
    read_stat: impl Fn(u32) -> io::Result<Option<ProcStat>>,
) -> io::Result<bool> {
    let Some((pid, start_time)) = group.supervisor else {
        return Ok(false);
    };
    for _ in 0..64 {
        check_deadline(deadline)?;
        if current.ppid <= 1 || current.ppid == current.pid {
            break;
        }
        let Some(parent) = read_stat(current.ppid)? else {
            break;
        };
        if !live(&parent) || parent.start_time > current.start_time {
            break;
        }
        if parent.pid == pid {
            return Ok(parent.start_time == start_time);
        }
        if parent.start_time < group.leader_start_time {
            break;
        }
        current = parent;
    }
    Ok(false)
}

fn live(stat: &ProcStat) -> bool {
    stat.live()
}

fn has_origin(pid: u32, origin: ProcessOrigin<'_>) -> bool {
    fs::read(format!("/proc/{pid}/environ")).is_ok_and(|env| {
        let contains = |key: &[u8], value: &str| {
            env.split(|byte| *byte == 0)
                .any(|entry| entry.strip_prefix(key) == Some(value.as_bytes()))
        };
        match origin.launch {
            Some(launch) => contains(b"AF_SCOPE_ORIGIN=", launch),
            None => contains(b"AF_RUN=", origin.run) && contains(b"AF_SCOPE_LEAF=", origin.leaf),
        }
    })
}

fn valid_group(group: ProcessGroup<'_>) -> bool {
    group.pgid > 1
        && group.leader_start_time > 0
        && i32::try_from(group.pgid).is_ok_and(|pid| pid != getpgrp().as_raw_nonzero().get())
}

fn matches_leader(group: ProcessGroup<'_>, leader: &ProcStat) -> bool {
    leader.pid == group.pgid
        && leader.start_time == group.leader_start_time
        && leader.pgrp == group.pgid
        && group.sid.is_none_or(|sid| sid == leader.sid)
}

fn original_leader_live(group: ProcessGroup<'_>, leader: Option<&ProcStat>) -> bool {
    group.sid.is_some()
        && leader.is_some_and(|leader| live(leader) && matches_leader(group, leader))
}

fn is_group_member(group: ProcessGroup<'_>, stat: &ProcStat) -> bool {
    stat.pgrp == group.pgid
        && stat.start_time >= group.leader_start_time
        && group.sid.is_none_or(|sid| sid == stat.sid)
        && live(stat)
}

fn has_member_witness(group: ProcessGroup<'_>, stat: &ProcStat) -> bool {
    group.sid.is_some()
        && group
            .witnessed_members
            .contains(&(stat.pid, stat.start_time))
}

fn open_verified_pid(pid: u32, start_time: u64) -> Option<(OwnedFd, ProcStat)> {
    if pid <= 1 || pid == std::process::id() || start_time == 0 {
        return None;
    }
    let fd = pidfd_open(
        Pid::from_raw(i32::try_from(pid).ok()?)?,
        PidfdFlags::empty(),
    )
    .ok()?;
    let stat = proc_stat_of(pid)?;
    (stat.start_time == start_time && live(&stat)).then_some((fd, stat))
}

fn pidfd_live(fd: &OwnedFd) -> bool {
    let mut poll = libc::pollfd {
        fd: fd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        // SAFETY: poll을 초기화했고 호출이 끝날 때까지 살아 있다.
        let ready = unsafe { libc::poll(&mut poll, 1, 0) };
        if ready >= 0 || io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
            return ready == 0;
        }
    }
}

fn verified_group_keeper(group: ProcessGroup<'_>) -> io::Result<Option<OwnedFd>> {
    let Some(keeper) = group.keeper else {
        return Ok(None);
    };
    let Some(stat) = proc_stat_checked(keeper.pid)? else {
        return Ok(None);
    };
    if keeper.pid == group.pgid
        || group.sid.is_none()
        || !is_group_member(group, &stat)
        || stat.start_time != keeper.start_time
    {
        return Ok(None);
    }
    let Some((fd, stat)) = open_verified_pid(keeper.pid, keeper.start_time) else {
        if !proc_stat_checked(keeper.pid)?.is_some_and(|stat| {
            stat.start_time == keeper.start_time && is_group_member(group, &stat)
        }) {
            return Ok(None);
        }
        return Err(io::Error::other("cannot pin worker group keeper"));
    };
    if !is_group_member(group, &stat) {
        return Ok(None);
    }
    let name = fs::read(format!("/proc/{}/comm", keeper.pid));
    if !pidfd_live(&fd) {
        return Ok(None);
    }
    if name?.strip_suffix(b"\n") != Some(keeper.name.as_slice()) {
        return Err(io::Error::other("cannot verify worker group keeper name"));
    }
    Ok(Some(fd))
}

pub fn retire_group_keeper(group: ProcessGroup<'_>, deadline: Instant) -> io::Result<bool> {
    retire_group_keeper_if(group, deadline, || Ok(true))
}

pub fn retire_group_keeper_if(
    group: ProcessGroup<'_>,
    deadline: Instant,
    members_absent: impl Fn() -> io::Result<bool>,
) -> io::Result<bool> {
    if !valid_group(group) {
        return Err(io::Error::other("invalid worker group"));
    }
    check_deadline(deadline)?;
    let Some(keeper) = verified_group_keeper(group)? else {
        return Ok(false);
    };
    // 스캔 도중 멤버가 fork하고 종료해도 새 멤버를 놓치지 않도록 재검증한다.
    loop {
        check_deadline(deadline)?;
        let before = fork_count()?;
        if list_proc_stats(deadline)?.iter().any(|stat| {
            stat.pgrp == group.pgid
                && live(stat)
                && group.keeper.is_none_or(|keeper| stat.pid != keeper.pid)
        }) || !members_absent()?
        {
            return Ok(false);
        }
        for &(pid, start_time) in group.witnessed_members {
            check_deadline(deadline)?;
            if proc_stat_checked(pid)?
                .is_some_and(|stat| stat.start_time == start_time && is_group_member(group, &stat))
            {
                return Ok(false);
            }
        }
        if before == fork_count()? {
            break;
        }
    }
    check_deadline(deadline)?;
    match pidfd_send_signal(&keeper, Signal::KILL) {
        Ok(()) => (),
        Err(rustix::io::Errno::SRCH) => return Ok(false),
        Err(error) => return Err(error.into()),
    }
    while pidfd_live(&keeper) {
        if Instant::now() >= deadline {
            return Ok(false);
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    Ok(true)
}

fn fork_count() -> io::Result<u64> {
    fs::read_to_string("/proc/stat")?
        .lines()
        .find_map(|line| line.strip_prefix("processes "))
        .and_then(|count| count.parse().ok())
        .ok_or_else(|| io::Error::other("cannot read kernel fork count"))
}

pub struct PinnedProcess(OwnedFd);

impl PinnedProcess {
    pub fn live(&self) -> bool {
        pidfd_live(&self.0)
    }

    pub fn signal(&self, signal: Signal, deadline: Instant) -> bool {
        check_deadline(deadline).is_ok() && pidfd_send_signal(&self.0, signal).is_ok()
    }
}

pub fn process_stamp_live(pid: u32, start_time: u64) -> io::Result<bool> {
    Ok(proc_stat_checked(pid)?.is_some_and(|stat| stat.start_time == start_time && stat.live()))
}

pub fn pin_verified_pid(pid: u32, start_time: u64) -> Option<PinnedProcess> {
    open_verified_pid(pid, start_time).map(|(fd, _)| PinnedProcess(fd))
}

pub fn signal_verified_pid(pid: u32, start_time: u64, sig: Signal, deadline: Instant) -> bool {
    pin_verified_pid(pid, start_time).is_some_and(|pinned| pinned.signal(sig, deadline))
}

pub fn pin_group_member(group: ProcessGroup<'_>, member: GroupMember) -> Option<PinnedProcess> {
    if !valid_group(group) {
        return None;
    }
    let (fd, stat) = open_verified_pid(member.pid, member.start_time)?;
    let leader = proc_stat_checked(group.pgid).ok()?;
    if !is_group_member(group, &stat)
        || leader.is_some_and(|leader| !matches_leader(group, &leader))
    {
        return None;
    }
    let verified = if group.keeper.is_some() {
        original_leader_live(group, leader.as_ref())
            || verified_group_keeper(group)
                .is_ok_and(|keeper| keeper.is_some() || has_member_witness(group, &stat))
    } else {
        !member.observed_leader || leader.is_some()
    };
    verified.then_some(PinnedProcess(fd))
}

pub fn signal_group_member(
    group: ProcessGroup<'_>,
    member: GroupMember,
    sig: Signal,
    deadline: Instant,
) -> bool {
    pin_group_member(group, member).is_some_and(|pinned| pinned.signal(sig, deadline))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::time::Duration;

    use super::*;

    const MEMBER: ProcStat = ProcStat {
        pid: 31,
        ppid: 1,
        state: 'S',
        pgrp: 29,
        sid: 23,
        start_time: 102,
    };

    fn scan_after_supervisor_death(
        leader: Option<ProcStat>,
        witnessed_members: &BTreeSet<(u32, u64)>,
        keeper_live: Option<bool>,
    ) -> GroupScan {
        let keeper = GroupKeeperIdentity {
            pid: 30,
            start_time: 101,
            name: *b"af-example12345",
        };
        let mut stats = HashMap::from([(MEMBER.pid, MEMBER)]);
        if keeper_live == Some(true) {
            stats.insert(
                keeper.pid,
                ProcStat {
                    pid: keeper.pid,
                    start_time: keeper.start_time,
                    ..MEMBER
                },
            );
        }
        if let Some(leader) = leader {
            stats.insert(leader.pid, leader);
        }
        let table = ProcessTable { stats };
        table
            .group_members_with(
                ProcessGroup {
                    pgid: MEMBER.pgrp,
                    sid: Some(MEMBER.sid),
                    leader_start_time: 100,
                    supervisor: Some((28, 99)),
                    keeper: keeper_live.map(|_| keeper),
                    origin: ProcessOrigin {
                        launch: Some("launch"),
                        run: "run",
                        leaf: "worker",
                    },
                    witnessed_members,
                },
                Instant::now() + Duration::from_secs(1),
                |pid| Ok(table.stats.get(&pid).copied()),
                |_| false,
                || keeper_live == Some(true),
            )
            .unwrap()
    }

    #[test]
    fn owned_member_without_a_checkpoint_after_early_death_remains_pending() {
        let scan = scan_after_supervisor_death(None, &BTreeSet::new(), Some(false));
        assert!(scan.members.is_empty());
        assert!(scan.uncertain);

        let witnessed = BTreeSet::from([(MEMBER.pid, MEMBER.start_time)]);
        for keeper in [None, Some(false)] {
            let scan = scan_after_supervisor_death(None, &witnessed, keeper);
            assert!(!scan.keeper_live);
            assert!(!scan.uncertain);
            assert_eq!(scan.members.len(), 1);
            assert_eq!(scan.members[0].pid, MEMBER.pid);
            assert_eq!(scan.members[0].start_time, MEMBER.start_time);
        }
    }

    #[test]
    fn keeper_recovers_an_unwitnessed_member_without_targeting_itself() {
        let scan = scan_after_supervisor_death(None, &BTreeSet::new(), Some(true));
        assert!(scan.keeper_live);
        assert!(!scan.uncertain);
        assert_eq!(scan.members.len(), 1);
        assert_eq!(scan.members[0].pid, MEMBER.pid);
        assert!(!scan.members[0].observed_leader);
    }

    #[test]
    fn missing_snapshot_checks_each_witness_without_losing_verified_siblings() {
        let sibling = ProcStat { pid: 32, ..MEMBER };
        let witnesses = BTreeSet::from([
            (MEMBER.pid, MEMBER.start_time),
            (sibling.pid, sibling.start_time),
        ]);
        let table = ProcessTable {
            stats: HashMap::new(),
        };
        let group = ProcessGroup {
            pgid: MEMBER.pgrp,
            sid: Some(MEMBER.sid),
            leader_start_time: 100,
            supervisor: None,
            keeper: None,
            origin: ProcessOrigin {
                launch: None,
                run: "run",
                leaf: "worker",
            },
            witnessed_members: &witnesses,
        };
        for error in [
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::InvalidData,
            io::ErrorKind::NotFound,
        ] {
            let scan = table
                .group_members_with(
                    group,
                    Instant::now() + Duration::from_secs(1),
                    |pid| match pid {
                        pid if pid == MEMBER.pid => Err(error.into()),
                        pid if pid == sibling.pid => Ok(Some(sibling)),
                        _ => Ok(None),
                    },
                    |_| false,
                    || false,
                )
                .unwrap();
            assert!(scan.uncertain);
            assert_eq!(
                scan.members.iter().map(|m| m.pid).collect::<Vec<_>>(),
                [sibling.pid]
            );
        }

        for member in [
            None,
            Some(ProcStat {
                start_time: MEMBER.start_time + 1,
                pgrp: 33,
                ..MEMBER
            }),
        ] {
            let scan = table
                .group_members_with(
                    group,
                    Instant::now() + Duration::from_secs(1),
                    |pid| Ok((pid == MEMBER.pid).then_some(member).flatten()),
                    |_| false,
                    || false,
                )
                .unwrap();
            assert!(!scan.uncertain);
            assert!(scan.members.is_empty());
        }
    }

    #[test]
    fn recycled_group_with_or_without_a_leader_is_excluded_from_signal_targets() {
        let recycled_leader = ProcStat {
            pid: MEMBER.pgrp,
            ppid: 28,
            start_time: 101,
            ..MEMBER
        };
        let witnessed = BTreeSet::from([(MEMBER.pid, MEMBER.start_time)]);
        let scan = scan_after_supervisor_death(Some(recycled_leader), &witnessed, Some(false));
        assert!(scan.members.is_empty());
        assert!(!scan.uncertain);

        let stale_witness = BTreeSet::from([(MEMBER.pid, 100)]);
        let scan = scan_after_supervisor_death(None, &stale_witness, Some(false));
        assert!(scan.members.is_empty());
        assert!(scan.uncertain);
    }
}
