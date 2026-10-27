//! Landlock backend: ABI probe, ruleset construction and the `pre_exec`
//! confinement step (design §9).
//!
//! Everything that can fail or allocate (opening rule paths, creating the
//! ruleset, adding rules) happens in the supervisor before `fork`. The child
//! side between `fork` and `exec` only makes system calls: open `/proc/self`
//! and add that one rule, `prctl(PR_SET_NO_NEW_PRIVS)`, and
//! `landlock_restrict_self`.

use std::io;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::path::Path;

use landlock::{
    ABI, Access as _, AccessFs, BitFlags, PathBeneath, PathFd, PathFdError, Ruleset,
    RulesetAttr as _, RulesetCreated, RulesetCreatedAttr as _, RulesetError, RulesetStatus,
};

use crate::profile::{Access, Profile};

/// Minimum Landlock ABI (`[추정]` in §9: ABI 2 adds `REFER`, which closes
/// rename and link across hierarchies).
pub const REQUIRED_ABI: u32 = 2;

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

fn rights(access: Access, is_dir: bool) -> BitFlags<AccessFs> {
    let read = AccessFs::from_read(TARGET_ABI);
    let all = AccessFs::from_all(TARGET_ABI);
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
pub fn prepare(profile: &Profile) -> Result<Prepared, PrepareError> {
    let mut ruleset = Ruleset::default()
        .handle_access(AccessFs::from_all(TARGET_ABI))
        .map_err(ruleset_error)?
        .create()
        .map_err(ruleset_error)?;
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

impl Prepared {
    /// Confine the calling process. Runs in the child between `fork` and
    /// `exec`: only system calls, no allocation on the success path.
    pub fn confine_in_child(&mut self) -> io::Result<()> {
        let failed = || io::Error::from_raw_os_error(RESTRICT_FAILED_ERRNO);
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
        assert_eq!(classify_abi(2), Backend::Landlock { abi: 2 });
        assert_eq!(classify_abi(7), Backend::Landlock { abi: 7 });
    }

    #[test]
    fn no_backend_means_an_empty_launchable_list() {
        let candidates = vec!["fixture-reviewer-a", "fixture-reviewer-b"];
        assert!(launchable(Backend::Unavailable { abi: None }, candidates.clone()).is_empty());
        assert!(launchable(Backend::Unavailable { abi: Some(1) }, candidates.clone()).is_empty());
        assert_eq!(
            launchable(Backend::Landlock { abi: 2 }, candidates.clone()),
            candidates
        );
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
    }

    #[test]
    fn handled_rights_include_refer_from_the_minimum_abi() {
        assert!(AccessFs::from_all(TARGET_ABI).contains(AccessFs::Refer));
        assert_eq!(std::mem::size_of::<PathBeneathAttr>(), 12);
    }
}
