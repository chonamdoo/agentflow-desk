//! Landlock backend: ABI probe, ruleset construction and the `pre_exec`
//! confinement step (design §9).
//!
//! Everything that can fail or allocate (opening rule paths, creating the
//! ruleset, adding rules) happens in the supervisor before `fork`. The child
//! side between `fork` and `exec` only makes system calls: drop every
//! capability, open `/proc/self` and add that one rule,
//! `prctl(PR_SET_NO_NEW_PRIVS)`, and `landlock_restrict_self`.
//!
//! What the backend mediates (§9 v2.10.2): filesystem access beneath the
//! profile's rules (ABI >= 3, including `truncate(2)`), and with ABI >= 6
//! signals and abstract unix sockets towards processes outside the sandbox.
//! It does **not** mediate pathname unix socket `connect` (a same-uid daemon
//! socket stays reachable), network access (an isolated profile gets its own
//! network namespace instead, [`crate::network`]), or — below ABI 6 — signals and
//! abstract sockets; the probe shows that as `scope: false`. Claims about
//! "no writes outside" are about filesystem writes only.

use std::io;
use std::os::fd::{AsFd, AsRawFd, OwnedFd, RawFd};
use std::path::Path;

use landlock::{
    ABI, Access as _, AccessFs, BitFlags, PathBeneath, PathFd, PathFdError, Ruleset,
    RulesetAttr as _, RulesetCreated, RulesetCreatedAttr as _, RulesetError, RulesetStatus, Scope,
};

use crate::profile::{Access, Profile};

/// Minimum Landlock ABI (§9 v2.10.2): ABI 3 adds `TRUNCATE`; below it a
/// protected file can be emptied with `truncate(2)`, so ABI < 3 is the same
/// as no backend.
pub const REQUIRED_ABI: u32 = 3;

/// First ABI with scopes (`Signal`, `AbstractUnixSocket`).
pub const SCOPE_ABI: u32 = 6;

/// The ABI whose filesystem rights the rulesets request. Rights newer than
/// the running kernel are dropped by the crate's best-effort compatibility;
/// the probe guarantees at least [`REQUIRED_ABI`].
const TARGET_ABI: ABI = ABI::V5;

/// errno the child reports when confinement itself failed, so that it is
/// never mistaken for an `exec` failure.
pub const RESTRICT_FAILED_ERRNO: i32 = libc::ENOTRECOVERABLE;

/// Result of the capability probe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// Landlock with the kernel-reported ABI (>= [`REQUIRED_ABI`]).
    Landlock { abi: u32 },
    /// No usable backend. `abi` is the kernel's answer when it gave one
    /// (an ABI below the minimum), `None` when Landlock is absent.
    Unavailable { abi: Option<u32> },
}

impl Backend {
    pub fn is_available(self) -> bool {
        matches!(self, Backend::Landlock { .. })
    }

    pub fn abi(self) -> Option<u32> {
        match self {
            Backend::Landlock { abi } => Some(abi),
            Backend::Unavailable { abi } => abi,
        }
    }

    /// Whether signal and abstract-socket scoping is enforced. `false` is a
    /// display only; it never makes the backend unavailable (§9 (b)).
    pub fn scope(self) -> bool {
        matches!(self, Backend::Landlock { abi } if abi >= SCOPE_ABI)
    }
}

/// Classify a raw `landlock_create_ruleset(NULL, 0, VERSION)` answer.
pub fn classify_abi(raw: i64) -> Backend {
    if raw <= 0 {
        return Backend::Unavailable { abi: None };
    }
    let abi = u32::try_from(raw).unwrap_or(u32::MAX);
    if abi >= REQUIRED_ABI {
        Backend::Landlock { abi }
    } else {
        Backend::Unavailable { abi: Some(abi) }
    }
}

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

/// A backend absent -> nothing is launchable (§9: an empty launchable
/// reviewer list, then `blocked(review_unavailable)` in the review PR).
pub fn launchable<T>(backend: Backend, candidates: Vec<T>) -> Vec<T> {
    if backend.is_available() {
        candidates
    } else {
        Vec::new()
    }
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

/// Why a profile could not be prepared.
#[derive(Debug)]
pub enum PrepareError {
    /// A required run path is missing or unusable.
    Path { path: String, reason: String },
    /// The ruleset could not be created or extended.
    Ruleset(String),
}

impl std::fmt::Display for PrepareError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PrepareError::Path { path, reason } => write!(f, "sandbox path {path}: {reason}"),
            PrepareError::Ruleset(reason) => write!(f, "landlock ruleset: {reason}"),
        }
    }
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
pub fn prepare(backend: Backend, profile: &Profile) -> Result<Prepared, PrepareError> {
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
