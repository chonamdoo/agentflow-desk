use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

#[repr(C)]
#[derive(Copy, Clone)]
pub struct proc_fdinfo {
    pub proc_fd: i32,
    pub proc_fdtype: u32,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub struct vinfo_stat {
    pub vst_dev: u32,
    pub vst_mode: u16,
    pub vst_nlink: u16,
    pub vst_ino: u64,
    pub vst_uid: libc::uid_t,
    pub vst_gid: libc::gid_t,
    pub vst_atime: i64,
    pub vst_atimensec: i64,
    pub vst_mtime: i64,
    pub vst_mtimensec: i64,
    pub vst_ctime: i64,
    pub vst_ctimensec: i64,
    pub vst_birthtime: i64,
    pub vst_birthtimensec: i64,
    pub vst_size: libc::off_t,
    pub vst_blocks: i64,
    pub vst_blksize: i32,
    pub vst_flags: u32,
    pub vst_gen: u32,
    pub vst_rdev: u32,
    pub vst_qspare: [i64; 2],
}

#[repr(C)]
#[derive(Copy, Clone)]
pub struct vnode_info {
    pub vi_stat: vinfo_stat,
    pub vi_type: libc::c_int,
    pub vi_pad: libc::c_int,
    pub vi_fsid: libc::fsid_t,
}

#[repr(C)]
pub struct vnode_info_path {
    pub vip_vi: vnode_info,
    pub vip_path: [libc::c_char; 1024],
}

#[repr(C)]
pub struct proc_vnodepathinfo {
    pub pvi_cdir: vnode_info_path,
    pub pvi_rdir: vnode_info_path,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub struct proc_fileinfo {
    pub fi_openflags: u32,
    pub fi_status: u32,
    pub fi_offset: libc::off_t,
    pub fi_type: i32,
    pub fi_guardflags: u32,
}

#[repr(C)]
pub struct vnode_fdinfowithpath {
    pub pfi: proc_fileinfo,
    pub pvip: vnode_info_path,
}

const PROC_ALL_PIDS: u32 = 1;
const PROC_PGRP_ONLY: u32 = 2;
const PROC_PIDT_BSDINFOWITHUNIQID: libc::c_int = 18;
const PROC_PIDTBSDINFO: libc::c_int = 3;
const PROC_PIDTBSDINFO_INCLUDE_ZOMBIES: u64 = 1;
const PROC_PIDVNODEPATHINFO: libc::c_int = 9;
const PROC_PIDLISTFDS: libc::c_int = 1;
const PROC_PIDFDVNODEPATHINFO: libc::c_int = 2;
const PROX_FDTYPE_VNODE: u32 = 1;
const SZOMB: u32 = 5;
const SSTOP: u32 = 4;
const TERM_GRACE: Duration = Duration::from_secs(2);
const SIGNAL_POLL_INTERVAL: Duration = Duration::from_millis(25);

#[repr(C)]
struct ProcessInfo {
    bsd: libc::proc_bsdinfo,
    executable_uuid: [u8; 16],
    unique_id: u64,
    parent_unique_id: u64,
    pid_version: i32,
    original_parent_pid_version: i32,
    reserved: [u64; 2],
}

#[repr(C)]
struct AuditToken([u32; 8]);

type SignalWithAuditToken = unsafe extern "C" fn(*mut AuditToken, libc::c_int) -> libc::c_int;

unsafe extern "C" {
    fn proc_listpids(
        type_: u32,
        typeinfo: u32,
        buffer: *mut libc::c_void,
        buffersize: libc::c_int,
    ) -> libc::c_int;
    fn proc_pidinfo(
        pid: libc::pid_t,
        flavor: libc::c_int,
        arg: u64,
        buffer: *mut libc::c_void,
        buffersize: libc::c_int,
    ) -> libc::c_int;
    fn proc_pidfdinfo(
        pid: libc::pid_t,
        fd: libc::c_int,
        flavor: libc::c_int,
        buffer: *mut libc::c_void,
        buffersize: libc::c_int,
    ) -> libc::c_int;
}

fn list_pids(kind: u32, filter: u32) -> io::Result<Vec<libc::pid_t>> {
    // SAFETY: A null buffer and zero length request only the required byte count.
    let needed = unsafe { proc_listpids(kind, filter, std::ptr::null_mut(), 0) };
    let pid_size = std::mem::size_of::<libc::pid_t>();
    let mut capacity = (usize::try_from(needed).unwrap_or(0) / pid_size).max(64) + 64;
    loop {
        let bytes = libc::c_int::try_from(capacity * pid_size).map_err(io::Error::other)?;
        let mut pids = vec![0; capacity];
        // SAFETY: errno is thread-local and pids contains exactly bytes writable bytes.
        let n = unsafe {
            *libc::__error() = 0;
            proc_listpids(kind, filter, pids.as_mut_ptr().cast(), bytes)
        };
        let error = io::Error::last_os_error();
        if n < 0 || (n == 0 && (kind == PROC_ALL_PIDS || error.raw_os_error() != Some(0))) {
            return Err(error);
        }
        if n < bytes {
            let read = n as usize;
            if !read.is_multiple_of(pid_size) {
                return Err(io::Error::other("incomplete PID list entry"));
            }
            pids.truncate(read / pid_size);
            pids.retain(|&pid| pid > 0);
            return Ok(pids);
        }
        capacity *= 2;
    }
}

pub fn proc_list_all_pids() -> io::Result<Vec<libc::pid_t>> {
    list_pids(PROC_ALL_PIDS, 0)
}

fn process_info(pid: libc::pid_t) -> Option<ProcessInfo> {
    let mut info = std::mem::MaybeUninit::<ProcessInfo>::uninit();
    let size = std::mem::size_of::<ProcessInfo>() as libc::c_int;
    // SAFETY: The buffer is aligned and writable for one ProcessInfo of the supplied size.
    let got = unsafe {
        proc_pidinfo(
            pid,
            PROC_PIDT_BSDINFOWITHUNIQID,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    // SAFETY: An exact-size reply initializes the entire ProcessInfo.
    (got == size).then(|| unsafe { info.assume_init() })
}

pub fn child_unique_id(pid: libc::pid_t, start: u64) -> Option<u64> {
    let info = process_info(pid)?;
    (bsdinfo_start_time(&info.bsd) == start).then_some(info.unique_id)
}

pub fn proc_bsdinfo(pid: libc::pid_t) -> Option<libc::proc_bsdinfo> {
    query_bsdinfo(pid, 0)
}

fn query_bsdinfo(pid: libc::pid_t, arg: u64) -> Option<libc::proc_bsdinfo> {
    if pid <= 0 {
        return None;
    }
    // SAFETY: proc_bsdinfo is a plain C struct where zero-initialization is valid.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = libc::c_int::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).ok()?;
    // SAFETY: pid > 0 and addr_of_mut!(info) points to writable storage of size bytes.
    let got = unsafe {
        proc_pidinfo(
            pid,
            PROC_PIDTBSDINFO,
            arg,
            std::ptr::addr_of_mut!(info).cast(),
            size,
        )
    };
    (got == size).then_some(info)
}

pub fn bsdinfo_start_time(info: &libc::proc_bsdinfo) -> u64 {
    info.pbi_start_tvsec
        .saturating_mul(1_000_000)
        .saturating_add(info.pbi_start_tvusec)
}

pub fn proc_parent(pid: libc::pid_t) -> Option<libc::pid_t> {
    proc_bsdinfo(pid).map(|info| info.pbi_ppid as libc::pid_t)
}

pub fn proc_pgid(pid: libc::pid_t) -> Option<libc::pid_t> {
    proc_bsdinfo(pid).map(|info| info.pbi_pgid as libc::pid_t)
}

pub fn proc_status(pid: libc::pid_t) -> Option<u32> {
    proc_bsdinfo(pid).map(|info| info.pbi_status)
}

pub fn proc_start_time(pid: libc::pid_t) -> Option<u64> {
    proc_bsdinfo(pid).map(|info| bsdinfo_start_time(&info))
}

pub fn proc_is_stopped(pid: libc::pid_t) -> bool {
    proc_status(pid) == Some(SSTOP)
}

pub fn proc_is_alive_preserve_stopped(pid: libc::pid_t) -> bool {
    proc_status(pid).is_some_and(|s| s != SZOMB)
}

pub fn proc_is_alive_not_stopped(pid: libc::pid_t, expected_start: Option<u64>) -> bool {
    proc_bsdinfo(pid).is_some_and(|info| {
        info.pbi_status != SZOMB
            && info.pbi_status != SSTOP
            && expected_start.is_none_or(|st| bsdinfo_start_time(&info) == st)
    })
}

pub fn proc_comm(pid: libc::pid_t) -> Option<String> {
    let info = proc_bsdinfo(pid)?;
    // SAFETY: info.pbi_comm is an inline fixed-size array initialized by proc_pidinfo.
    let bytes: &[u8] = unsafe {
        std::slice::from_raw_parts(info.pbi_comm.as_ptr().cast::<u8>(), info.pbi_comm.len())
    };
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    Some(String::from_utf8_lossy(&bytes[..end]).into_owned())
}

pub fn proc_exe(pid: libc::pid_t) -> Option<std::path::PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let size = u32::try_from(buf.len()).ok()?;
    // SAFETY: proc_pidpath writes at most `size` bytes into `buf`.
    let got = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), size) };
    buf.truncate(usize::try_from(got).ok().filter(|n| *n > 0)?);
    Some(std::ffi::OsString::from_vec(buf).into())
}

