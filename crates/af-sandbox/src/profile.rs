//! The two Landlock allow-list profiles as pure data (design §9).
//!
//! A profile is the list of path-beneath rules the child is confined to.
//! Landlock is deny-by-default: anything no rule names is unreadable and
//! unwritable, and a rule cannot carve a denial out of an allowed subtree
//! (§9 "열거 밖 경로에만 성립"). Building a profile reads nothing; the caller
//! supplies the names that exist under `/` and `/etc` ([`SystemView`]).
//!
//! The rules bound filesystem access only; what they do not cover (pathname
//! unix socket `connect`, network) is listed in [`crate::backend`].

use std::path::{Path, PathBuf};

/// Which profile a rule set implements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileKind {
    /// `evidence.verify`: enumerated read set + checkout, run cache, scratch.
    Verify,
    /// reviewer: `/` read + scratch and provider state home write.
    Reviewer,
}

impl ProfileKind {
    /// Every profile, sorted by name.
    pub const ALL: [ProfileKind; 2] = [ProfileKind::Reviewer, ProfileKind::Verify];

    pub fn name(self) -> &'static str {
        match self {
            ProfileKind::Verify => "verify",
            ProfileKind::Reviewer => "reviewer",
        }
    }

    pub fn from_name(name: &str) -> Option<ProfileKind> {
        ProfileKind::ALL
            .into_iter()
            .find(|kind| kind.name() == name)
    }
}

/// The access a rule grants beneath its path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Execute, read files, list directories.
    Read,
    /// Read plus every write right (create, remove, rename, link, truncate).
    ReadWrite,
    /// A device node: read, write, truncate and device ioctl, no execute.
    Device,
}

/// One path-beneath rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub path: PathBuf,
    pub access: Access,
    /// A run path (checkout, cache, scratch, provider state, toolchain pin)
    /// must exist; a system entry that does not exist on this host is skipped.
    pub required: bool,
}

/// A complete profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub kind: ProfileKind,
    pub rules: Vec<Rule>,
    /// Grant the child read access to its own `/proc/self` (opened in the
    /// child after fork, so it names the child's pid, not the supervisor's).
    pub proc_self: bool,
    /// Working directory of the child.
    pub cwd: PathBuf,
    /// Environment variables the profile sets on top of the inherited ones.
    pub env: Vec<(String, String)>,
    /// Whether the child inherits the supervisor's environment before
    /// `env` is applied (`false`: the child sees exactly `env` — the
    /// controller verify path, §9 G-P8).
    pub inherit_env: bool,
    /// The child's network (§32.x feat/1b-network-gates): both profiles
    /// inherit by default; the controller verify isolates `network: none`
    /// gates.
    pub network: crate::network::Network,
}

/// Top-level names that exist under `/` and `/etc` on this host.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemView {
    pub root_entries: Vec<String>,
    pub etc_entries: Vec<String>,
}

/// Paths of one verify execution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifyPaths {
    pub checkout: PathBuf,
    pub cache: PathBuf,
    pub scratch: PathBuf,
    /// Directories a toolchain pin resolved to (the directory itself, never
    /// its parent such as `/opt`).
    pub toolchain_dirs: Vec<PathBuf>,
}

/// Paths of one reviewer execution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewerPaths {
    /// The detached checkout under review; readable through `/`, not writable.
    pub checkout: PathBuf,
    pub scratch: PathBuf,
    pub provider_state: PathBuf,
}

/// Top-level system directories of the verify read set (§9 v2.10). `/lib*`
/// is expanded against [`SystemView::root_entries`].
pub const VERIFY_SYSTEM_DIRS: [&str; 3] = ["/bin", "/sbin", "/usr"];

/// `/etc` entries of the verify read set (§9 v2.10 `[추정: 1a 실측으로 가감]`).
/// `python3*` is expanded against [`SystemView::etc_entries`]. `gitconfig`
/// stays out; verify sets [`VERIFY_ENV`] instead (§9 v2.10.2 (f)).
pub const VERIFY_ETC_ENTRIES: [&str; 15] = [
    "alternatives",
    "ca-certificates",
    "group",
    "hosts",
    "ld.so.cache",
    "ld.so.conf",
    "ld.so.conf.d",
    "localtime",
    "nsswitch.conf",
    "os-release",
    "passwd",
    "pip.conf",
    "resolv.conf",
    "ssl",
    "timezone",
];

/// macOS system entries of the verify read set (§32.x feat/1b-darwin-port):
/// the OS (`/System`, the dyld shared cache), the Command Line Tools behind
/// the `/usr/bin/git`·`python3` shims and their `xcode-select` link, and the
/// time zone data `/etc/localtime` points into —
/// `[추정: macOS CI 실측으로 가감]`. Missing entries are skipped.
pub const MACOS_SYSTEM_READ: [&str; 5] = [
    "/System",
    "/Library/Developer/CommandLineTools",
    "/private/var/db/xcode_select_link",
    "/private/var/select",
    "/private/var/db/timezone",
];

