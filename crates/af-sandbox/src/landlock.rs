//! The Landlock backend (Linux; design §9, §32.x feat/1b-darwin-port moved it
//! out of `backend` unchanged so that the crate builds on other systems).

use std::io;
use std::os::fd::{AsFd, AsRawFd, OwnedFd, RawFd};
use std::path::Path;

use std::collections::BTreeSet;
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

const CGROUP2_SUPER_MAGIC: u64 = 0x6367_7270;

fn unescape_mountinfo(raw: &str) -> String {
    let bytes = raw.as_bytes();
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
    String::from_utf8_lossy(&out).into_owned()
}

/// Extract all `cgroup2` mount points from `/proc/self/mountinfo` (including
/// primary mount and any alias/bind mounts), normalized and deduplicated with
/// descendants of already-excluded mounts collapsed.
pub fn parse_cgroup2_mount_points(mountinfo: &str) -> Vec<PathBuf> {
    let mut raw: Vec<PathBuf> = Vec::new();
    for line in mountinfo.split('\n') {
        let Some((left, right)) = line.split_once(" - ") else {
            continue;
        };
        let fs_type = right.split([' ', '\t']).find(|part| !part.is_empty());
        if fs_type != Some("cgroup2") {
            continue;
        }
        let lparts: Vec<&str> = left
            .split([' ', '\t'])
            .filter(|part| !part.is_empty())
            .collect();
        if lparts.len() < 5 {
            continue;
        }
        let mp = PathBuf::from(unescape_mountinfo(lparts[4]));
        if mp.is_absolute() {
            raw.push(mp);
        }
    }
    raw.sort();
    raw.dedup();
    // Drop any mount point that is already beneath an earlier excluded mount point.
    let mut pruned: Vec<PathBuf> = Vec::new();
    for mp in raw {
        if pruned.iter().any(|earlier| mp.starts_with(earlier)) {
            continue;
        }
        pruned.push(mp);
    }
    pruned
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

/// Pre-built Landlock ruleset blocking filesystem writes to ALL `cgroup2` mount
/// points visible in `/proc/self/mountinfo` while allowing writes on every
/// sibling subtree from `/` down to each mount point (CONTRACTS.md §5.4).
///
/// Constructed in the supervisor before `fork()`; [`apply_in_child`] issues
/// only async-signal-safe syscalls (`prctl(PR_SET_NO_NEW_PRIVS)` and
/// `landlock_restrict_self`) with zero heap allocation.
pub struct CgroupWriteBlock {
    ruleset_fd: OwnedFd,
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
        let mountinfo = std::fs::read_to_string("/proc/self/mountinfo")
            .map_err(|e| PrepareError::Ruleset(format!("cannot read /proc/self/mountinfo: {e}")))?;
        let excluded = parse_cgroup2_mount_points(&mountinfo);
        if excluded.is_empty() {
            return Err(PrepareError::Ruleset(
                "no cgroup2 mount point found in /proc/self/mountinfo".to_owned(),
            ));
        }
        if excluded.iter().any(|p| p == Path::new("/")) {
            return Err(PrepareError::Ruleset(
                "refusing to build cgroup2 write block with '/' mounted as cgroup2".to_owned(),
            ));
        }

        let write_dir_rights = AccessFs::from_write(ABI::V3);
        let write_file_rights = write_dir_rights & AccessFs::from_file(ABI::V3);

        let mut ruleset = Ruleset::default()
            .set_compatibility(CompatLevel::HardRequirement)
            .handle_access(write_dir_rights)
            .map_err(ruleset_error)?
            .create()
            .map_err(ruleset_error)?;

        let excluded_set: BTreeSet<PathBuf> = excluded.iter().cloned().collect();
        let ancestors = strict_ancestors(&excluded);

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
                // Open with O_PATH | O_NOFOLLOW | O_CLOEXEC: never follow
                // symlinks (a symlink pointing into cgroup2 must never receive
                // a write rule).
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
                // Defense-in-depth: never allow writes on any cgroup2 fd even
                // if mounted concurrently after reading mountinfo.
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
        Ok(Self { ruleset_fd })
    }

    /// Enforce the pre-built cgroup2 write block on the calling process.
    /// Runs in the child between `fork` and `exec`: async-signal-safe, zero
    /// heap allocation.
    pub fn apply_in_child(&self) -> io::Result<()> {
        // SAFETY: prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) takes integer constants.
        if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
            return Err(io::Error::from_raw_os_error(RESTRICT_FAILED_ERRNO));
        }
        // SAFETY: landlock_restrict_self(fd, 0) operates on our valid owned ruleset fd.
        let rc = unsafe {
            libc::syscall(
                libc::SYS_landlock_restrict_self,
                self.ruleset_fd.as_raw_fd(),
                0u32,
            )
        };
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(RESTRICT_FAILED_ERRNO));
        }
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