pub struct ProcessArguments {
    pub argv: Vec<Vec<u8>>,
    pub env: Vec<Vec<u8>>,
}

pub fn proc_args_and_env(pid: libc::pid_t) -> Option<(Vec<String>, Vec<String>)> {
    let ProcessArguments { argv, env } = proc_args_and_env_bytes(pid)?;
    let strings = |fields: Vec<Vec<u8>>| {
        fields
            .into_iter()
            .map(|field| String::from_utf8_lossy(&field).into_owned())
            .collect()
    };
    Some((strings(argv), strings(env)))
}

pub fn proc_args_and_env_bytes(pid: libc::pid_t) -> Option<ProcessArguments> {
    if pid <= 0 {
        return None;
    }
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size: libc::size_t = 0;
    // SAFETY: mib에는 항목 3개가 있고 size는 쓰기 가능하며 출력 버퍼는 없다.
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } != 0
        || size < 4
    {
        return None;
    }
    let mut buf = vec![0_u8; size.saturating_add(64)];
    let mut actual = buf.len();
    // SAFETY: mib에는 항목 3개가 있고 actual은 buf의 쓰기 가능 길이로 초기화했다.
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buf.as_mut_ptr().cast(),
            &mut actual,
            std::ptr::null_mut(),
            0,
        )
    } != 0
        || actual < 4
    {
        return None;
    }
    buf.truncate(actual.min(buf.len()));
    let argc_bytes: [u8; 4] = buf.get(..4)?.try_into().ok()?;
    let argc = i32::from_ne_bytes(argc_bytes);
    if argc <= 0 {
        return None;
    }
    let argc = usize::try_from(argc).ok()?;
    let mut pos = 4usize;
    while pos < buf.len() && buf[pos] != 0 {
        pos += 1;
    }
    while pos < buf.len() && buf[pos] == 0 {
        pos += 1;
    }
    let mut argv = Vec::with_capacity(argc.min(64));
    for _ in 0..argc {
        let rel_end = buf[pos..].iter().position(|&b| b == 0)?;
        argv.push(buf[pos..pos + rel_end].to_vec());
        pos += rel_end + 1;
    }
    let mut env = Vec::new();
    while pos < buf.len() {
        let rel_end = buf[pos..].iter().position(|&b| b == 0)?;
        if rel_end != 0 {
            env.push(buf[pos..pos + rel_end].to_vec());
        }
        pos += rel_end + 1;
    }
    Some(ProcessArguments { argv, env })
}

