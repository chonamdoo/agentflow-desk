//! Network isolation of a confined child (design §9 G-P8, §32.x
//! `feat/1b-network-gates`).
//!
//! An [`Network::Isolated`] child enters a new network namespace between
//! `fork` and `exec`, before its capabilities are dropped and Landlock is
//! applied: `unshare(CLONE_NEWNET)`; when that is refused (EPERM, no
//! `CAP_SYS_ADMIN`), `unshare(CLONE_NEWUSER | CLONE_NEWNET)` with
//! `setgroups` denied and an identity map of its own uid and gid (the uid
//! and gid the process sees do not change). Then the namespace's `lo` is
//! brought up; it is the only interface. Any step failing is a failed
//! entry — the child never runs half isolated, and the caller never falls
//! back to the inherited network.
//!
//! [`probe`] performs the same entry in a forked child that exits right
//! after, so a caller can tell beforehand whether this host can isolate.
//! No external `unshare(1)` is executed.

#[cfg(target_os = "linux")]
use std::io;

/// The network a confined child gets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Network {
    /// The supervisor's network namespace.
    #[default]
    Inherit,
    /// A new network namespace with only `lo` (up).
    Isolated,
}

/// errno the child reports when it could not enter its network namespace,
/// so that it is never mistaken for an `exec` failure.
#[cfg(target_os = "linux")]
pub const ISOLATION_FAILED_ERRNO: i32 = libc::EREMCHG;

/// The same on systems without `EREMCHG` (§32.x feat/1b-darwin-port).
#[cfg(not(target_os = "linux"))]
pub const ISOLATION_FAILED_ERRNO: i32 = libc::ENETDOWN;

#[cfg(target_os = "linux")]
const MAP_LEN: usize = 48;

#[cfg(target_os = "linux")]
/// What the child needs to enter the namespace, prepared before `fork`
/// (the child side only makes system calls).
pub struct Isolation {
    uid_map: [u8; MAP_LEN],
    uid_len: usize,
    gid_map: [u8; MAP_LEN],
    gid_len: usize,
}

#[cfg(target_os = "linux")]
/// `"<id> <id> 1\n"` into a fixed buffer.
fn identity_map(id: u32) -> ([u8; MAP_LEN], usize) {
    let text = format!("{id} {id} 1\n");
    let mut buf = [0u8; MAP_LEN];
    let len = text.len().min(MAP_LEN);
    buf[..len].copy_from_slice(&text.as_bytes()[..len]);
    (buf, len)
}

#[cfg(target_os = "linux")]
fn errno() -> i32 {
    io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

#[cfg(target_os = "linux")]
/// Write `bytes` to a `/proc/self` control file in one `write(2)`.
fn write_control(path: &std::ffi::CStr, bytes: &[u8]) -> Result<(), i32> {
    // SAFETY: a NUL-terminated path; the descriptor is closed below.
    let fd = unsafe { libc::open(path.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(errno());
    }
    // SAFETY: `bytes` is a valid buffer of the given length.
    let written = unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) };
    let error = errno();
    // SAFETY: `fd` was opened above and is closed exactly once.
    unsafe { libc::close(fd) };
    if usize::try_from(written).ok() != Some(bytes.len()) {
        return Err(if error == 0 { libc::EIO } else { error });
    }
    Ok(())
}

#[cfg(target_os = "linux")]
/// `struct ifreq` with the `ifr_flags` member of its union.
#[repr(C)]
struct IfreqFlags {
    name: [libc::c_char; 16],
    flags: libc::c_short,
    pad: [u8; 22],
}

#[cfg(target_os = "linux")]
const SIOCGIFFLAGS: u32 = 0x8913;
#[cfg(target_os = "linux")]
const SIOCSIFFLAGS: u32 = 0x8914;

#[cfg(target_os = "linux")]
/// Bring `lo` of the current network namespace up.
fn loopback_up() -> Result<(), i32> {
    // SAFETY: socket(2) with constant arguments.
    let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(errno());
    }
    let mut req = IfreqFlags {
        name: [0; 16],
        flags: 0,
        pad: [0; 22],
    };
    req.name[0] = b'l' as libc::c_char;
    req.name[1] = b'o' as libc::c_char;
    // SAFETY: `req` has the kernel's `struct ifreq` layout and lives on this
    // stack frame for both calls.
    let result = unsafe {
        if libc::ioctl(fd, SIOCGIFFLAGS as _, std::ptr::addr_of_mut!(req)) != 0 {
            Err(errno())
        } else {
            req.flags |= libc::IFF_UP as libc::c_short;
            if libc::ioctl(fd, SIOCSIFFLAGS as _, std::ptr::addr_of!(req)) != 0 {
                Err(errno())
            } else {
                Ok(())
            }
        }
    };
    // SAFETY: `fd` was opened above and is closed exactly once.
    unsafe { libc::close(fd) };
    result
}

