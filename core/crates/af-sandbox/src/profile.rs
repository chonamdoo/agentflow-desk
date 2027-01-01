//! The Landlock allow-list profiles as pure data (design §9).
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
    /// Managed implementation worker; only the owner-recording launcher uses it.
    ManagedWorker,
    /// reviewer: enumerated read set + reviewed checkout (read), handed
    /// files, scratch and provider state home (write); explicit environment.
    Reviewer,
}

impl ProfileKind {
    /// Profiles supported by the public diagnostic CLI, sorted by name.
    /// ManagedWorker requires allocation/owner admission and is internal.
    pub const DIAGNOSTIC: [ProfileKind; 2] = [ProfileKind::Reviewer, ProfileKind::Verify];

    pub fn name(self) -> &'static str {
        match self {
            ProfileKind::Verify => "verify",
            ProfileKind::Reviewer => "reviewer",
            ProfileKind::ManagedWorker => "managed-worker",
        }
    }

    pub fn from_name(name: &str) -> Option<ProfileKind> {
        ProfileKind::DIAGNOSTIC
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
    /// Whole external authority roots; execute always checks these against
    /// the actual writable rule descriptors before starting any child.
    pub protected_roots: Vec<PathBuf>,
    pub optional_deny_writes: Vec<PathBuf>,
    pub allow_private_pty: bool,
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

/// Paths of one reviewer execution (#111 P1). The reviewer reads exactly
/// these and the enumerated system set; nothing of the controller's —
/// ledger, worktrees, login originals, the rest of `review-<n>` — is named.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewerPaths {
    /// The detached checkout under review: readable, not writable.
    pub checkout: PathBuf,
    pub scratch: PathBuf,
    pub provider_state: PathBuf,
    /// The pinned provider executable's own directory (never its parent).
    pub toolchain_dirs: Vec<PathBuf>,
    /// Single files the controller hands the reviewer: the prompt layers and
    /// the controller's copy of a CA bundle (read only).
    pub input_files: Vec<PathBuf>,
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

pub const SCRATCH_ENV: [&str; 4] = ["TMPDIR", "TMP", "TEMP", "CLAUDE_CODE_TMPDIR"];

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
        protected_roots: Vec::new(),
        optional_deny_writes: Vec::new(),
        allow_private_pty: false,
    }
}

/// The reviewer profile (#111 P1, the managed worker's shape): the verify
/// system read set and the provider pin directory, the device files, the
/// reviewed checkout and the handed files read-only, and scratch and the
/// provider state home read-write. No `/` read, no `/dev/shm`, `/proc/self`
/// only, and an environment of named keys: `continue`'s own (its attempt
/// token, state root, any credential it holds) never reaches a reviewer;
/// the caller adds the provider's authentication, proxy and CA keys by name.
pub fn reviewer_profile(paths: &ReviewerPaths, view: &SystemView) -> Profile {
    let mut profile = verify_profile(
        &VerifyPaths {
            checkout: paths.checkout.clone(),
            cache: paths.provider_state.clone(),
            scratch: paths.scratch.clone(),
            toolchain_dirs: paths.toolchain_dirs.clone(),
        },
        view,
    );
    // Keep the enumerated reads only (drops verify's writable run paths and
    // `/dev/shm`); the device files come back as file rules.
    profile.rules.retain(|rule| rule.access == Access::Read);
    profile.rules.extend(
        DEVICE_FILES
            .iter()
            .map(|path| system(*path, Access::Device)),
    );
    profile.rules.push(run_path(&paths.checkout, Access::Read));
    for path in &paths.input_files {
        profile.rules.push(run_path(path, Access::Read));
    }
    for path in [&paths.scratch, &paths.provider_state] {
        profile.rules.push(run_path(path, Access::ReadWrite));
    }
    let home = paths.provider_state.display().to_string();
    let scratch = paths.scratch.display().to_string();
    let mut env: Vec<(String, String)> = vec![
        ("PATH".into(), "/usr/bin:/bin:/usr/sbin:/sbin".into()),
        ("HOME".into(), home.clone()),
    ];
    for key in [
        "XDG_CONFIG_HOME",
        "XDG_CACHE_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
    ] {
        env.push((key.into(), home.clone()));
    }
    for key in SCRATCH_ENV {
        env.push((key.into(), scratch.clone()));
    }
    env.extend([
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
        ("GIT_TERMINAL_PROMPT".into(), "0".into()),
    ]);
    Profile {
        kind: ProfileKind::Reviewer,
        rules: profile.rules,
        proc_self: true,
        cwd: paths.checkout.clone(),
        env,
        inherit_env: false,
        network: crate::network::Network::Inherit,
        protected_roots: Vec::new(),
        optional_deny_writes: Vec::new(),
        allow_private_pty: false,
    }
}