pub fn proc_cwd(pid: libc::pid_t) -> Option<PathBuf> {
    if pid <= 0 {
        return None;
    }
    // SAFETY: proc_vnodepathinfo is a plain C struct where zero-initialization is valid.
    let mut vpath: proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let size = libc::c_int::try_from(std::mem::size_of::<proc_vnodepathinfo>()).ok()?;
    // SAFETY: pid > 0 and addr_of_mut!(vpath) points to writable storage of size bytes.
    let got = unsafe {
        proc_pidinfo(
            pid,
            PROC_PIDVNODEPATHINFO,
            0,
            std::ptr::addr_of_mut!(vpath).cast(),
            size,
        )
    };
    if got != size {
        return None;
    }
    // SAFETY: vpath.pvi_cdir.vip_path is an inline fixed-size array initialized by proc_pidinfo.
    let bytes: &[u8] = unsafe {
        std::slice::from_raw_parts(
            vpath.pvi_cdir.vip_path.as_ptr().cast::<u8>(),
            vpath.pvi_cdir.vip_path.len(),
        )
    };
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    (end > 0).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(&bytes[..end])))
}

struct ProcessTree {
    by_id: HashMap<u64, ProcessInfo>,
    unobserved: Vec<libc::pid_t>,
}

enum Ancestry {
    Worker,
    Other,
    Unconfirmed,
}

impl ProcessTree {
    fn read() -> io::Result<Self> {
        let mut by_id = HashMap::new();
        let mut unobserved = Vec::new();
        for pid in proc_list_all_pids()? {
            if let Some(info) = process_info(pid) {
                by_id.insert(info.unique_id, info);
            } else {
                unobserved.push(pid);
            }
        }
        Ok(Self { by_id, unobserved })
    }

    fn ancestry<'a>(&'a self, mut info: &'a ProcessInfo, root_id: u64) -> Ancestry {
        while info.unique_id > root_id {
            let parent = info.parent_unique_id;
            if parent == root_id {
                return Ancestry::Worker;
            }
            if parent == 0 || parent >= info.unique_id {
                return Ancestry::Unconfirmed;
            }
            if parent < root_id {
                return if info.bsd.pbi_ppid == 1 {
                    Ancestry::Unconfirmed
                } else {
                    Ancestry::Other
                };
            }
            let Some(ancestor) = self.by_id.get(&parent) else {
                return Ancestry::Unconfirmed;
            };
            info = ancestor;
        }
        Ancestry::Other
    }
}

#[derive(Clone, Copy)]
pub struct WorkerGroup<'a> {
    pub pgid: libc::pid_t,
    pub child: libc::pid_t,
    pub child_start: u64,
    pub group_start: Option<u64>,
    pub child_unique_id: Option<u64>,
    pub worktree: Option<&'a Path>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct MemberIdentity {
    pid: libc::pid_t,
    start: u64,
    unique_id: u64,
}

fn possibly_alive(pid: libc::pid_t, start: Option<u64>) -> bool {
    match query_bsdinfo(pid, PROC_PIDTBSDINFO_INCLUDE_ZOMBIES) {
        Some(info) => {
            info.pbi_status != SZOMB && start.is_none_or(|start| bsdinfo_start_time(&info) == start)
        }
        None => rustix::process::Pid::from_raw(pid).is_some_and(|pid| {
            rustix::process::test_kill_process(pid) != Err(rustix::io::Errno::SRCH)
        }),
    }
}

fn signal_info(info: &ProcessInfo, signal: libc::c_int) -> io::Result<()> {
    static SIGNAL: OnceLock<Option<SignalWithAuditToken>> = OnceLock::new();
    let signal_process = SIGNAL.get_or_init(|| {
        // SAFETY: RTLD_DEFAULT와 NUL 종료된 시스템 심볼 이름을 전달한다.
        let symbol =
            unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"proc_signal_with_audittoken".as_ptr()) };
        if symbol.is_null() {
            return None;
        }
        // SAFETY: 이 libproc 심볼의 C 시그니처는 SignalWithAuditToken과 같다.
        Some(unsafe { std::mem::transmute::<*mut libc::c_void, SignalWithAuditToken>(symbol) })
    });
    let signal_process =
        signal_process.ok_or_else(|| io::Error::other("PID-version signal unavailable"))?;
    let mut token = AuditToken([0; 8]);
    token.0[5] = info.bsd.pbi_pid;
    token.0[7] = info.pid_version as u32;
    // SAFETY: token은 확인한 PID와 버전이 들어 있는 쓰기 가능한 C audit token이다.
    let code = unsafe { signal_process(&mut token, signal) };
    if code == 0 || code == libc::ESRCH {
        return Ok(());
    }
    Err(io::Error::from_raw_os_error(code))
}

fn running_process(pid: libc::pid_t, start: u64) -> io::Result<Option<ProcessInfo>> {
    if pid <= 1 || start == 0 {
        return Err(io::Error::other("invalid process identity"));
    }
    match process_info(pid) {
        Some(info) if info.bsd.pbi_status != SZOMB && bsdinfo_start_time(&info.bsd) == start => {
            Ok(Some(info))
        }
        None if possibly_alive(pid, Some(start)) => {
            Err(io::Error::other("unconfirmed process identity"))
        }
        _ => Ok(None),
    }
}

pub fn process_alive_at_start(pid: libc::pid_t, start: u64) -> io::Result<bool> {
    Ok(running_process(pid, start)?.is_some())
}

pub fn signal_process_at_start(
    pid: libc::pid_t,
    start: u64,
    signal: rustix::process::Signal,
) -> io::Result<()> {
    if let Some(info) = running_process(pid, start)? {
        signal_info(&info, signal.as_raw())?;
    }
    Ok(())
}

impl MemberIdentity {
    fn from_info(info: &ProcessInfo) -> Self {
        Self {
            pid: info.bsd.pbi_pid as libc::pid_t,
            start: bsdinfo_start_time(&info.bsd),
            unique_id: info.unique_id,
        }
    }