#[cfg(target_os = "linux")]
impl Isolation {
    /// Prepare the entry for this process's uid and gid.
    pub fn new() -> Isolation {
        // SAFETY: getuid/getgid cannot fail.
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        let (uid_map, uid_len) = identity_map(uid);
        let (gid_map, gid_len) = identity_map(gid);
        Isolation {
            uid_map,
            uid_len,
            gid_map,
            gid_len,
        }
    }

    /// Enter a new network namespace whose only interface is `lo`, up.
    /// Runs in the child between `fork` and `exec`: system calls only.
    /// Returns the errno of the step that failed.
    pub fn enter(&self) -> Result<(), i32> {
        // SAFETY: unshare(2) with constant flags.
        if unsafe { libc::unshare(libc::CLONE_NEWNET) } != 0 {
            let first = errno();
            if first != libc::EPERM {
                return Err(first);
            }
            // SAFETY: as above; the forked child is single-threaded.
            if unsafe { libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNET) } != 0 {
                return Err(errno());
            }
            match write_control(c"/proc/self/setgroups", b"deny") {
                // A kernel without the file (< 3.19) needs no denial.
                Ok(()) | Err(libc::ENOENT) => {}
                Err(error) => return Err(error),
            }
            write_control(c"/proc/self/uid_map", &self.uid_map[..self.uid_len])?;
            write_control(c"/proc/self/gid_map", &self.gid_map[..self.gid_len])?;
        }
        loopback_up()
    }
}

#[cfg(target_os = "linux")]
impl Default for Isolation {
    fn default() -> Isolation {
        Isolation::new()
    }
}

#[cfg(target_os = "linux")]
/// Whether this host can give a process its own network namespace: the
/// [`Isolation::enter`] steps in a forked child that exits right after.
/// `Err(Some(errno))` names the step's errno, `Err(None)` a child that did
/// not exit normally.
pub fn probe() -> Result<(), Option<i32>> {
    let isolation = Isolation::new();
    // SAFETY: the child only makes system calls and `_exit`s.
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        return Err(Some(errno()));
    }
    if pid == 0 {
        let code = match isolation.enter() {
            Ok(()) => 0,
            Err(error) => error.clamp(1, 255),
        };
        // SAFETY: terminates the forked child without running destructors.
        unsafe { libc::_exit(code) };
    }
    let mut status: libc::c_int = 0;
    loop {
        // SAFETY: waitpid on the child forked above.
        let rc = unsafe { libc::waitpid(pid, &mut status, 0) };
        if rc == pid {
            break;
        }
        if rc < 0 && errno() == libc::EINTR {
            continue;
        }
        return Err(None);
    }
    if libc::WIFEXITED(status) {
        match libc::WEXITSTATUS(status) {
            0 => Ok(()),
            code => Err(Some(code)),
        }
    } else {
        Err(None)
    }
}

#[cfg(target_os = "linux")]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_maps_name_one_id_onto_itself() {
        let (buf, len) = identity_map(1000);
        assert_eq!(&buf[..len], b"1000 1000 1\n");
        let (buf, len) = identity_map(u32::MAX);
        assert_eq!(&buf[..len], b"4294967295 4294967295 1\n");
    }

    #[test]
    fn ifreq_has_the_kernel_layout() {
        assert_eq!(std::mem::size_of::<IfreqFlags>(), 40);
        assert_eq!(std::mem::offset_of!(IfreqFlags, flags), 16);
    }

    #[test]
    fn the_isolation_errno_is_not_an_exec_errno() {
        for exec in [
            libc::ENOENT,
            libc::EACCES,
            libc::ENOEXEC,
            libc::ENOTDIR,
            libc::ELOOP,
            libc::EPERM,
            crate::backend::RESTRICT_FAILED_ERRNO,
        ] {
            assert_ne!(ISOLATION_FAILED_ERRNO, exec);
        }
    }
}

/// No network isolation on this system yet (§32.x feat/1b-darwin-port): a
/// `none_enforced` run is not pinned, so no gate expects isolation.
#[cfg(not(target_os = "linux"))]
pub fn probe() -> Result<(), Option<i32>> {
    Err(None)
}