/// Private worker paths supplied by the allocation-owning controller.
/// Every protected authority root must be supplied explicitly; these are
/// whole roots (not merely the host configuration names below a parent).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagedWorkerPaths {
    pub checkout: PathBuf,
    pub provider_home: PathBuf,
    pub scratch: PathBuf,
    pub toolchain_dirs: Vec<PathBuf>,
    pub input_files: Vec<PathBuf>,
    pub protection: ManagedProtection,
}

/// Authority directories supplied from controller-owned run/allocation data.
/// These mandatory fields prevent an omitted category becoming an empty deny set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagedProtection {
    pub controller_common: PathBuf,
    pub controller_runtime: PathBuf,
    pub controller_kit: PathBuf,
    pub leader: PathBuf,
    pub integration: PathBuf,
    pub allocation_journal: PathBuf,
    pub peer_provider_homes: Vec<PathBuf>,
}

impl ManagedProtection {
    pub fn roots(&self) -> Vec<PathBuf> {
        let mut roots = vec![
            self.controller_common.clone(),
            self.controller_runtime.clone(),
            self.controller_kit.clone(),
            self.leader.clone(),
            self.integration.clone(),
            self.allocation_journal.clone(),
        ];
        roots.extend(self.peer_provider_homes.iter().cloned());
        roots
    }
}

/// An implementation worker never inherits the controller's environment or
/// reviewer-wide read access. Authentication/validated proxy additions are
/// supplied later by the trusted adapter, never copied wholesale from env.
pub fn managed_worker_profile(
    paths: &ManagedWorkerPaths,
    view: &SystemView,
) -> Result<Profile, &'static str> {
    let protected = paths.protection.roots();
    if [&paths.checkout, &paths.provider_home, &paths.scratch]
        .into_iter()
        .chain(paths.toolchain_dirs.iter())
        .chain(paths.input_files.iter())
        .chain(protected.iter())
        .any(|path| !path.is_absolute())
    {
        return Err("managed worker paths must be absolute");
    }
    // Profile environment is UTF-8: refuse instead of sending a lossy HOME or
    // TMPDIR that could select a different installation/provider state path.
    paths
        .provider_home
        .to_str()
        .ok_or("managed provider home is not UTF-8")?;
    paths
        .scratch
        .to_str()
        .ok_or("managed scratch path is not UTF-8")?;
    let mut profile = verify_profile(
        &VerifyPaths {
            checkout: paths.checkout.clone(),
            cache: paths.provider_home.clone(),
            scratch: paths.scratch.clone(),
            toolchain_dirs: paths.toolchain_dirs.clone(),
        },
        view,
    );
    // Reuse only enumerated system/toolchain reads; no global /dev/shm writes.
    profile.rules.retain(|rule| rule.access == Access::Read);
    profile.rules.extend(
        DEVICE_FILES
            .iter()
            .map(|path| system(*path, Access::Device)),
    );
    for path in [&paths.checkout, &paths.provider_home, &paths.scratch] {
        profile.rules.push(run_path(path, Access::ReadWrite));
    }
    for path in &paths.input_files {
        profile.rules.push(run_path(path, Access::Read));
    }
    profile.kind = ProfileKind::ManagedWorker;
    profile.inherit_env = false;
    profile.allow_private_pty = false;
    profile.env = vec![
        ("PATH".into(), "/usr/bin:/bin:/usr/sbin:/sbin".into()),
        ("HOME".into(), paths.provider_home.display().to_string()),
        (
            "XDG_CONFIG_HOME".into(),
            paths.provider_home.join(".config").display().to_string(),
        ),
        (
            "XDG_CACHE_HOME".into(),
            paths.provider_home.join(".cache").display().to_string(),
        ),
        (
            "XDG_STATE_HOME".into(),
            paths
                .provider_home
                .join(".local/state")
                .display()
                .to_string(),
        ),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
        ("GIT_TERMINAL_PROMPT".into(), "0".into()),
    ];
    for key in SCRATCH_ENV {
        profile
            .env
            .push((key.into(), paths.scratch.display().to_string()));
    }
    profile.protected_roots = protected;
    Ok(profile)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgyHomeException {
    pub caller_home: PathBuf,
    pub writable_state_dirs: Vec<PathBuf>,
}