    fn is_live(self) -> bool {
        match process_info(self.pid) {
            Some(info) => info.bsd.pbi_status != SZOMB && self == Self::from_info(&info),
            None => possibly_alive(self.pid, Some(self.start)),
        }
    }

    fn signal(self, signal: libc::c_int) -> io::Result<bool> {
        if self.pid > 1
            && self.pid != std::process::id() as libc::pid_t
            && let Some(info) = process_info(self.pid)
            && info.bsd.pbi_status != SZOMB
            && self == Self::from_info(&info)
        {
            signal_info(&info, signal)?;
            return Ok(true);
        }
        Ok(false)
    }
}

#[derive(Default)]
struct GroupObservation {
    known: Vec<MemberIdentity>,
    unknown: bool,
}

impl WorkerGroup<'_> {
    fn observe(&self) -> io::Result<GroupObservation> {
        let observed = self.observe_once()?;
        if observed.known.is_empty() && !observed.unknown && self.worktree.is_some() {
            return self.observe_once();
        }
        Ok(observed)
    }

    fn observe_once(&self) -> io::Result<GroupObservation> {
        let dedicated = self.pgid == self.child;
        if self.pgid <= 1
            || self.child <= 1
            || self.child_start == 0
            || !dedicated && !cfg!(feature = "test-seams")
            || dedicated && self.group_start != Some(self.child_start)
        {
            return Err(io::Error::other("invalid worker group identity"));
        }
        let pids = if dedicated {
            // SAFETY: getpgrp에는 인자나 호출 전제조건이 없다.
            if self.pgid == unsafe { libc::getpgrp() } {
                return Err(io::Error::other("worker group matches caller group"));
            }
            list_pids(PROC_PGRP_ONLY, self.pgid as u32)?
        } else {
            Vec::new()
        };
        let child = process_info(self.child);
        let verified_child = child.as_ref().filter(|info| {
            bsdinfo_start_time(&info.bsd) == self.child_start
                && self.child_unique_id.is_none_or(|id| info.unique_id == id)
        });
        let root_id = self
            .child_unique_id
            .or_else(|| verified_child.map(|info| info.unique_id));
        let mut observed = GroupObservation::default();
        if let Some(info) = verified_child {
            if info.bsd.pbi_status != SZOMB {
                observed.known.push(MemberIdentity::from_info(info));
            }
        } else if child.is_none() && possibly_alive(self.child, Some(self.child_start)) {
            observed.unknown = true;
        }

        let tree = ProcessTree::read()?;
        let mut zombies = Vec::new();
        for pid in pids {
            let Some(info) = process_info(pid) else {
                if query_bsdinfo(pid, PROC_PIDTBSDINFO_INCLUDE_ZOMBIES)
                    .is_some_and(|info| info.pbi_status == SZOMB)
                {
                    zombies.push(pid);
                } else {
                    observed.unknown |= possibly_alive(pid, None);
                }
                continue;
            };
            if info.bsd.pbi_status == SZOMB {
                zombies.push(pid);
                continue;
            }
            if info.bsd.pbi_pgid != self.pgid as u32 {
                continue;
            }
            if pid != self.child
                && root_id.is_some_and(|id| matches!(tree.ancestry(&info, id), Ancestry::Worker))
            {
                observed.known.push(MemberIdentity::from_info(&info));
            } else if !verified_child.is_some_and(|child| {
                pid == self.child
                    && MemberIdentity::from_info(child) == MemberIdentity::from_info(&info)
            }) {
                observed.unknown = true;
            }
        }

        if let Some(wt) = self.worktree {
            let worktree = fs::canonicalize(wt).unwrap_or_else(|_| wt.to_path_buf());
            let in_worktree = |pid| {
                proc_cwd(pid)
                    .is_some_and(|cwd| fs::canonicalize(&cwd).unwrap_or(cwd).starts_with(&worktree))
            };
            for info in tree.by_id.values() {
                let member = MemberIdentity::from_info(info);
                if info.bsd.pbi_status == SZOMB
                    || root_id.is_none() && member.start < self.child_start
                {
                    continue;
                }
                match root_id.map_or(Ancestry::Unconfirmed, |id| tree.ancestry(info, id)) {
                    Ancestry::Other => {}
                    Ancestry::Worker if in_worktree(member.pid) && member.is_live() => {
                        observed.known.push(member);
                    }
                    Ancestry::Unconfirmed if in_worktree(member.pid) => {
                        observed.unknown = true;
                    }
                    _ => {}
                }
            }
            observed.unknown |= tree
                .unobserved
                .iter()
                .copied()
                .any(|pid| in_worktree(pid) && possibly_alive(pid, None));
        }
        observed.known.sort_unstable();
        observed.known.dedup();
        if dedicated && !observed.unknown {
            let is_known = |pid| observed.known.iter().any(|member| member.pid == pid);
            let mut recheck_after_zombie = false;
            for pid in list_pids(PROC_PGRP_ONLY, self.pgid as u32)? {
                if is_known(pid) || (zombies.contains(&pid) && !possibly_alive(pid, None)) {
                    continue;
                }
                if query_bsdinfo(pid, PROC_PIDTBSDINFO_INCLUDE_ZOMBIES)
                    .is_some_and(|info| info.pbi_status == SZOMB)
                {
                    zombies.push(pid);
                    recheck_after_zombie = true;
                } else {
                    observed.unknown = true;
                    return Ok(observed);
                }
            }
            if recheck_after_zombie {
                observed.unknown = list_pids(PROC_PGRP_ONLY, self.pgid as u32)?
                    .into_iter()
                    .any(|pid| {
                        !is_known(pid) && (!zombies.contains(&pid) || possibly_alive(pid, None))
                    });
            }
        }
        Ok(observed)
    }

    pub fn live_members(&self) -> io::Result<Vec<libc::pid_t>> {
        let observed = self.observe()?;
        if observed.unknown {
            return Err(io::Error::other("unconfirmed worker group membership"));
        }
        Ok(observed
            .known
            .into_iter()
            .map(|member| member.pid)
            .collect())
    }

    pub fn observe_members_ro(&self) -> io::Result<(Vec<libc::pid_t>, bool)> {
        let observed = self.observe()?;
        let members = observed
            .known
            .into_iter()
            .map(|member| member.pid)
            .collect();
        Ok((members, !observed.unknown))
    }

    fn signal(members: &[MemberIdentity], signal: libc::c_int) -> io::Result<()> {
        for member in members {
            member.signal(signal)?;
        }
        Ok(())
    }

    pub fn freeze(&self) -> io::Result<()> {
        Self::signal(&self.observe()?.known, libc::SIGSTOP)
    }

    pub fn thaw(&self) -> io::Result<()> {
        Self::signal(&self.observe()?.known, libc::SIGCONT)
    }

    pub fn is_frozen(&self) -> bool {
        let Ok(observed) = self.observe() else {
            return false;
        };
        !observed.unknown
            && observed.known.iter().all(|member| {
                process_info(member.pid).is_some_and(|info| {
                    info.bsd.pbi_status == SSTOP && *member == MemberIdentity::from_info(&info)
                })
            })
            && self
                .observe()
                .is_ok_and(|current| !current.unknown && current.known == observed.known)
    }

    pub fn kill(&self, deadline: Instant) -> io::Result<bool> {
        Termination::worker(*self).wait(deadline)
    }
}

