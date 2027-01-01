use std::io;
use std::time::Instant;

#[cfg(target_os = "macos")]
#[path = "groups_macos.rs"]
mod groups_macos;
#[cfg(target_os = "macos")]
pub use groups_macos::*;

#[derive(Clone, Copy)]
pub struct ProcessOrigin<'a> {
    pub launch: Option<&'a str>,
    pub run: &'a str,
    pub leaf: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GroupKeeperIdentity {
    pub pid: u32,
    pub start_time: u64,
    pub name: [u8; 15],
}

#[derive(Clone, Copy)]
pub struct ProcessGroup<'a> {
    pub pgid: u32,
    pub leader_start_time: u64,
    pub sid: Option<u32>,
    pub supervisor: Option<(u32, u64)>,
    pub keeper: Option<GroupKeeperIdentity>,
    pub origin: ProcessOrigin<'a>,
    pub witnessed_members: &'a std::collections::BTreeSet<(u32, u64)>,
}

#[derive(Clone, Copy)]
pub struct GroupMember {
    pub pid: u32,
    pub start_time: u64,
    pub stopped: bool,
    #[cfg(target_os = "linux")]
    pub(crate) observed_leader: bool,
}

#[derive(Default)]
pub struct GroupScan {
    pub members: Vec<GroupMember>,
    pub uncertain: bool,
    pub keeper_live: bool,
}

pub fn check_deadline(deadline: Instant) -> io::Result<()> {
    if Instant::now() >= deadline {
        return Err(io::ErrorKind::TimedOut.into());
    }
    Ok(())
}

#[path = "groups_linux.rs"]
#[cfg(target_os = "linux")]
mod groups_linux;
#[cfg(target_os = "linux")]
pub use groups_linux::*;

#[cfg(not(target_os = "linux"))]
mod stub {
    use std::path::PathBuf;

    use super::*;

    pub struct ProcessTable;

    impl ProcessTable {
        pub fn read(_deadline: Instant) -> io::Result<Self> {
            Ok(Self)
        }

        pub fn group_members(
            &self,
            _group: ProcessGroup<'_>,
            _deadline: Instant,
        ) -> io::Result<GroupScan> {
            Ok(GroupScan::default())
        }

        pub fn worktree_descendants(
            &self,
            _roots: &[PathBuf],
            _child: (u32, u64),
            _supervisor: (u32, u64),
            _origin: ProcessOrigin<'_>,
            _deadline: Instant,
        ) -> io::Result<Vec<(u32, u64)>> {
            Ok(Vec::new())
        }
    }

    pub fn signal_verified_pid(
        _pid: u32,
        _start_time: u64,
        _sig: rustix::process::Signal,
        _deadline: Instant,
    ) -> bool {
        false
    }

    pub fn signal_group_member(
        _group: ProcessGroup<'_>,
        _member: GroupMember,
        _sig: rustix::process::Signal,
        _deadline: Instant,
    ) -> bool {
        false
    }

    pub fn retire_group_keeper(_group: ProcessGroup<'_>, _deadline: Instant) -> io::Result<bool> {
        Ok(true)
    }

    pub fn retire_group_keeper_if(
        _group: ProcessGroup<'_>,
        _deadline: Instant,
        _members_absent: impl Fn() -> io::Result<bool>,
    ) -> io::Result<bool> {
        Ok(false)
    }

    pub struct PinnedProcess;

    impl PinnedProcess {
        pub fn live(&self) -> bool {
            false
        }

        pub fn signal(&self, _signal: rustix::process::Signal, _deadline: Instant) -> bool {
            false
        }
    }

    pub fn process_stamp_live(_pid: u32, _start_time: u64) -> io::Result<bool> {
        Ok(false)
    }

    pub fn pin_verified_pid(_pid: u32, _start_time: u64) -> Option<PinnedProcess> {
        None
    }

    pub fn pin_group_member(
        _group: ProcessGroup<'_>,
        _member: GroupMember,
    ) -> Option<PinnedProcess> {
        None
    }
}

#[cfg(not(target_os = "linux"))]
pub use stub::*;
