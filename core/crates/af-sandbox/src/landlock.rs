//! The Landlock backend (Linux; design §9, §32.x feat/1b-darwin-port moved it
//! out of `backend` unchanged so that the crate builds on other systems).

use std::io;
use std::os::fd::{AsFd, AsRawFd, OwnedFd, RawFd};
use std::path::Path;

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use ::landlock::{
    ABI, Access as _, AccessFs, BitFlags, CompatLevel, Compatible as _, PathBeneath, PathFd,
    PathFdError, Ruleset, RulesetAttr as _, RulesetCreated, RulesetCreatedAttr as _, RulesetError,
    RulesetStatus, Scope,
};
use rustix::fs::{FileType, Mode, OFlags, fstat, fstatfs, open};

use crate::backend::{Backend, PrepareError, RESTRICT_FAILED_ERRNO, classify_abi};
use crate::profile::{Access, Profile};

/// The ABI whose filesystem rights the rulesets request. Rights newer than
/// the running kernel are dropped by the crate's best-effort compatibility;
/// the probe guarantees at least [`REQUIRED_ABI`].
const TARGET_ABI: ABI = ABI::V5;

/// Ask the kernel for its Landlock ABI.
pub fn probe() -> Backend {
    // SAFETY: landlock_create_ruleset with a NULL attribute, size 0 and the
    // VERSION flag only returns the ABI number; it reads no memory.
    let raw = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<libc::c_void>(),
            0usize,
            1u32, // LANDLOCK_CREATE_RULESET_VERSION
        )
    };
    classify_abi(raw)
}

/// Rights never granted anywhere (§9 v2.10.2 (a)): creating character or
/// block devices, and device ioctl (TIOCSTI and friends).
fn never_granted() -> BitFlags<AccessFs> {
    AccessFs::MakeChar | AccessFs::MakeBlock | AccessFs::IoctlDev
}

fn rights(access: Access, is_dir: bool) -> BitFlags<AccessFs> {
    let read = AccessFs::from_read(TARGET_ABI);
    let all = AccessFs::from_all(TARGET_ABI) & !never_granted();
    let wanted = match access {
        Access::Read => read,
        Access::ReadWrite => all,
        Access::Device => all & !BitFlags::from(AccessFs::Execute),
    };
    if is_dir {
        wanted
    } else {
        wanted & AccessFs::from_file(TARGET_ABI)
    }
}

/// Access mask granted beneath the child's own `/proc/self`.
fn proc_self_rights() -> u64 {
    (BitFlags::from(AccessFs::ReadFile) | AccessFs::ReadDir).bits()
}

fn ruleset_error(error: RulesetError) -> PrepareError {
    PrepareError::Ruleset(error.to_string())
}

/// A ruleset ready to be applied in a child.
pub struct Prepared {
    ruleset: Option<RulesetCreated>,
    /// Duplicate of the ruleset fd for the `/proc/self` rule in the child.
    raw_ruleset: Option<OwnedFd>,
    proc_self: bool,
    /// Duplicates of the descriptors every write rule was built from.
    writable_roots: Vec<OwnedFd>,
    /// Highest capability number the kernel supports.
    cap_last: u32,
    /// The network namespace entry of an isolated profile (§32.x).
    isolation: Option<crate::network::Isolation>,
}

fn read_cap_last() -> Result<u32, PrepareError> {
    let text = std::fs::read_to_string("/proc/sys/kernel/cap_last_cap").map_err(|error| {
        PrepareError::Ruleset(format!("/proc/sys/kernel/cap_last_cap: {error}"))
    })?;
    text.trim()
        .parse()
        .ok()
        .filter(|last| *last < 64)
        .ok_or_else(|| PrepareError::Ruleset(format!("cap_last_cap unreadable: {text:?}")))
}

/// A system entry this host does not provide: missing, or a device node
/// without a device behind it (e.g. `/dev/tty` with no terminal driver).
fn absent_on_this_host(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::ENOENT | libc::ENXIO | libc::ENODEV)
    )
}