enum TerminationTarget<'a> {
    Worker(WorkerGroup<'a>),
    Control { pid: libc::pid_t, start: u64 },
}

pub struct Termination<'a> {
    target: TerminationTarget<'a>,
    members: BTreeMap<MemberIdentity, Option<Instant>>,
}

impl<'a> Termination<'a> {
    pub fn worker(group: WorkerGroup<'a>) -> Self {
        Self {
            target: TerminationTarget::Worker(group),
            members: BTreeMap::new(),
        }
    }

    pub fn control(pid: libc::pid_t, start: u64) -> Self {
        Self {
            target: TerminationTarget::Control { pid, start },
            members: BTreeMap::new(),
        }
    }

    pub fn poll(&mut self, deadline: Instant) -> io::Result<bool> {
        if Instant::now() >= deadline {
            return Ok(false);
        }
        let observed = match self.target {
            TerminationTarget::Worker(group) => group.observe(),
            TerminationTarget::Control { pid, start } => {
                if pid == std::process::id() as libc::pid_t {
                    return Err(io::Error::other("cannot terminate own control leaf"));
                }
                running_process(pid, start).map(|process| GroupObservation {
                    known: process.iter().map(MemberIdentity::from_info).collect(),
                    unknown: false,
                })
            }
        };
        if Instant::now() >= deadline {
            return Ok(false);
        }
        self.members
            .retain(|member, _| Instant::now() >= deadline || member.is_live());
        let confirmed = match observed {
            Ok(observed) => {
                for member in observed.known {
                    self.members.entry(member).or_insert(None);
                }
                !observed.unknown
            }
            Err(error) if self.members.is_empty() => return Err(error),
            Err(_) => false,
        };
        if confirmed && self.members.is_empty() {
            return Ok(true);
        }
        for (member, sent) in &mut self.members {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            match *sent {
                None if member.signal(libc::SIGTERM).unwrap_or(false) => {
                    *sent = Some(Instant::now());
                }
                Some(sent) if now.duration_since(sent) >= TERM_GRACE => {
                    let _ = member.signal(libc::SIGKILL);
                }
                _ => {}
            }
        }
        Ok(false)
    }

    pub fn wait(&mut self, deadline: Instant) -> io::Result<bool> {
        loop {
            if self.poll(deadline)? {
                return Ok(true);
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(false);
            }
            std::thread::sleep(SIGNAL_POLL_INTERVAL.min(deadline - now));
        }
    }
}

#[cfg(test)]
fn verified_process(pid: libc::pid_t, start: u64) -> Option<libc::proc_bsdinfo> {
    if pid <= 1 || start == 0 {
        return None;
    }
    proc_bsdinfo(pid).filter(|info| info.pbi_status != SZOMB && bsdinfo_start_time(info) == start)
}

pub fn find_gate_openers(gates: &[PathBuf]) -> io::Result<HashMap<PathBuf, Vec<libc::pid_t>>> {
    use std::os::unix::fs::MetadataExt;

    let mut targets = HashMap::<_, Vec<_>>::new();
    for path in gates {
        if let Ok(metadata) = fs::symlink_metadata(path)
            && metadata.is_file()
        {
            targets
                .entry((metadata.dev() as u32, metadata.ino()))
                .or_default()
                .push(path);
        }
    }
    let mut openers = HashMap::<PathBuf, Vec<libc::pid_t>>::new();
    if targets.is_empty() {
        return Ok(openers);
    }
    let my_pid = std::process::id() as libc::pid_t;
    for pid in proc_list_all_pids()? {
        if pid == my_pid {
            continue;
        }
        for fdi in vnode_fds(pid) {
            let mut info = std::mem::MaybeUninit::<vnode_fdinfowithpath>::uninit();
            let size = std::mem::size_of::<vnode_fdinfowithpath>() as libc::c_int;
            // SAFETY: The buffer is aligned and writable for one vnode record of the supplied size.
            let ret = unsafe {
                proc_pidfdinfo(
                    pid,
                    fdi,
                    PROC_PIDFDVNODEPATHINFO,
                    info.as_mut_ptr().cast(),
                    size,
                )
            };
            if ret != size {
                continue;
            }
            // SAFETY: The exact-size result above initialized the entire vnode record.
            let stat = unsafe { info.assume_init() }.pvip.vip_vi.vi_stat;
            if let Some(paths) = targets.get(&(stat.vst_dev, stat.vst_ino)) {
                for path in paths {
                    openers.entry((*path).clone()).or_default().push(pid);
                }
            }
        }
    }
    for pids in openers.values_mut() {
        pids.sort_unstable();
        pids.dedup();
    }
    Ok(openers)
}