pub fn agy_managed_worker_profile(
    paths: &ManagedWorkerPaths,
    agy_home: &AgyHomeException,
    view: &SystemView,
) -> Result<Profile, &'static str> {
    if !agy_home.caller_home.is_absolute() {
        return Err("agy caller home must be absolute");
    }
    let home_text = agy_home
        .caller_home
        .to_str()
        .ok_or("agy caller home is not UTF-8")?
        .to_owned();
    let mut validated_dirs = Vec::with_capacity(agy_home.writable_state_dirs.len());
    for dir in &agy_home.writable_state_dirs {
        validated_dirs.push(crate::protect::validate_agy_writable_state_dir(
            &agy_home.caller_home,
            dir,
        )?);
    }
    let mut profile = managed_worker_profile(paths, view)?;
    profile.allow_private_pty = true;
    profile
        .env
        .retain(|(k, _)| k != "HOME" && k != "DBUS_SESSION_BUS_ADDRESS");
    profile.env.push(("HOME".into(), home_text));
    profile.rules.push(Rule {
        path: agy_home.caller_home.join(crate::protect::AGY_ROOT_DIR),
        access: Access::Read,
        required: false,
    });
    for dir in validated_dirs {
        profile.rules.push(run_path(&dir, Access::ReadWrite));
    }
    profile
        .optional_deny_writes
        .extend(crate::protect::agy_protected_home_paths(
            &agy_home.caller_home,
        ));
    Ok(profile)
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

    /// #111 P1 replaces the earlier pin of this profile (`rules[0] == "/"`
    /// read, checkout read "through `/` only", no `/proc/self`): that fixed
    /// the controller's whole filesystem — run ledgers, worktree handoffs,
    /// login originals, `/dev/shm` — as reviewer-readable. The contract now
    /// is the managed worker's: enumerated reads, named environment.
    #[test]
    fn reviewer_reads_only_its_enumerated_paths_and_gets_a_named_environment() {
        let profile = reviewer_profile(
            &ReviewerPaths {
                checkout: PathBuf::from("/run/fixture/checkout"),
                scratch: PathBuf::from("/run/fixture/review-1/scratch-x"),
                provider_state: PathBuf::from("/run/fixture/review-1/home-x"),
                toolchain_dirs: vec![PathBuf::from("/opt/fixture-provider/bin")],
                input_files: vec![
                    PathBuf::from("/run/fixture/review-1/prompt-prefix.md"),
                    PathBuf::from("/run/fixture/review-1/ca/SSL_CERT_FILE.pem"),
                ],
            },
            &view(),
        );
        let paths = rule_paths(&profile);
        for denied in [
            "/",
            "/etc",
            "/opt",
            "/home",
            "/root",
            "/tmp",
            "/var",
            "/proc",
            "/dev",
            "/dev/shm",
            "/run/fixture",
            "/run/fixture/review-1",
        ] {
            assert!(!paths.contains(&denied), "{denied}");
        }
        assert!(!paths.contains(&"/etc/gitconfig"));
        // The verify system set is the read base, nothing wider.
        let verify = verify_profile(&verify_paths(), &view());
        let system_reads: Vec<&Rule> = verify
            .rules
            .iter()
            .filter(|rule| rule.access == Access::Read && !rule.required)
            .collect();
        for rule in &system_reads {
            assert!(profile.rules.contains(rule), "{rule:?}");
        }
        let mut by_access: Vec<(&str, Access, bool)> = profile
            .rules
            .iter()
            .filter(|rule| !(rule.access == Access::Read && !rule.required))
            .map(|rule| (rule.path.to_str().unwrap(), rule.access, rule.required))
            .collect();
        by_access.sort_unstable_by_key(|(path, _, _)| *path);
        let mut expected = vec![
            ("/dev/full", Access::Device, false),
            ("/dev/null", Access::Device, false),
            ("/dev/random", Access::Device, false),
            ("/dev/tty", Access::Device, false),
            ("/dev/urandom", Access::Device, false),
            ("/dev/zero", Access::Device, false),
            ("/opt/fixture-provider/bin", Access::Read, true),
            ("/run/fixture/checkout", Access::Read, true),
            (
                "/run/fixture/review-1/ca/SSL_CERT_FILE.pem",
                Access::Read,
                true,
            ),
            ("/run/fixture/review-1/home-x", Access::ReadWrite, true),
            ("/run/fixture/review-1/prompt-prefix.md", Access::Read, true),
            ("/run/fixture/review-1/scratch-x", Access::ReadWrite, true),
        ];
        expected.sort_unstable_by_key(|(path, _, _)| *path);
        assert_eq!(by_access, expected);
        assert!(profile.proc_self);
        assert!(!profile.inherit_env);
        assert_eq!(profile.cwd, PathBuf::from("/run/fixture/checkout"));
        let keys: Vec<&str> = profile.env.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            keys,
            [
                "PATH",
                "HOME",
                "XDG_CONFIG_HOME",
                "XDG_CACHE_HOME",
                "XDG_DATA_HOME",
                "XDG_STATE_HOME",
                "TMPDIR",
                "TMP",
                "TEMP",
                "CLAUDE_CODE_TMPDIR",
                "GIT_CONFIG_NOSYSTEM",
                "GIT_CONFIG_GLOBAL",
                "GIT_TERMINAL_PROMPT",
            ]
        );
        let writable = profile.writable_roots();
        assert!(!writable.contains(&PathBuf::from("/dev/shm")));
        assert!(!writable.contains(&PathBuf::from("/run/fixture/checkout")));
    }

    #[test]
    fn managed_worker_has_private_writes_and_exact_environment() {
        let paths = ManagedWorkerPaths {
            checkout: "/generation/checkout".into(),
            provider_home: "/generation/home".into(),
            scratch: "/generation/scratch".into(),
            toolchain_dirs: vec!["/pinned/provider".into()],
            input_files: vec!["/input/render".into()],
            protection: ManagedProtection {
                controller_common: "/controller/.git".into(),
                controller_runtime: "/runtime/run".into(),
                controller_kit: "/controller/.git/agent-flow/kit".into(),
                leader: "/leader".into(),
                integration: "/integration".into(),
                allocation_journal: "/generation/.af-managed-task".into(),
                peer_provider_homes: vec!["/peer/home".into()],
            },
        };
        let profile = managed_worker_profile(&paths, &view()).unwrap();
        assert_eq!(profile.kind, ProfileKind::ManagedWorker);
        assert!(!profile.inherit_env);
        assert_eq!(profile.cwd, paths.checkout);
        assert_eq!(profile.protected_roots, paths.protection.roots());
        let writes: Vec<_> = profile
            .rules
            .iter()
            .filter(|r| r.access == Access::ReadWrite)
            .map(|r| r.path.clone())
            .collect();
        assert_eq!(
            writes,
            [
                paths.checkout.clone(),
                paths.provider_home.clone(),
                paths.scratch.clone()
            ]
        );
        assert!(
            !profile
                .rules
                .iter()
                .any(|r| r.path == Path::new("/") || r.path == Path::new(DEV_SHM))
        );
        assert!(
            profile
                .rules
                .contains(&run_path(Path::new("/input/render"), Access::Read))
        );
        assert!(
            profile
                .rules
                .contains(&run_path(Path::new("/pinned/provider"), Access::Read))
        );
        assert!(
            profile
                .env
                .contains(&("HOME".into(), paths.provider_home.display().to_string()))
        );
        assert!(
            profile
                .env
                .contains(&("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()))
        );
        assert!(
            profile
                .env
                .contains(&("TMPDIR".into(), paths.scratch.display().to_string()))
        );
        assert!(profile.env.contains(&(
            "CLAUDE_CODE_TMPDIR".into(),
            paths.scratch.display().to_string()
        )));
        assert_eq!(
            ProfileKind::from_name("managed-worker"),
            None,
            "not an ownerless public diagnostic execution mode"
        );
        let mut invalid = paths.clone();
        invalid.scratch = "relative".into();
        assert!(managed_worker_profile(&invalid, &view()).is_err());
        use std::os::unix::ffi::OsStringExt;
        invalid.scratch = std::ffi::OsString::from_vec(b"/scratch-\xff".to_vec()).into();
        assert!(managed_worker_profile(&invalid, &view()).is_err());
    }

    #[test]
    fn profile_names_round_trip_and_are_sorted() {
        let names: Vec<&str> = ProfileKind::DIAGNOSTIC
            .iter()
            .map(|kind| kind.name())
            .collect();
        assert_eq!(names, ["reviewer", "verify"]);
        for kind in ProfileKind::DIAGNOSTIC {
            assert_eq!(ProfileKind::from_name(kind.name()), Some(kind));
        }
        assert_eq!(ProfileKind::from_name("none"), None);
    }
}