/// Open every rule path and build the ruleset (supervisor side).
/// `protected_parents` are used by the Seatbelt backend only: Landlock
/// protects by the pre-launch check ([`crate::protect::check`]).
pub fn prepare(
    backend: Backend,
    profile: &Profile,
    _protected_parents: &[std::path::PathBuf],
) -> Result<Prepared, PrepareError> {
    let mut unscoped = Ruleset::default()
        .handle_access(AccessFs::from_all(TARGET_ABI))
        .map_err(ruleset_error)?;
    if backend.scope() {
        unscoped = unscoped
            .scope(Scope::Signal | Scope::AbstractUnixSocket)
            .map_err(ruleset_error)?;
    }
    let mut ruleset = unscoped.create().map_err(ruleset_error)?;
    let mut writable_roots = Vec::new();
    let cap_last = read_cap_last()?;
    for rule in &profile.rules {
        let shown = rule.path.display().to_string();
        let fd = match PathFd::new(&rule.path) {
            Ok(fd) => fd,
            Err(PathFdError::OpenCall { source, .. })
                if !rule.required && absent_on_this_host(&source) =>
            {
                continue;
            }
            Err(error) => {
                return Err(PrepareError::Path {
                    path: shown,
                    reason: error.to_string(),
                });
            }
        };
        let is_dir = Path::new(&rule.path).is_dir();
        if rule.access != Access::Read {
            // Keep the object the rule is built from: the #321 pre-launch
            // check reads it, not a second lookup of the same name.
            let bound = fd
                .as_fd()
                .try_clone_to_owned()
                .map_err(|error| PrepareError::Path {
                    path: shown.clone(),
                    reason: error.to_string(),
                })?;
            writable_roots.push(bound);
        }
        ruleset = ruleset
            .add_rule(PathBeneath::new(fd, rights(rule.access, is_dir)))
            .map_err(ruleset_error)?;
    }
    let raw_ruleset = if profile.proc_self {
        let clone = ruleset
            .try_clone()
            .map_err(|error| PrepareError::Ruleset(error.to_string()))?;
        let fd: Option<OwnedFd> = clone.into();
        Some(fd.ok_or_else(|| PrepareError::Ruleset("kernel returned no ruleset fd".into()))?)
    } else {
        None
    };
    Ok(Prepared {
        ruleset: Some(ruleset),
        raw_ruleset,
        proc_self: profile.proc_self,
        writable_roots,
        cap_last,
        isolation: (profile.network == crate::network::Network::Isolated)
            .then(crate::network::Isolation::new),
    })
}

/// `struct landlock_path_beneath_attr` (packed in the kernel UAPI).
#[repr(C, packed)]
struct PathBeneathAttr {
    allowed_access: u64,
    parent_fd: i32,
}

const LANDLOCK_RULE_PATH_BENEATH: libc::c_int = 1;

fn add_proc_self_rule(ruleset_fd: RawFd) -> io::Result<()> {
    // SAFETY: a NUL-terminated literal; O_PATH opens no file content.
    let fd = unsafe {
        libc::open(
            c"/proc/self".as_ptr(),
            libc::O_PATH | libc::O_CLOEXEC | libc::O_DIRECTORY,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let attr = PathBeneathAttr {
        allowed_access: proc_self_rights(),
        parent_fd: fd,
    };
    // SAFETY: `attr` lives on this stack frame for the duration of the call
    // and has the kernel's packed layout.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_landlock_add_rule,
            ruleset_fd,
            LANDLOCK_RULE_PATH_BENEATH,
            std::ptr::addr_of!(attr),
            0u32,
        )
    };
    let error = io::Error::last_os_error();
    // SAFETY: `fd` was opened above and is closed exactly once.
    unsafe { libc::close(fd) };
    if rc != 0 {
        return Err(error);
    }
    Ok(())
}