fn vnode_fds(pid: libc::pid_t) -> Vec<libc::c_int> {
    // SAFETY: A null buffer and zero length request only the required byte count.
    let needed = unsafe { proc_pidinfo(pid, PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
    if needed <= 0 {
        return Vec::new();
    }
    let fd_size = std::mem::size_of::<proc_fdinfo>();
    let count = needed as usize / fd_size + 32;
    let Ok(bytes) = libc::c_int::try_from(count * fd_size) else {
        return Vec::new();
    };
    let mut fds = vec![
        proc_fdinfo {
            proc_fd: 0,
            proc_fdtype: 0
        };
        count
    ];
    // SAFETY: fds contains bytes writable bytes of properly aligned fd entries.
    let got = unsafe { proc_pidinfo(pid, PROC_PIDLISTFDS, 0, fds.as_mut_ptr().cast(), bytes) };
    if got <= 0 {
        return Vec::new();
    }
    fds.truncate(got as usize / fd_size);
    fds.into_iter()
        .filter_map(|fd| (fd.proc_fdtype == PROX_FDTYPE_VNODE).then_some(fd.proc_fd))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;

    #[test]
    fn libproc_reads_self_cwd_comm_args_and_pgrp() {
        let self_pid = std::process::id() as libc::pid_t;
        let expected_cwd = std::env::current_dir().unwrap();
        let observed_cwd = proc_cwd(self_pid).expect("proc_cwd for self");
        assert_eq!(
            fs::canonicalize(observed_cwd).unwrap(),
            fs::canonicalize(expected_cwd).unwrap()
        );
        let comm = proc_comm(self_pid).expect("proc_comm");
        assert!(!comm.is_empty());
        let (argv, env) = proc_args_and_env(self_pid).expect("proc_args_and_env");
        assert!(!argv.is_empty());
        assert!(!env.is_empty());
        let pgid = proc_pgid(self_pid).expect("proc_pgid");
        assert!(
            list_pids(PROC_PGRP_ONLY, pgid as u32)
                .unwrap()
                .contains(&self_pid)
        );
    }

    #[test]
    fn find_gate_openers_detects_child_holding_file_open() {
        let dir = std::env::temp_dir().join(format!("af-gate-openers-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let gate_path = dir.join("commit.gate");
        let file = fs::File::create(&gate_path).unwrap();
        let raw_fd = file.as_raw_fd();
        let mut cmd = std::process::Command::new("/bin/sleep");
        cmd.arg("30");
        unsafe {
            use std::os::unix::process::CommandExt;
            cmd.pre_exec(move || {
                let flags = libc::fcntl(raw_fd, libc::F_GETFD);
                if flags < 0 {
                    return Err(io::Error::last_os_error());
                }
                if libc::fcntl(raw_fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) != 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = cmd.spawn().unwrap();
        drop(file);
        let child_pid = child.id() as libc::pid_t;
        let openers = find_gate_openers(std::slice::from_ref(&gate_path)).unwrap();
        let _ = child.kill();
        let _ = child.wait();
        let _ = fs::remove_dir_all(&dir);
        assert!(
            openers
                .get(&gate_path)
                .is_some_and(|pids| pids.contains(&child_pid)),
            "openers={openers:?}"
        );
    }

    #[test]
    fn killed_group_leader_stops_counting_before_its_parent_waits() {
        use std::os::unix::process::CommandExt;
        use std::process::Command;

        let mut child = Command::new("/bin/sleep")
            .arg("60")
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id() as libc::pid_t;
        let start = proc_start_time(pid).unwrap();
        let group = WorkerGroup {
            pgid: pid,
            child: pid,
            child_start: start,
            group_start: Some(start),
            child_unique_id: Some(child_unique_id(pid, start).unwrap()),
            worktree: None,
        };

        let emptied = group.kill(Instant::now() + Duration::from_secs(3));
        if !matches!(emptied, Ok(true)) {
            let _ = child.kill();
        }
        let alive = process_alive_at_start(pid, start);
        let members = group.live_members();
        let status = child.wait().unwrap();
        assert!(emptied.unwrap());
        assert!(!alive.unwrap());
        assert!(members.unwrap().is_empty());
        assert!(!status.success());
    }

    #[test]
    fn a_leaderless_group_requires_its_original_worker_lineage() {
        use std::io::{BufRead, BufReader};
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};

        let mut child = Command::new("/bin/sh")
            .args(["-c", "/bin/sleep 60 & echo $!; read end"])
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = child.id() as libc::pid_t;
        let start = proc_start_time(pid).unwrap();
        let unique_id = child_unique_id(pid, start).unwrap();
        let mut output = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut output)
            .unwrap();
        let member = output.trim().parse::<libc::pid_t>().unwrap();
        let ready_at = Instant::now() + Duration::from_secs(5);
        while proc_comm(member).as_deref() != Some("sleep") && Instant::now() < ready_at {
            std::thread::sleep(SIGNAL_POLL_INTERVAL);
        }
        drop(child.stdin.take());
        child.wait().unwrap();

        let group = WorkerGroup {
            pgid: pid,
            child: pid,
            child_start: start,
            group_start: Some(start),
            child_unique_id: Some(unique_id),
            worktree: None,
        };
        let stale_group = WorkerGroup {
            child_unique_id: child_unique_id(
                std::process::id() as libc::pid_t,
                proc_start_time(std::process::id() as libc::pid_t).unwrap(),
            ),
            ..group
        };
        let stale_members = stale_group.live_members();
        let known_members = group.live_members();
        let killed = group.kill(Instant::now() + Duration::from_secs(3));
        assert!(stale_members.is_err());
        assert_eq!(known_members.unwrap(), [member]);
        assert!(killed.unwrap());
    }

    #[test]
    fn untraceable_group_member_blocks_cleanup_without_being_signaled() {
        use std::io::{BufRead, BufReader};
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};

        let mut child = Command::new("/bin/sh")
            .args(["-c", "(/bin/sleep 60 & echo $!; wait) & echo $!; wait"])
            .process_group(0)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = child.id() as libc::pid_t;
        let start = proc_start_time(pid).unwrap();
        let unique_id = child_unique_id(pid, start).unwrap();
        let mut pids = BufReader::new(child.stdout.take().unwrap())
            .lines()
            .take(2)
            .map(|line| line.unwrap().parse::<libc::pid_t>().unwrap())
            .collect::<Vec<_>>();
        pids.sort_unstable_by_key(|&pid| proc_parent(pid) != Some(child.id() as libc::pid_t));
        let [middle, member]: [libc::pid_t; 2] = pids.try_into().unwrap();
        assert_eq!(proc_parent(member), Some(middle));
        let member_start = proc_start_time(member).unwrap();
        let group = WorkerGroup {
            pgid: pid,
            child: pid,
            child_start: start,
            group_start: Some(start),
            child_unique_id: Some(unique_id),
            worktree: None,
        };
        child.kill().unwrap();
        child.wait().unwrap();
        // SAFETY: middle은 이 테스트에서 띄운 셸 자식의 양수 PID다.
        assert_eq!(unsafe { libc::kill(middle, libc::SIGKILL) }, 0);
        let deadline = Instant::now() + Duration::from_secs(5);
        while process_info(middle).is_some() && Instant::now() < deadline {
            std::thread::sleep(SIGNAL_POLL_INTERVAL);
        }
        let ancestry_gone = process_info(middle).is_none();
        let board_members = group.observe_members_ro();
        let observed = group.live_members();
        let frozen = group.is_frozen();
        let cleanup = group.kill(Instant::now() + Duration::from_secs(3));
        let survivor = verified_process(member, member_start);
        if survivor.is_some() {
            // SAFETY: 테스트 자식의 양수 PID와 시작 시각을 확인했다.
            let _ = unsafe { libc::kill(member, libc::SIGKILL) };
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while verified_process(member, member_start).is_some() && Instant::now() < deadline {
            std::thread::sleep(SIGNAL_POLL_INTERVAL);
        }
        assert!(ancestry_gone);
        assert_eq!(board_members.unwrap(), (Vec::new(), false));
        assert!(observed.is_err());
        assert!(!frozen);
        assert!(!cleanup.unwrap());
        assert!(survivor.is_some_and(|info| info.pbi_status != SSTOP));
        assert!(group.live_members().unwrap().is_empty());
    }

    #[test]
    fn a_verified_leader_does_not_authorize_signaling_an_unrelated_member() {
        use std::os::unix::process::CommandExt;
        use std::process::Command;

        let mut child = Command::new("/bin/sleep")
            .arg("60")
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id() as libc::pid_t;
        let start = proc_start_time(pid).unwrap();
        let mut unrelated = Command::new("/bin/sleep")
            .arg("60")
            .process_group(pid)
            .spawn()
            .unwrap();
        let group = WorkerGroup {
            pgid: pid,
            child: pid,
            child_start: start,
            group_start: Some(start),
            child_unique_id: child_unique_id(pid, start),
            worktree: None,
        };
        let board_members = group.observe_members_ro();
        let strict_members = group.live_members();
        let cleanup = group.kill(Instant::now() + Duration::from_secs(3));
        let child_exited = child.try_wait().unwrap().is_some();
        let unrelated_survived = unrelated.try_wait().unwrap().is_none();
        let _ = child.kill();
        let _ = unrelated.kill();
        child.wait().unwrap();
        unrelated.wait().unwrap();
        assert_eq!(board_members.unwrap(), (vec![pid], false));
        assert!(strict_members.is_err());
        assert!(!cleanup.unwrap());
        assert!(child_exited);
        assert!(unrelated_survived);
    }

    #[test]
    fn cleanup_retains_a_verified_group_member_after_its_ancestors_exit() {
        use std::io::{BufRead, BufReader};
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};

        let mut child = Command::new("python3")
            .args(["-c", concat!(
                "import subprocess, sys, time; ",
                "grandchild = 'import os, signal, time; signal.signal(signal.SIGTERM, signal.SIG_IGN); print(os.getpid(), flush=True); time.sleep(60)'; ",
                r#"middle = 'import subprocess, sys, time; subprocess.Popen([sys.executable, "-c", sys.argv[1]]); time.sleep(60)'; "#,
                "subprocess.Popen([sys.executable, '-c', middle, grandchild]); time.sleep(60)"
            )])
            .process_group(0)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = child.id() as libc::pid_t;
        let start = proc_start_time(pid).unwrap();
        let unique_id = child_unique_id(pid, start).unwrap();
        let mut output = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut output)
            .unwrap();
        let member = output.trim().parse::<libc::pid_t>().unwrap();
        let member_start = proc_start_time(member).unwrap();
        let group = WorkerGroup {
            pgid: pid,
            child: pid,
            child_start: start,
            group_start: Some(start),
            child_unique_id: Some(unique_id),
            worktree: None,
        };
        let reaper = std::thread::spawn(move || child.wait());
        let killed = group.kill(Instant::now() + Duration::from_secs(5));
        let survivor = verified_process(member, member_start).is_some();
        if survivor {
            let _ = unsafe { libc::kill(member, libc::SIGKILL) };
        }
        reaper.join().unwrap().unwrap();
        assert!(killed.unwrap());
        assert!(!survivor);
    }

    #[test]
    fn cleanup_honors_both_deadline_and_two_second_term_grace() {
        use std::io::{BufRead, BufReader};
        use std::os::unix::process::{CommandExt, ExitStatusExt};
        use std::process::{Command, Stdio};

        let mut child = Command::new("/bin/sh")
            .args(["-c", "trap '' TERM; printf 'ready\n'; exec /bin/sleep 60"])
            .process_group(0)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = child.id() as libc::pid_t;
        let start = proc_start_time(pid).unwrap();
        let mut ready = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut ready)
            .unwrap();
        let group = WorkerGroup {
            pgid: pid,
            child: pid,
            child_start: start,
            group_start: Some(start),
            child_unique_id: None,
            worktree: None,
        };
        let capped = group.kill(Instant::now() + Duration::from_millis(100));
        let survived_capped = child.try_wait().unwrap().is_none();
        let now = Instant::now();
        let result = group.kill(now + Duration::from_secs(4));
        let elapsed = now.elapsed();
        if !matches!(result, Ok(true)) {
            let _ = child.kill();
        }
        let status = child.wait().unwrap();
        assert_eq!(ready.trim(), "ready");
        assert!(!capped.unwrap() && survived_capped);
        assert!(result.unwrap());
        assert_eq!(status.signal(), Some(libc::SIGKILL));
        assert!(elapsed >= TERM_GRACE, "{elapsed:?}");
    }

    #[test]
    fn setsid_detached_child_detected_and_human_shell_spared() {
        use std::os::unix::process::CommandExt;
        use std::process::Stdio;

        let dir = std::env::temp_dir().join(format!("af-groups-wt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let wt = dir.join("wt");
        fs::create_dir_all(&wt).unwrap();

        let human_info = dir.join("human.pid");
        let mut human_helper = std::process::Command::new("python3")
            .args([
                "-c",
                "import pathlib, subprocess, sys, time; p = subprocess.Popen(['/bin/sleep', '60'], cwd=sys.argv[1], env={}, start_new_session=True, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); t = pathlib.Path(sys.argv[2] + '.tmp'); t.write_text(str(p.pid), encoding='utf-8'); t.replace(sys.argv[2])",
                wt.to_str().unwrap(),
                human_info.to_str().unwrap(),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();

        let dl = Instant::now() + Duration::from_secs(10);
        while !human_info.is_file() && Instant::now() < dl {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            human_info.is_file(),
            "human_info missing; status={:?} wait={:?}",
            proc_status(human_helper.id() as libc::pid_t),
            human_helper.try_wait()
        );
        let human_pid: libc::pid_t = fs::read_to_string(&human_info)
            .unwrap()
            .trim()
            .parse()
            .unwrap();

        let child_info = dir.join("detached.pid");
        let mut worker = std::process::Command::new("python3")
            .args([
                "-c",
                "import pathlib, subprocess, sys, time; p = subprocess.Popen(['/bin/sleep', '60'], cwd=sys.argv[1], start_new_session=True, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); t = pathlib.Path(sys.argv[2] + '.tmp'); t.write_text(str(p.pid), encoding='utf-8'); t.replace(sys.argv[2]); time.sleep(60)",
                wt.to_str().unwrap(),
                child_info.to_str().unwrap(),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .process_group(0)
            .env("AF_RUN", "test-run")
            .env("AF_SCOPE_LEAF", "worker-1")
            .spawn()
            .unwrap();

        let worker_pid = worker.id() as libc::pid_t;
        let worker_start = proc_start_time(worker_pid).unwrap();
        let worker_group = WorkerGroup {
            pgid: worker_pid,
            child: worker_pid,
            child_start: worker_start,
            group_start: Some(worker_start),
            child_unique_id: Some(child_unique_id(worker_pid, worker_start).unwrap()),
            worktree: Some(&wt),
        };
        let dl = Instant::now() + Duration::from_secs(10);
        while !child_info.is_file() && Instant::now() < dl {
            std::thread::sleep(Duration::from_millis(20));
        }
        if !child_info.is_file() {
            let status = proc_status(worker_pid);
            let wait_res = worker.try_wait();
            let _ = worker.kill();
            let out = worker.wait_with_output();
            let _ = std::process::Command::new("/bin/kill")
                .args(["-9", &human_pid.to_string()])
                .status();
            let _ = human_helper.kill();
            let _ = human_helper.wait();
            let _ = fs::remove_dir_all(&dir);
            panic!(
                "child_info missing: status={status:?} wait={wait_res:?} out={:?}",
                out.map(|o| String::from_utf8_lossy(&o.stderr).into_owned())
            );
        }
        let detached_pid: libc::pid_t = fs::read_to_string(&child_info)
            .unwrap()
            .trim()
            .parse()
            .unwrap();

        let found_alive = worker_group.live_members().unwrap();
        let observed = process_info(detached_pid).map(|info| {
            (
                info.unique_id,
                info.parent_unique_id,
                bsdinfo_start_time(&info.bsd),
            )
        });
        let cwd = proc_cwd(detached_pid);
        let listed = proc_list_all_pids().unwrap().contains(&detached_pid);

        let _ = worker.kill();
        let _ = worker.wait();

        let dl = Instant::now() + Duration::from_secs(5);
        while proc_parent(detached_pid).is_some_and(|p| p != 1) && Instant::now() < dl {
            std::thread::sleep(Duration::from_millis(20));
        }

        let human_status = human_helper.wait().unwrap();
        let human_parent = proc_parent(human_pid);
        let detached_parent = proc_parent(detached_pid);
        let found_orphan = worker_group.live_members().unwrap();
        let killed = worker_group
            .kill(Instant::now() + Duration::from_secs(5))
            .unwrap();
        assert!(
            found_alive.contains(&detached_pid),
            "members {found_alive:?}, detached {detached_pid}, identity {observed:?}, cwd {cwd:?}, listed {listed}, worker ID {:?}, worker start {worker_start}, worktree {wt:?}",
            worker_group.child_unique_id
        );
        assert!(!found_alive.contains(&human_pid), "{found_alive:?}");
        assert!(human_status.success());
        assert_eq!(human_parent, Some(1));
        assert_eq!(detached_parent, Some(1));
        assert!(found_orphan.contains(&detached_pid), "{found_orphan:?}");
        assert!(!found_orphan.contains(&human_pid), "{found_orphan:?}");
        assert!(killed);
        assert!(!proc_is_alive_preserve_stopped(detached_pid));
        assert!(proc_is_alive_preserve_stopped(human_pid));

        let _ = std::process::Command::new("/bin/kill")
            .args(["-9", &human_pid.to_string()])
            .status();
        let _ = human_helper.kill();
        let _ = human_helper.wait();
        let _ = fs::remove_dir_all(&dir);
    }
}
