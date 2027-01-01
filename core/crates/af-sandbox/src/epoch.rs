//! OS boot identity for durable managed process ownership (§7.1a).
//! A PID/start pair is meaningful only in its observed boot session. An
//! unavailable or changed epoch is uncertainty, never proof of process death.
use std::{fmt, io, str::FromStr};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootEpoch {
    Linux([u8; 16]),
    Darwin([u8; 16]),
}
impl fmt::Display for BootEpoch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (os, bytes) = match self {
            Self::Linux(b) => ("linux", b),
            Self::Darwin(b) => ("darwin", b),
        };
        write!(f, "{os}:")?;
        for byte in bytes {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}
impl FromStr for BootEpoch {
    type Err = io::Error;
    fn from_str(text: &str) -> io::Result<Self> {
        let (os, value) = text.split_once(':').ok_or_else(invalid)?;
        if value.len() != 32
            || !value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(invalid());
        }
        let bytes = decode(value)?;
        match os {
            "linux" => Ok(Self::Linux(bytes)),
            "darwin" => Ok(Self::Darwin(bytes)),
            _ => Err(invalid()),
        }
    }
}
fn invalid() -> io::Error {
    io::Error::other("OS boot epoch unavailable or invalid")
}
fn decode(text: &str) -> io::Result<[u8; 16]> {
    let mut bytes = [0; 16];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).map_err(|_| invalid())?;
    }
    if bytes == [0; 16] {
        return Err(invalid());
    }
    Ok(bytes)
}
fn uuid(text: &str) -> io::Result<[u8; 16]> {
    let text = text.trim_end_matches('\n');
    if text.len() != 36
        || text.char_indices().any(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                c != '-'
            } else {
                !c.is_ascii_hexdigit()
            }
        })
    {
        return Err(invalid());
    }
    let compact: String = text.chars().filter(|c| *c != '-').collect();
    decode(&compact)
}

/// Observe the kernel's boot-session UUID. There is no wall-clock, process
/// uptime, hostname or environment fallback. macOS runtime remains separately
/// verified on the user's machine; failure to observe the key refuses launch.
pub fn current() -> io::Result<BootEpoch> {
    #[cfg(target_os = "linux")]
    {
        uuid(&std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?).map(BootEpoch::Linux)
    }
    #[cfg(target_os = "macos")]
    {
        let mut bytes = [0_u8; 128];
        let mut length = bytes.len();
        // SAFETY: fixed NUL-terminated key and a writable bounded output buffer.
        let status = unsafe {
            libc::sysctlbyname(
                c"kern.bootsessionuuid".as_ptr(),
                bytes.as_mut_ptr().cast(),
                &raw mut length,
                std::ptr::null_mut(),
                0,
            )
        };
        if status != 0 {
            return Err(io::Error::last_os_error());
        }
        if length == 0 || length > bytes.len() {
            return Err(invalid());
        }
        let value = bytes[..length]
            .strip_suffix(&[0])
            .unwrap_or(&bytes[..length]);
        uuid(std::str::from_utf8(value).map_err(|_| invalid())?).map(BootEpoch::Darwin)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        Err(invalid())
    }
}
impl BootEpoch {
    /// Mismatch is an error. Returning `false` here could be mistaken for a
    /// stopped process and permit reuse or collection after an OS restart.
    pub fn require_current(self) -> io::Result<()> {
        if current()? != self {
            return Err(io::Error::other("process belongs to another OS boot epoch"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strict_boot_uuid_roundtrips_and_rejects_missing_or_guessed_epochs() {
        let id = uuid("9F07E9F4-79CD-4D6F-91C7-A602168EC12D\n").unwrap();
        let linux = BootEpoch::Linux(id);
        assert_eq!(linux.to_string(), "linux:9f07e9f479cd4d6f91c7a602168ec12d");
        assert_eq!(BootEpoch::from_str(&linux.to_string()).unwrap(), linux);
        assert_ne!(linux, BootEpoch::Darwin(id));
        for text in [
            "",
            "0",
            "1970-01-01",
            "00000000-0000-0000-0000-000000000000",
            "9f07e9f4-79cd-4d6f-91c7-a602168ec12d garbage",
            "9f07e9f479cd4d6f91c7a602168ec12d",
        ] {
            assert!(uuid(text).is_err(), "{text}");
        }
        for text in [
            "linux:00000000000000000000000000000000",
            "linux:9F07E9F479CD4D6F91C7A602168EC12D",
            "unknown:9f07e9f479cd4d6f91c7a602168ec12d",
            "linux:9f07e9f479cd4d6f91c7a602168ec12g",
        ] {
            assert!(text.parse::<BootEpoch>().is_err(), "{text}");
        }
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn actual_kernel_epoch_matches_and_a_different_epoch_is_unknown() {
        let current = current().unwrap();
        current.require_current().unwrap();
        let BootEpoch::Linux(mut bytes) = current else {
            panic!("wrong platform")
        };
        bytes[0] ^= 1;
        assert!(
            BootEpoch::Linux(bytes).require_current().is_err(),
            "foreign epoch must remain unknown"
        );
        let pid = std::process::id();
        let live = crate::supervise::ProcessIdentity {
            boot_epoch: current,
            pid,
            start_time: crate::supervise::start_time_of(pid).unwrap(),
            pgid: pid,
            group_keeper: None,
        };
        assert!(live.still_running().unwrap());
        let foreign = crate::supervise::ProcessIdentity {
            boot_epoch: BootEpoch::Linux(bytes),
            ..live
        };
        assert!(
            foreign.still_running().is_err(),
            "foreign epoch cannot be treated as a live or stopped identity"
        );
        let old_start = crate::supervise::ProcessIdentity {
            start_time: live.start_time.wrapping_add(1),
            ..live
        };
        assert!(
            !old_start.still_running().unwrap(),
            "same-boot start mismatch control"
        );
    }
}