/// Environment the verify profile sets (§9 v2.10.2 (f)).
pub const VERIFY_ENV: [(&str, &str); 1] = [("GIT_CONFIG_NOSYSTEM", "1")];

/// Device files both profiles may read and write (file-level rules).
pub const DEVICE_FILES: [&str; 6] = [
    "/dev/full",
    "/dev/null",
    "/dev/random",
    "/dev/tty",
    "/dev/urandom",
    "/dev/zero",
];

/// The POSIX shared memory directory (read and write).
pub const DEV_SHM: &str = "/dev/shm";

fn system(path: impl Into<PathBuf>, access: Access) -> Rule {
    Rule {
        path: path.into(),
        access,
        required: false,
    }
}

fn run_path(path: &Path, access: Access) -> Rule {
    Rule {
        path: path.to_path_buf(),
        access,
        required: true,
    }
}

fn device_rules() -> Vec<Rule> {
    let mut rules: Vec<Rule> = DEVICE_FILES
        .iter()
        .map(|path| system(*path, Access::Device))
        .collect();
    rules.push(system(DEV_SHM, Access::ReadWrite));
    rules
}

fn sorted_matching<'a>(entries: &'a [String], keep: impl Fn(&str) -> bool + 'a) -> Vec<&'a str> {
    let mut names: Vec<&str> = entries
        .iter()
        .map(String::as_str)
        .filter(|name| !name.contains('/') && keep(name))
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// The verify profile: enumerated system read set, the toolchain pin
/// directories, and read-write checkout, run cache and scratch.
pub fn verify_profile(paths: &VerifyPaths, view: &SystemView) -> Profile {
    let mut rules = Vec::new();
    let mut top: Vec<String> = VERIFY_SYSTEM_DIRS
        .iter()
        .map(|dir| dir.trim_start_matches('/').to_owned())
        .collect();
    top.extend(
        sorted_matching(&view.root_entries, |name| name.starts_with("lib"))
            .into_iter()
            .map(str::to_owned),
    );
    top.sort_unstable();
    top.dedup();
    for name in top {
        if view.root_entries.contains(&name) {
            rules.push(system(format!("/{name}"), Access::Read));
        }
    }
    let etc = sorted_matching(&view.etc_entries, |name| {
        VERIFY_ETC_ENTRIES.contains(&name) || name.starts_with("python3")
    });
    for name in etc {
        rules.push(system(format!("/etc/{name}"), Access::Read));
    }
    if cfg!(target_os = "macos") {
        for path in MACOS_SYSTEM_READ {
            rules.push(system(path, Access::Read));
        }
    }
    rules.extend(device_rules());
    for dir in &paths.toolchain_dirs {
        rules.push(run_path(dir, Access::Read));
    }
    for dir in [&paths.checkout, &paths.cache, &paths.scratch] {
        rules.push(run_path(dir, Access::ReadWrite));
    }
    Profile {
        kind: ProfileKind::Verify,
        rules,
        proc_self: true,
        cwd: paths.checkout.clone(),
        env: VERIFY_ENV
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect(),
        inherit_env: true,
        network: crate::network::Network::Inherit,
    }
}

/// The reviewer profile: `/` read, devices, and read-write scratch and
/// provider state home only. HOME, the leader, the worktree and the reviewed
/// checkout are not writable (ledger #197).
pub fn reviewer_profile(paths: &ReviewerPaths) -> Profile {
    let mut rules = vec![system("/", Access::Read)];
    rules.extend(device_rules());
    rules.push(run_path(&paths.scratch, Access::ReadWrite));
    rules.push(run_path(&paths.provider_state, Access::ReadWrite));
    Profile {
        kind: ProfileKind::Reviewer,
        rules,
        proc_self: false,
        cwd: paths.checkout.clone(),
        env: Vec::new(),
        inherit_env: true,
        network: crate::network::Network::Inherit,
    }
}

impl Profile {
    /// Every path this profile grants a write right beneath: run paths,
    /// `/dev/shm` and the device files (§9 (e) compares against all of them;
    /// the launch uses the descriptor-bound form in `backend::Prepared`).
    pub fn writable_roots(&self) -> Vec<PathBuf> {
        self.rules
            .iter()
            .filter(|rule| rule.access != Access::Read)
            .map(|rule| rule.path.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    fn view() -> SystemView {
        SystemView {
            root_entries: names(&[
                "bin", "boot", "dev", "etc", "home", "lib", "lib64", "libx32", "opt", "proc",
                "root", "sbin", "srv", "tmp", "usr", "var",
            ]),
            etc_entries: names(&[
                "credstore",
                "gitconfig",
                "group",
                "hostname",
                "ld.so.cache",
                "passwd",
                "python3",
                "python3.12",
                "shadow",
                "ssl",
                "sudoers",
            ]),
        }
    }

    fn verify_paths() -> VerifyPaths {
        VerifyPaths {
            checkout: PathBuf::from("/run/fixture/checkout"),
            cache: PathBuf::from("/run/fixture/cache"),
            scratch: PathBuf::from("/run/fixture/scratch"),
            toolchain_dirs: vec![PathBuf::from("/opt/fixture-tool/1.0")],
        }
    }

    fn rule_paths(profile: &Profile) -> Vec<&str> {
        profile
            .rules
            .iter()
            .map(|rule| rule.path.to_str().unwrap())
            .collect()
    }

    #[test]
    fn verify_reads_only_the_enumerated_system_set() {
        let profile = verify_profile(&verify_paths(), &view());
        let paths = rule_paths(&profile);
        for allowed in [
            "/bin",
            "/sbin",
            "/usr",
            "/lib",
            "/lib64",
            "/libx32",
            "/etc/group",
            "/etc/ld.so.cache",
            "/etc/passwd",
            "/etc/python3",
            "/etc/python3.12",
            "/etc/ssl",
            "/dev/null",
            "/dev/shm",
            "/opt/fixture-tool/1.0",
        ] {
            assert!(paths.contains(&allowed), "{allowed}");
        }
        for denied in [
            "/", "/etc", "/opt", "/home", "/root", "/srv", "/tmp", "/var", "/proc", "/boot", "/dev",
        ] {
            assert!(!paths.contains(&denied), "{denied}");
        }
        for path in &paths {
            for secret in ["shadow", "hostname", "sudoers", "credstore"] {
                assert!(!path.ends_with(secret), "{path}");
            }
        }
        assert!(profile.proc_self);
        assert_eq!(profile.cwd, PathBuf::from("/run/fixture/checkout"));
        assert!(!paths.contains(&"/etc/gitconfig"));
        assert_eq!(
            profile.env,
            [("GIT_CONFIG_NOSYSTEM".to_owned(), "1".to_owned())]
        );
        let roots = profile.writable_roots();
        for expected in [
            "/dev/shm",
            "/dev/null",
            "/run/fixture/checkout",
            "/run/fixture/cache",
            "/run/fixture/scratch",
        ] {
            assert!(roots.contains(&PathBuf::from(expected)), "{expected}");
        }
        assert!(!roots.iter().any(|root| root.starts_with("/usr")));
    }

    #[test]
    fn verify_writes_only_checkout_cache_scratch_and_devices() {
        let profile = verify_profile(&verify_paths(), &view());
        let mut writable: Vec<&str> = profile
            .rules
            .iter()
            .filter(|rule| rule.access != Access::Read)
            .map(|rule| rule.path.to_str().unwrap())
            .collect();
        writable.sort_unstable();
        let mut expected = vec![
            "/dev/full",
            "/dev/null",
            "/dev/random",
            "/dev/shm",
            "/dev/tty",
            "/dev/urandom",
            "/dev/zero",
            "/run/fixture/cache",
            "/run/fixture/checkout",
            "/run/fixture/scratch",
        ];
        expected.sort_unstable();
        assert_eq!(writable, expected);
        let required: Vec<&str> = profile
            .rules
            .iter()
            .filter(|rule| rule.required)
            .map(|rule| rule.path.to_str().unwrap())
            .collect();
        assert_eq!(
            required,
            [
                "/opt/fixture-tool/1.0",
                "/run/fixture/checkout",
                "/run/fixture/cache",
                "/run/fixture/scratch"
            ]
        );
    }

    #[test]
    fn verify_skips_entries_this_host_does_not_have() {
        let profile = verify_profile(&verify_paths(), &SystemView::default());
        let paths = rule_paths(&profile);
        assert!(!paths.iter().any(|path| path.starts_with("/etc/")));
        assert!(!paths.contains(&"/usr"));
    }

    #[test]
    fn reviewer_reads_root_and_writes_scratch_and_provider_state_only() {
        let profile = reviewer_profile(&ReviewerPaths {
            checkout: PathBuf::from("/run/fixture/checkout"),
            scratch: PathBuf::from("/run/fixture/scratch"),
            provider_state: PathBuf::from("/run/fixture/provider-state"),
        });
        assert_eq!(profile.rules[0], system("/", Access::Read));
        let run_writes: Vec<&str> = profile
            .rules
            .iter()
            .filter(|rule| rule.access == Access::ReadWrite && rule.required)
            .map(|rule| rule.path.to_str().unwrap())
            .collect();
        assert_eq!(
            run_writes,
            ["/run/fixture/scratch", "/run/fixture/provider-state"]
        );
        assert!(
            !rule_paths(&profile).contains(&"/run/fixture/checkout"),
            "the reviewed checkout is read through `/` only"
        );
        assert!(!profile.proc_self);
    }

    #[test]
    fn profile_names_round_trip_and_are_sorted() {
        let names: Vec<&str> = ProfileKind::ALL.iter().map(|kind| kind.name()).collect();
        assert_eq!(names, ["reviewer", "verify"]);
        for kind in ProfileKind::ALL {
            assert_eq!(ProfileKind::from_name(kind.name()), Some(kind));
        }
        assert_eq!(ProfileKind::from_name("none"), None);
    }
}
