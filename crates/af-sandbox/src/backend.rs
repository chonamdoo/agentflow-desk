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

//!
//! The Landlock implementation is [`crate::landlock`] (Linux). On other
//! systems this crate has no backend yet: [`probe`] reports none, so nothing
//! is launchable and the controller blocks instead of running unconfined
//! (§32.x feat/1b-darwin-port; the Seatbelt backend follows).

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
use std::io;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
use std::os::fd::OwnedFd;

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
use crate::profile::Profile;

#[cfg(target_os = "linux")]
pub use crate::landlock::{Prepared, prepare, probe};

/// Minimum Landlock ABI (§9 v2.10.2): ABI 3 adds `TRUNCATE`; below it a
/// protected file can be emptied with `truncate(2)`, so ABI < 3 is the same
/// as no backend.
pub const REQUIRED_ABI: u32 = 3;

/// First ABI with scopes (`Signal`, `AbstractUnixSocket`).
pub const SCOPE_ABI: u32 = 6;

/// errno the child reports when confinement itself failed, so that it is
/// never mistaken for an `exec` failure.
pub const RESTRICT_FAILED_ERRNO: i32 = libc::ENOTRECOVERABLE;

/// Result of the capability probe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// Landlock with the kernel-reported ABI (>= [`REQUIRED_ABI`]).
    Landlock { abi: u32 },
    /// macOS Seatbelt through `/usr/bin/sandbox-exec` (§32.x
    /// feat/1b-darwin-port).
    Seatbelt,
    /// No usable backend. `abi` is the kernel's answer when it gave one
    /// (an ABI below the minimum), `None` when Landlock is absent.
    Unavailable { abi: Option<u32> },
}

impl Backend {
    pub fn is_available(self) -> bool {
        matches!(self, Backend::Landlock { .. } | Backend::Seatbelt)
    }

    /// The backend's name (`None` when unavailable).
    pub fn name(self) -> Option<&'static str> {
        match self {
            Backend::Landlock { .. } => Some("landlock"),
            Backend::Seatbelt => Some("seatbelt"),
            Backend::Unavailable { .. } => None,
        }
    }

    pub fn abi(self) -> Option<u32> {
        match self {
            Backend::Landlock { abi } => Some(abi),
            Backend::Unavailable { abi } => abi,
            Backend::Seatbelt => None,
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

/// A backend absent -> nothing is launchable (§9: an empty launchable
/// reviewer list, then `blocked(review_unavailable)` in the review PR).
pub fn launchable<T>(backend: Backend, candidates: Vec<T>) -> Vec<T> {
    if backend.is_available() {
        candidates
    } else {
        Vec::new()
    }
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

/// macOS: the Seatbelt backend (§32.x feat/1b-darwin-port).
#[cfg(target_os = "macos")]
pub use crate::seatbelt::{Prepared, prepare, probe};

/// No backend on this system (§32.x feat/1b-darwin-port).
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn probe() -> Backend {
    Backend::Unavailable { abi: None }
}

/// Never prepared: [`probe`] reports no backend, and `execute` refuses
/// before it gets here.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn prepare(
    _backend: Backend,
    _profile: &Profile,
    _protected_parents: &[std::path::PathBuf],
) -> Result<Prepared, PrepareError> {
    Err(PrepareError::Ruleset(
        "no sandbox backend on this system".into(),
    ))
}

/// The stub of a prepared confinement (never constructed).
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub struct Prepared {
    writable_roots: Vec<OwnedFd>,
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
impl Prepared {
    pub fn writable_roots(&self) -> &[OwnedFd] {
        &self.writable_roots
    }

    pub fn command_line(
        &self,
        program: &std::ffi::OsString,
        args: &[std::ffi::OsString],
    ) -> (std::ffi::OsString, Vec<std::ffi::OsString>) {
        (program.clone(), args.to_vec())
    }

    pub fn confine_in_child(&mut self) -> io::Result<()> {
        Err(io::Error::from_raw_os_error(RESTRICT_FAILED_ERRNO))
    }
}