/// `struct __user_cap_header_struct` / `__user_cap_data_struct`.
#[repr(C)]
struct CapHeader {
    version: u32,
    pid: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CapData {
    effective: u32,
    permitted: u32,
    inheritable: u32,
}

const LINUX_CAPABILITY_VERSION_3: u32 = 0x2008_0522;

const CAP_SETPCAP: u32 = 8;

/// Whether capability `cap` is in an effective set given as two words.
fn has_cap(effective: [u32; 2], cap: u32) -> bool {
    let word = usize::try_from(cap / 32).unwrap_or(2);
    effective
        .get(word)
        .is_some_and(|bits| bits & (1 << (cap % 32)) != 0)
}

/// Whether one `PR_CAPBSET_DROP` result is acceptable. Without
/// CAP_SETPCAP the bounding drop is skipped (the kernel would refuse it and
/// the set cannot be used to regain capabilities after the capset below);
/// with it, every supported capability must drop.
fn bounding_drop_ok(has_setpcap: bool, rc: libc::c_int) -> bool {
    !has_setpcap || rc == 0
}

/// Whether the ambient clear result is acceptable: success, or EINVAL from
/// a kernel without ambient capabilities (nothing to clear).
fn ambient_clear_ok(rc: libc::c_int, errno: i32) -> bool {
    rc == 0 || errno == libc::EINVAL
}

fn current_effective() -> io::Result<[u32; 2]> {
    let header = CapHeader {
        version: LINUX_CAPABILITY_VERSION_3,
        pid: 0,
    };
    let mut data = [CapData {
        effective: 0,
        permitted: 0,
        inheritable: 0,
    }; 2];
    // SAFETY: both structures live on this stack frame with the UAPI layout.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_capget,
            std::ptr::addr_of!(header),
            data.as_mut_ptr(),
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok([data[0].effective, data[1].effective])
}

/// Drop every capability: bounding set (required when CAP_SETPCAP is held,
/// skipped without it), ambient set, and the effective/permitted/inheritable
/// sets. Any required step that fails fails the spawn.
fn drop_capabilities(cap_last: u32) -> io::Result<()> {
    let has_setpcap = has_cap(current_effective()?, CAP_SETPCAP);
    if has_setpcap {
        for cap in 0..=cap_last {
            // SAFETY: prctl with integer arguments.
            let rc = unsafe { libc::prctl(libc::PR_CAPBSET_DROP, cap, 0, 0, 0) };
            if !bounding_drop_ok(has_setpcap, rc) {
                return Err(io::Error::last_os_error());
            }
        }
    }
    // SAFETY: as above.
    let rc = unsafe {
        libc::prctl(
            libc::PR_CAP_AMBIENT,
            libc::PR_CAP_AMBIENT_CLEAR_ALL,
            0,
            0,
            0,
        )
    };
    if !ambient_clear_ok(rc, if rc == 0 { 0 } else { errno_now() }) {
        return Err(io::Error::last_os_error());
    }
    let header = CapHeader {
        version: LINUX_CAPABILITY_VERSION_3,
        pid: 0,
    };
    let data = [CapData {
        effective: 0,
        permitted: 0,
        inheritable: 0,
    }; 2];
    // SAFETY: both structures live on this stack frame with the UAPI layout.
    let rc = unsafe { libc::syscall(libc::SYS_capset, std::ptr::addr_of!(header), data.as_ptr()) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn errno_now() -> i32 {
    io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

impl Prepared {
    /// Descriptors of every write rule actually granted (run paths and
    /// system entries such as `/dev/shm`), the objects the rules bind.
    pub fn writable_roots(&self) -> &[OwnedFd] {
        &self.writable_roots
    }

    /// The command line as given: Landlock confines in the child.
    pub fn command_line(
        &self,
        program: &std::ffi::OsString,
        args: &[std::ffi::OsString],
    ) -> (std::ffi::OsString, Vec<std::ffi::OsString>) {
        (program.clone(), args.to_vec())
    }

    /// Confine the calling process. Runs in the child between `fork` and
    /// `exec`: only system calls, no allocation on the success path.
    pub fn confine_in_child(&mut self) -> io::Result<()> {
        let failed = || io::Error::from_raw_os_error(RESTRICT_FAILED_ERRNO);
        // The network namespace first: entering it may need the capabilities
        // (or the user namespace) the next steps drop (§32.x).
        if let Some(isolation) = &self.isolation {
            isolation.enter().map_err(|_| {
                io::Error::from_raw_os_error(crate::network::ISOLATION_FAILED_ERRNO)
            })?;
        }
        drop_capabilities(self.cap_last).map_err(|_| failed())?;
        if self.proc_self {
            let raw = self.raw_ruleset.as_ref().ok_or_else(failed)?.as_raw_fd();
            add_proc_self_rule(raw).map_err(|_| failed())?;
        }
        // SAFETY: prctl with constant integer arguments.
        if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
            return Err(failed());
        }
        let ruleset = self.ruleset.take().ok_or_else(failed)?;
        let status = ruleset.restrict_self().map_err(|_| failed())?;
        if status.ruleset == RulesetStatus::NotEnforced || !status.no_new_privs {
            return Err(failed());
        }
        Ok(())
    }
}

pub(crate) const CGROUP2_SUPER_MAGIC: u64 = 0x6367_7270;

fn unescape_mountinfo_bytes(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && bytes[i + 1..i + 4]
                .iter()
                .all(|b| (b'0'..=b'7').contains(b))
        {
            let val =
                ((bytes[i + 1] - b'0') << 6) | ((bytes[i + 2] - b'0') << 3) | (bytes[i + 3] - b'0');
            out.push(val);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

fn split_mountinfo_sep(line: &[u8]) -> Option<(&[u8], &[u8])> {
    let sep = b" - ";
    line.windows(sep.len())
        .position(|w| w == sep)
        .map(|idx| (&line[..idx], &line[idx + sep.len()..]))
}

fn parse_all_mountinfo_bytes(mountinfo: &[u8]) -> Vec<(PathBuf, Vec<u8>)> {
    let mut entries = Vec::new();
    for line in mountinfo.split(|&b| b == b'\n') {
        let Some((left, right)) = split_mountinfo_sep(line) else {
            continue;
        };
        let Some(fs_type) = right
            .split(|&b| b == b' ' || b == b'\t')
            .find(|part| !part.is_empty())
        else {
            continue;
        };
        let lparts: Vec<&[u8]> = left
            .split(|&b| b == b' ' || b == b'\t')
            .filter(|part| !part.is_empty())
            .collect();
        if lparts.len() < 5 {
            continue;
        }
        let raw_mp = unescape_mountinfo_bytes(lparts[4]);
        let mp = PathBuf::from(OsStr::from_bytes(&raw_mp));
        if mp.is_absolute() {
            entries.push((mp, fs_type.to_vec()));
        }
    }
    entries
}

fn collapse_nested_mounts(mut raw: Vec<PathBuf>) -> Vec<PathBuf> {
    raw.sort();
    raw.dedup();
    let mut pruned: Vec<PathBuf> = Vec::new();
    for mp in raw {
        if pruned.iter().any(|earlier| mp.starts_with(earlier)) {
            continue;
        }
        pruned.push(mp);
    }
    pruned
}

/// Extract all `cgroup2` mount points from raw `/proc/self/mountinfo` bytes
/// (including primary mount and any alias/bind mounts), preserving arbitrary
/// non-UTF-8 mount paths and collapsing descendants of excluded mounts.
pub fn parse_cgroup2_mount_points_bytes(mountinfo: &[u8]) -> Vec<PathBuf> {
    let raw: Vec<PathBuf> = parse_all_mountinfo_bytes(mountinfo)
        .into_iter()
        .filter(|(_, fs_type)| fs_type == b"cgroup2")
        .map(|(mp, _)| mp)
        .collect();
    collapse_nested_mounts(raw)
}

/// Extract all `cgroup2` mount points from `/proc/self/mountinfo` (including
/// primary mount and any alias/bind mounts), normalized and deduplicated with
/// descendants of already-excluded mounts collapsed.
pub fn parse_cgroup2_mount_points(mountinfo: &str) -> Vec<PathBuf> {
    parse_cgroup2_mount_points_bytes(mountinfo.as_bytes())
}

/// Compute the set of strict ancestor directories (including `/`) that must be
/// walked from `/` down to every excluded mount point.
fn strict_ancestors(excluded: &[PathBuf]) -> BTreeSet<PathBuf> {
    let mut ancestors = BTreeSet::new();
    for path in excluded {
        let mut cur = path.as_path();
        while let Some(parent) = cur.parent() {
            ancestors.insert(parent.to_path_buf());
            if parent == Path::new("/") {
                break;
            }
            cur = parent;
        }
    }
    ancestors
}

#[allow(clippy::unnecessary_cast)]
fn path_inode_nofollow(path: &Path) -> Option<(u64, u64)> {
    let fd = open(
        path,
        OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let st = fstat(&fd).ok()?;
    Some((st.st_dev as u64, st.st_ino as u64))
}

#[repr(C)]
struct SockFilter {
    code: u16,
    jt: u8,
    jf: u8,
    k: u32,
}

#[repr(C)]
struct SockFprog {
    len: u16,
    filter: *const SockFilter,
}

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn fnv1a_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

fn fnv1a_bytes(bytes: &[u8]) -> u64 {
    fnv1a_update(FNV_OFFSET_BASIS, bytes)
}

/// Async-signal-safe, zero-allocation re-hash of `/proc/self/mountinfo` right
/// before `landlock_restrict_self` to catch TOCTOU mount changes between
/// `CgroupWriteBlock::prepare()` and child confinement.
fn verify_mountinfo_unchanged(expected_hash: u64) -> io::Result<()> {
    // SAFETY: static NUL-terminated path literal.
    let fd = unsafe {
        libc::open(
            c"/proc/self/mountinfo".as_ptr(),
            libc::O_RDONLY | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(io::Error::from_raw_os_error(RESTRICT_FAILED_ERRNO));
    }
    let mut hash = FNV_OFFSET_BASIS;
    let mut buf = [0u8; 4096];
    let ok = loop {
        // SAFETY: `buf` is a valid stack buffer.
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n > 0 {
            hash = fnv1a_update(hash, &buf[..n as usize]);
            continue;
        }
        if n == 0 {
            break true;
        }
        if io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        break false;
    };
    // SAFETY: closing our valid opened fd.
    unsafe { libc::close(fd) };
    if !ok || hash != expected_hash {
        return Err(io::Error::from_raw_os_error(RESTRICT_FAILED_ERRNO));
    }
    Ok(())
}

/// Install a minimal, zero-allocation seccomp-BPF filter returning `ENOSYS` on
/// `SYS_clone3`.
///
/// Defense-in-depth for CONTRACTS.md §4.3 / §5.4 (IMPLEMENTER-GUIDE §3.11):
/// Linux `clone3(CLONE_INTO_CGROUP)` accepts an `O_PATH` cgroup dirfd and
/// checks DAC `inode_permission` rather than Landlock write mediation. Blocking
/// `SYS_clone3` with `ENOSYS` closes that escape while glibc transparently
/// falls back to `clone()`. Verifies `seccomp_data.arch` against the host ABI
/// (and compat ABI on x86_64/aarch64) and normalizes `SYS_clone3` with
/// `!X32_SYSCALL_BIT`. Caller must already have `PR_SET_NO_NEW_PRIVS` set.
fn install_clone3_enosys_seccomp() -> io::Result<()> {
    const BPF_LD: u16 = 0x00;
    const BPF_W: u16 = 0x00;
    const BPF_ABS: u16 = 0x20;
    const BPF_ALU: u16 = 0x04;
    const BPF_AND: u16 = 0x50;
    const BPF_K: u16 = 0x00;
    const BPF_JMP: u16 = 0x05;
    const BPF_JEQ: u16 = 0x10;
    const BPF_RET: u16 = 0x06;
    const SECCOMP_RET_ALLOW: u32 = 0x7fff_0000;
    const SECCOMP_RET_ERRNO: u32 = 0x0005_0000;
    const X32_SYSCALL_BIT: u32 = 0x4000_0000;
    const SECCOMP_SET_MODE_FILTER: libc::c_long = 1;
    const OFFSET_NR: u32 = 0;
    const OFFSET_ARCH: u32 = 4;

    // Normalize both incoming `nr` and comparison constant so x32 targets
    // (where `SYS_clone3` includes `X32_SYSCALL_BIT`) compare identically.
    // `SYS_clone3` is 435 on aarch64, arm, x86_64, i386, and x32 (after mask).
    let clone3_nr = (libc::SYS_clone3 as u32) & !X32_SYSCALL_BIT;
    let ret_enosys = SECCOMP_RET_ERRNO | ((libc::ENOSYS as u32) & 0x0000_ffff);

    #[cfg(target_arch = "aarch64")]
    const ARCHS: Option<(u32, u32)> = Some((0xC000_00B7, 0x4000_0028)); // AUDIT_ARCH_AARCH64, AUDIT_ARCH_ARM
    #[cfg(target_arch = "x86_64")]
    const ARCHS: Option<(u32, u32)> = Some((0xC000_003E, 0x4000_0003)); // AUDIT_ARCH_X86_64, AUDIT_ARCH_I386
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    const ARCHS: Option<(u32, u32)> = None;

    let rc = if let Some((arch_native, arch_compat)) = ARCHS {
        let filter = [
            // 0: A = seccomp_data.arch
            SockFilter {
                code: BPF_LD | BPF_W | BPF_ABS,
                jt: 0,
                jf: 0,
                k: OFFSET_ARCH,
            },
            // 1: if arch == native -> 3; else -> 2
            SockFilter {
                code: BPF_JMP | BPF_JEQ | BPF_K,
                jt: 1,
                jf: 0,
                k: arch_native,
            },
            // 2: if arch == compat -> 3; else -> 6 (ENOSYS fail-closed on unknown ABI)
            SockFilter {
                code: BPF_JMP | BPF_JEQ | BPF_K,
                jt: 0,
                jf: 3,
                k: arch_compat,
            },
            // 3: A = seccomp_data.nr
            SockFilter {
                code: BPF_LD | BPF_W | BPF_ABS,
                jt: 0,
                jf: 0,
                k: OFFSET_NR,
            },
            // 4: A &= !X32_SYSCALL_BIT
            SockFilter {
                code: BPF_ALU | BPF_AND | BPF_K,
                jt: 0,
                jf: 0,
                k: !X32_SYSCALL_BIT,
            },
            // 5: if A == clone3_nr -> 6 (ENOSYS); else -> 7 (ALLOW)
            SockFilter {
                code: BPF_JMP | BPF_JEQ | BPF_K,
                jt: 0,
                jf: 1,
                k: clone3_nr,
            },
            // 6: return ENOSYS
            SockFilter {
                code: BPF_RET | BPF_K,
                jt: 0,
                jf: 0,
                k: ret_enosys,
            },
            // 7: return ALLOW
            SockFilter {
                code: BPF_RET | BPF_K,
                jt: 0,
                jf: 0,
                k: SECCOMP_RET_ALLOW,
            },
        ];
        let prog = SockFprog {
            len: filter.len() as u16,
            filter: filter.as_ptr(),
        };
        // SAFETY: `prog` points to a valid 8-instruction stack BPF program.
        unsafe {
            libc::syscall(
                libc::SYS_seccomp,
                SECCOMP_SET_MODE_FILTER,
                0 as libc::c_long,
                (&prog as *const SockFprog) as libc::c_long,
            )
        }
    } else {
        let filter = [
            SockFilter {
                code: BPF_LD | BPF_W | BPF_ABS,
                jt: 0,
                jf: 0,
                k: OFFSET_NR,
            },
            SockFilter {
                code: BPF_ALU | BPF_AND | BPF_K,
                jt: 0,
                jf: 0,
                k: !X32_SYSCALL_BIT,
            },
            SockFilter {
                code: BPF_JMP | BPF_JEQ | BPF_K,
                jt: 0,
                jf: 1,
                k: clone3_nr,
            },
            SockFilter {
                code: BPF_RET | BPF_K,
                jt: 0,
                jf: 0,
                k: ret_enosys,
            },
            SockFilter {
                code: BPF_RET | BPF_K,
                jt: 0,
                jf: 0,
                k: SECCOMP_RET_ALLOW,
            },
        ];
        let prog = SockFprog {
            len: filter.len() as u16,
            filter: filter.as_ptr(),
        };
        // SAFETY: `prog` points to a valid 5-instruction stack BPF program.
        unsafe {
            libc::syscall(
                libc::SYS_seccomp,
                SECCOMP_SET_MODE_FILTER,
                0 as libc::c_long,
                (&prog as *const SockFprog) as libc::c_long,
            )
        }
    };
    if rc != 0 {
        return Err(io::Error::from_raw_os_error(RESTRICT_FAILED_ERRNO));
    }
    Ok(())
}

/// Probe in a short-lived forked child that `PR_SET_NO_NEW_PRIVS` +
/// `SECCOMP_SET_MODE_FILTER` (`clone3 -> ENOSYS`) is permitted by the kernel
/// and host policy. Used by Grade A `Root::init` so hosts blocking seccomp
/// fail clearly with `no_scope` (exit 78) rather than at worker spawn time.
pub(crate) fn probe_clone3_seccomp() -> Result<(), String> {
    // SAFETY: the child executes only async-signal-safe syscalls
    // (`prctl`, `syscall(SYS_seccomp)`, `_exit`) with zero heap allocation.
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        return Err(format!(
            "cannot fork seccomp probe child: {}",
            io::Error::last_os_error()
        ));
    }
    if pid == 0 {
        // SAFETY: async-signal-safe prctl + seccomp + _exit.
        let nnp = unsafe {
            libc::prctl(
                libc::PR_SET_NO_NEW_PRIVS,
                1 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
            )
        };
        if nnp != 0 {
            unsafe { libc::_exit(2) };
        }
        let code = match install_clone3_enosys_seccomp() {
            Ok(()) => 0,
            Err(_) => 3,
        };
        unsafe { libc::_exit(code) };
    }
    let mut status: libc::c_int = 0;
    loop {
        // SAFETY: reaping our direct probe child.
        let rc = unsafe { libc::waitpid(pid, &mut status, 0) };
        if rc == pid {
            break;
        }
        if rc < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        return Err(format!(
            "waitpid on seccomp probe child failed: {}",
            io::Error::last_os_error()
        ));
    }
    if libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0 {
        Ok(())
    } else {
        Err(
            "seccomp filter (SECCOMP_SET_MODE_FILTER for clone3 restriction) is not available"
                .to_owned(),
        )
    }
}

/// Pre-built Landlock ruleset blocking filesystem writes to ALL `cgroup2` mount
/// points visible in `/proc/self/mountinfo` (and bind-mount aliases sharing an
/// inode with any `cgroup2` mount or its ancestors) while allowing writes on
/// every sibling subtree from `/` down to each mount point (CONTRACTS.md §5.4).
///
/// Mount-topology assumption: Landlock `PathBeneath` rules inherit across mount
/// boundaries. [`apply_in_child`] re-hashes `/proc/self/mountinfo` immediately
/// before `landlock_restrict_self` (failing closed if mount topology changed
/// between `prepare()` and child confinement), and `PR_SET_NO_NEW_PRIVS`
/// prevents the confined worker from calling `mount(2)`. The host/container
/// mount namespace is assumed not to add new `cgroup2` mounts beneath worker-
/// writable directories after the worker is launched.
///
/// Constructed in the supervisor before `fork()`; [`apply_in_child`] issues
/// only async-signal-safe syscalls (`open`/`read`/`close` mountinfo check,
/// `prctl(PR_SET_NO_NEW_PRIVS)`, `landlock_restrict_self`, and
/// `seccomp(SECCOMP_SET_MODE_FILTER)` returning `ENOSYS` for `SYS_clone3`)
/// with zero heap allocation.
pub struct CgroupWriteBlock {
    ruleset_fd: OwnedFd,
    mountinfo_hash: u64,
}

impl CgroupWriteBlock {
    /// Prepare the Landlock cgroup2 write-blocking ruleset on the supervisor side.
    pub fn prepare() -> Result<Self, PrepareError> {
        let backend = probe();
        if !backend.is_available() {
            return Err(PrepareError::Ruleset(format!(
                "landlock ABI >= {} required for cgroup2 write blocking (got {:?})",
                crate::REQUIRED_ABI,
                backend.abi()
            )));
        }
        let mountinfo_bytes = std::fs::read("/proc/self/mountinfo")
            .map_err(|e| PrepareError::Ruleset(format!("cannot read /proc/self/mountinfo: {e}")))?;
        let mountinfo_hash = fnv1a_bytes(&mountinfo_bytes);
        let all_mounts = parse_all_mountinfo_bytes(&mountinfo_bytes);
        let initial_cgroup2: Vec<PathBuf> = all_mounts
            .iter()
            .filter(|(_, fs_type)| fs_type == b"cgroup2")
            .map(|(mp, _)| mp.clone())
            .collect();
        let mut excluded_vec = collapse_nested_mounts(initial_cgroup2);
        if excluded_vec.is_empty() {
            return Err(PrepareError::Ruleset(
                "no cgroup2 mount point found in /proc/self/mountinfo".to_owned(),
            ));
        }
        if excluded_vec.iter().any(|p| p == Path::new("/")) {
            return Err(PrepareError::Ruleset(
                "refusing to build cgroup2 write block with '/' mounted as cgroup2".to_owned(),
            ));
        }

        // Fixed-point inode exclusion: Landlock rules attach to inodes, so a
        // bind-mount alias of any cgroup2 mount OR any of its ancestor inodes
        // (e.g. `/sys/fs` bind-mounted elsewhere) must never receive a write
        // rule either.
        let mut excluded_set: BTreeSet<PathBuf> = excluded_vec.iter().cloned().collect();
        let mut ancestors = strict_ancestors(&excluded_vec);
        let mut blocked_inodes: BTreeSet<(u64, u64)> = BTreeSet::new();
        for path in excluded_set.iter().chain(ancestors.iter()) {
            if let Some(id) = path_inode_nofollow(path) {
                blocked_inodes.insert(id);
            }
        }
        loop {
            let mut added = false;
            for (mp, _) in &all_mounts {
                if mp == Path::new("/") || excluded_set.contains(mp) || ancestors.contains(mp) {
                    continue;
                }
                if let Some(id) = path_inode_nofollow(mp)
                    && blocked_inodes.contains(&id)
                {
                    excluded_set.insert(mp.clone());
                    let mut cur = mp.as_path();
                    while let Some(parent) = cur.parent() {
                        let pbuf = parent.to_path_buf();
                        if ancestors.insert(pbuf.clone())
                            && let Some(pid) = path_inode_nofollow(&pbuf)
                        {
                            blocked_inodes.insert(pid);
                        }
                        if parent == Path::new("/") {
                            break;
                        }
                        cur = parent;
                    }
                    added = true;
                }
            }
            if !added {
                break;
            }
        }
        excluded_vec = collapse_nested_mounts(excluded_set.into_iter().collect());
        let excluded_set: BTreeSet<PathBuf> = excluded_vec.iter().cloned().collect();
        let ancestors = strict_ancestors(&excluded_vec);
        for path in excluded_set.iter().chain(ancestors.iter()) {
            if let Some(id) = path_inode_nofollow(path) {
                blocked_inodes.insert(id);
            }
        }

        let write_dir_rights = AccessFs::from_write(ABI::V3);
        let write_file_rights = write_dir_rights & AccessFs::from_file(ABI::V3);

        let mut ruleset = Ruleset::default()
            .set_compatibility(CompatLevel::HardRequirement)
            .handle_access(write_dir_rights)
            .map_err(ruleset_error)?
            .create()
            .map_err(ruleset_error)?;

        for dir in &ancestors {
            let entries = std::fs::read_dir(dir).map_err(|e| PrepareError::Path {
                path: dir.display().to_string(),
                reason: format!("cannot enumerate ancestor dir for landlock siblings: {e}"),
            })?;
            for entry in entries {
                let entry = match entry {
                    Ok(e) => e,
                    Err(_) => continue,
                };
                let child = entry.path();
                if excluded_set.contains(&child) || ancestors.contains(&child) {
                    continue;
                }
                let fd = match open(
                    &child,
                    OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                    Mode::empty(),
                ) {
                    Ok(fd) => fd,
                    Err(
                        rustix::io::Errno::NOENT
                        | rustix::io::Errno::LOOP
                        | rustix::io::Errno::ACCESS
                        | rustix::io::Errno::PERM
                        | rustix::io::Errno::NXIO
                        | rustix::io::Errno::NODEV,
                    ) => continue,
                    Err(errno) => {
                        return Err(PrepareError::Path {
                            path: child.display().to_string(),
                            reason: io::Error::from(errno).to_string(),
                        });
                    }
                };
                let st = match fstat(&fd) {
                    Ok(st) => st,
                    Err(_) => continue,
                };
                let ftype = FileType::from_raw_mode(st.st_mode);
                if ftype.is_symlink() {
                    continue;
                }
                #[allow(clippy::unnecessary_cast)]
                if blocked_inodes.contains(&(st.st_dev as u64, st.st_ino as u64)) {
                    continue;
                }
                #[allow(clippy::unnecessary_cast)]
                if fstatfs(&fd).is_ok_and(|fs| (fs.f_type as u64) == CGROUP2_SUPER_MAGIC) {
                    continue;
                }
                let allowed = if ftype.is_dir() {
                    write_dir_rights
                } else {
                    write_file_rights
                };
                if allowed.is_empty() {
                    continue;
                }
                ruleset = ruleset
                    .add_rule(PathBeneath::new(fd, allowed))
                    .map_err(ruleset_error)?;
            }
        }

        let ruleset_fd: Option<OwnedFd> = ruleset.into();
        let ruleset_fd = ruleset_fd.ok_or_else(|| {
            PrepareError::Ruleset("kernel returned no landlock ruleset fd".to_owned())
        })?;
        Ok(Self {
            ruleset_fd,
            mountinfo_hash,
        })
    }

    /// Enforce the pre-built cgroup2 write block and `clone3 -> ENOSYS`
    /// seccomp filter on the calling process. Re-verifies `/proc/self/mountinfo`
    /// has not changed since [`prepare`]. Runs in the child between `fork` and
    /// `exec`: async-signal-safe, zero heap allocation.
    pub fn apply_in_child(&self) -> io::Result<()> {
        verify_mountinfo_unchanged(self.mountinfo_hash)?;
        // SAFETY: prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) takes c_ulong args.
        if unsafe {
            libc::prctl(
                libc::PR_SET_NO_NEW_PRIVS,
                1 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
            )
        } != 0
        {
            return Err(io::Error::from_raw_os_error(RESTRICT_FAILED_ERRNO));
        }
        // SAFETY: landlock_restrict_self(fd, 0) operates on our valid owned ruleset fd.
        let rc = unsafe {
            libc::syscall(
                libc::SYS_landlock_restrict_self,
                self.ruleset_fd.as_raw_fd() as libc::c_long,
                0 as libc::c_long,
            )
        };
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(RESTRICT_FAILED_ERRNO));
        }
        install_clone3_enosys_seccomp()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::launchable;

    #[test]
    fn abi_below_the_minimum_is_no_backend() {
        assert_eq!(classify_abi(-1), Backend::Unavailable { abi: None });
        assert_eq!(classify_abi(0), Backend::Unavailable { abi: None });
        assert_eq!(classify_abi(1), Backend::Unavailable { abi: Some(1) });
        assert_eq!(classify_abi(2), Backend::Unavailable { abi: Some(2) });
        assert_eq!(classify_abi(3), Backend::Landlock { abi: 3 });
        assert_eq!(classify_abi(7), Backend::Landlock { abi: 7 });
    }

    #[test]
    fn scope_is_shown_from_abi_6_and_never_refuses() {
        assert!(!classify_abi(3).scope());
        assert!(!classify_abi(5).scope());
        assert!(classify_abi(5).is_available());
        assert!(classify_abi(6).scope());
        assert!(!classify_abi(2).scope());
    }

    #[test]
    fn no_backend_means_an_empty_launchable_list() {
        let candidates = vec!["fixture-reviewer-a", "fixture-reviewer-b"];
        assert!(launchable(Backend::Unavailable { abi: None }, candidates.clone()).is_empty());
        assert!(launchable(classify_abi(1), candidates.clone()).is_empty());
        assert!(
            launchable(classify_abi(2), candidates.clone()).is_empty(),
            "ABI 2 cannot stop truncate(2)"
        );
        assert_eq!(launchable(classify_abi(3), candidates.clone()), candidates);
    }

    #[test]
    fn read_rights_never_include_a_write_right() {
        let read = rights(Access::Read, true);
        assert!((read & AccessFs::from_write(TARGET_ABI)).is_empty());
        assert!(read.contains(AccessFs::Execute));
        let device = rights(Access::Device, false);
        assert!(!device.contains(AccessFs::Execute));
        assert!(device.contains(AccessFs::WriteFile) && device.contains(AccessFs::Truncate));
        let write = rights(Access::ReadWrite, true);
        assert!(write.contains(AccessFs::Refer) && write.contains(AccessFs::MakeSym));
        for access in [Access::Read, Access::ReadWrite, Access::Device] {
            for is_dir in [true, false] {
                assert!((rights(access, is_dir) & never_granted()).is_empty());
            }
        }
        assert!(AccessFs::from_all(TARGET_ABI).contains(never_granted()));
    }

    #[test]
    fn bounding_drop_is_required_only_with_setpcap() {
        assert!(has_cap([1 << 8, 0], CAP_SETPCAP));
        assert!(!has_cap([0xffff_feff, 0xffff_ffff], CAP_SETPCAP));
        assert!(has_cap([0, 1], 32));
        assert!(!has_cap([u32::MAX, u32::MAX], 64));
        assert!(bounding_drop_ok(true, 0));
        assert!(
            !bounding_drop_ok(true, -1),
            "held CAP_SETPCAP but the drop failed"
        );
        assert!(bounding_drop_ok(false, -1), "skipped without CAP_SETPCAP");
        assert!(ambient_clear_ok(0, 0));
        assert!(ambient_clear_ok(-1, libc::EINVAL));
        assert!(!ambient_clear_ok(-1, libc::EPERM));
    }

    #[test]
    fn handled_rights_include_refer_from_the_minimum_abi() {
        assert!(AccessFs::from_all(TARGET_ABI).contains(AccessFs::Refer));
        assert_eq!(std::mem::size_of::<PathBeneathAttr>(), 12);
    }

    #[test]
    fn parse_cgroup2_mount_points_bytes_tolerates_non_utf8_unrelated_mounts() {
        let mut raw = Vec::new();
        raw.extend_from_slice(b"10 1 0:9 / /mnt/bad\xffname rw - tmpfs tmpfs rw\n");
        raw.extend_from_slice(b"28 22 0:26 / /sys/fs/cgroup rw,nosuid - cgroup2 cgroup2 rw\n");
        raw.extend_from_slice(b"99 22 0:26 / /tmp/alias\\040cg rw - cgroup2 cgroup2 rw\n");
        let mounts = parse_cgroup2_mount_points_bytes(&raw);
        assert_eq!(
            mounts,
            vec![
                PathBuf::from("/sys/fs/cgroup"),
                PathBuf::from("/tmp/alias cg")
            ]
        );
    }

    #[test]
    fn parse_cgroup2_mount_points_handles_aliases_spaces_and_nesting() {
        let mi = "35 29 0:30 / /sys/fs/cgroup rw,nosuid,nodev,noexec,relatime shared:8 - cgroup2 cgroup2 rw,nsdelegate\n41 29 0:1 / /proc rw - proc proc rw\n62 29 0:30 / /tmp/alias\\040cg rw - cgroup2 none rw\n63 29 0:30 /sub /tmp/alias\\040cg/nested rw - cgroup2 none rw\n64 29 0:30 / /sys/fs/cgroup rw - cgroup2 cgroup2 rw\n";
        let pts = parse_cgroup2_mount_points(mi);
        assert_eq!(
            pts,
            vec![
                PathBuf::from("/sys/fs/cgroup"),
                PathBuf::from("/tmp/alias cg"),
            ]
        );
        let anc = strict_ancestors(&pts);
        assert!(anc.contains(Path::new("/")));
        assert!(anc.contains(Path::new("/sys")));
        assert!(anc.contains(Path::new("/sys/fs")));
        assert!(anc.contains(Path::new("/tmp")));
        assert!(!anc.contains(Path::new("/sys/fs/cgroup")));
        assert!(!anc.contains(Path::new("/tmp/alias cg")));
    }
}
