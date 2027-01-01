//! The Seatbelt backend (macOS; design §32.x feat/1b-darwin-port step 3).
//!
//! A confined child runs as `/usr/bin/sandbox-exec -p <SBPL> -- <argv>` —
//! the system's own sandbox launcher (the mechanism Codex CLI and Claude
//! Code use on macOS), not the private `sandbox_init()` call. The SBPL is
//! generated from the same [`Profile`] data as the Landlock ruleset:
//!
//! - `(deny default)`, then each rule's path (resolved: `/etc` is
//!   `/private/etc`) with `file-read*`, and `file-write*` for read-write and
//!   device rules (`subpath` for a directory, `literal` for a file);
//! - `file-read-metadata` everywhere — Landlock never mediated `stat(2)`
//!   either, so path resolution behaves the same;
//! - process, signal and sysctl rules scoped to the sandbox, and a fixed
//!   list of system mach services (`[추정 — macOS CI 실측으로 확정]`);
//! - `network*` allowed for an inherited network, denied for an isolated one;
//! - last, `(deny file-write* …)` for every protected host configuration
//!   name (#321): SBPL's last matching rule wins, so the denial holds even
//!   where the name lies beneath a writable root.
//!
//! [`sbpl`] is a pure function of resolved rules and is tested on every
//! system; launching exists only on macOS.

use std::path::{Path, PathBuf};

use crate::network::Network;
use crate::profile::{Access, ProfileKind};

/// The system sandbox launcher (SIP-protected; §13 host toolchain class:
/// fixed path, digest observed).
pub const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// System mach services a confined build or reviewer needs to start
/// (directory services, logging, notifications, TLS trust) —
/// `[추정: macOS CI 실측으로 가감]`.
pub const MACH_SERVICES: [&str; 11] = [
    "com.apple.SecurityServer",
    "com.apple.bsd.dirhelper",
    "com.apple.coreservices.launchservicesd",
    "com.apple.logd",
    "com.apple.system.DirectoryService.libinfo_v1",
    "com.apple.system.logger",
    "com.apple.system.notification_center",
    "com.apple.system.opendirectoryd.libinfo",
    "com.apple.system.opendirectoryd.membership",
    "com.apple.trustd",
    "com.apple.trustd.agent",
];

/// One rule with its path already resolved on this host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    pub path: PathBuf,
    pub access: Access,
    pub is_dir: bool,
}

/// An SBPL string literal (`"` and `\` escaped).
pub fn quote(path: &Path) -> String {
    let text = path.to_string_lossy();
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        if ch == '"' || ch == '\\' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

fn filter(rule: &Resolved) -> String {
    let kind = if rule.is_dir { "subpath" } else { "literal" };
    format!("({kind} {})", quote(&rule.path))
}

/// The SBPL of a profile: `rules` resolved, `network` the child's network,
/// `protected` the resolved host configuration paths no write may reach.
pub fn sbpl(rules: &[Resolved], network: Network, protected: &[PathBuf]) -> String {
    sbpl_for_kind(rules, network, protected, ProfileKind::Verify)
}

pub fn sbpl_for_kind(
    rules: &[Resolved],
    network: Network,
    protected: &[PathBuf],
    kind: ProfileKind,
) -> String {
    sbpl_for_profile_kind(rules, network, protected, kind, false)
}

pub fn sbpl_for_profile_kind(
    rules: &[Resolved],
    network: Network,
    protected: &[PathBuf],
    kind: ProfileKind,
    allow_private_pty: bool,
) -> String {
    let mut out = String::from("(version 1)\n(deny default)\n");
    out.push_str("(allow process-fork)\n(allow process-exec)\n");
    out.push_str("(allow signal (target same-sandbox))\n");
    out.push_str("(allow process-info* (target same-sandbox))\n");
    out.push_str("(allow sysctl-read)\n");
    if kind != ProfileKind::ManagedWorker {
        out.push_str("(allow ipc-posix-shm* ipc-posix-sem)\n");
    } else if allow_private_pty {
        out.push_str("(allow pseudo-tty)\n");
        out.push_str("(allow file-read* file-write* file-ioctl (literal \"/dev/ptmx\"))\n");
        out.push_str(
            "(allow file-read* file-write* file-ioctl (require-all (regex #\"^/dev/ttys[0-9]+$\") (extension \"com.apple.sandbox.pty\")))\n",
        );
    }
    out.push_str("(allow file-read-data (literal \"/\"))\n");
    out.push_str("(allow file-read-metadata)\n");
    out.push_str("(allow mach-lookup\n");
    for service in MACH_SERVICES {
        out.push_str(&format!("  (global-name \"{service}\")\n"));
    }
    out.push_str(")\n");
    for rule in rules {
        let target = filter(rule);
        out.push_str(&format!("(allow file-read* {target})\n"));
        if rule.access != Access::Read {
            out.push_str(&format!("(allow file-write* {target})\n"));
        }
        if rule.access == Access::Device {
            out.push_str(&format!("(allow file-ioctl {target})\n"));
        }
    }
    match network {
        Network::Inherit => out.push_str("(allow network*)\n"),
        Network::Isolated => out.push_str("(deny network*)\n"),
    }
    for path in protected {
        out.push_str(&format!("(deny file-write* (subpath {}))\n", quote(path)));
    }
    out
}

#[cfg(target_os = "macos")]
pub use mac::{Prepared, prepare, probe};

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::OsString;
    use std::io;
    use std::os::fd::OwnedFd;
    use std::path::{Path, PathBuf};

    use super::{Resolved, SANDBOX_EXEC, sbpl_for_profile_kind};
    use crate::backend::{Backend, PrepareError};
    use crate::profile::{Access, Profile};
    use crate::protect::HOST_CONFIG_NAMES;

    /// `Seatbelt` when the launcher runs a trivially allowed command.
    pub fn probe() -> Backend {
        let ok = std::fs::symlink_metadata(SANDBOX_EXEC).is_ok_and(|m| m.is_file())
            && std::process::Command::new(SANDBOX_EXEC)
                .args(["-p", "(version 1)(allow default)", "/usr/bin/true"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
        if ok {
            Backend::Seatbelt
        } else {
            Backend::Unavailable { abi: None }
        }
    }

    /// A profile ready to launch: the SBPL and the descriptors of every
    /// writable root (for the #321 containment check).
    pub struct Prepared {
        policy: String,
        writable_roots: Vec<OwnedFd>,
    }

    fn absent(error: &io::Error) -> bool {
        matches!(
            error.raw_os_error(),
            Some(libc::ENOENT | libc::ENXIO | libc::ENODEV)
        )
    }

    fn unavailable_terminal(rule: &crate::profile::Rule, real: &Path, error: &io::Error) -> bool {
        !rule.required
            && rule.access == Access::Device
            && rule.path == Path::new("/dev/tty")
            && real == rule.path
            && error.raw_os_error() == Some(libc::ENXIO)
    }

    #[test]
    fn only_the_absent_optional_controlling_terminal_is_omitted() {
        let mut rule = crate::profile::Rule {
            path: PathBuf::from("/dev/tty"),
            access: Access::Device,
            required: false,
        };
        let tty = Path::new("/dev/tty");
        let missing = io::Error::from_raw_os_error(libc::ENXIO);
        let denied = io::Error::from_raw_os_error(libc::EACCES);
        assert!(unavailable_terminal(&rule, tty, &missing));
        assert!(!unavailable_terminal(&rule, tty, &denied));
        assert!(!unavailable_terminal(
            &rule,
            Path::new("/dev/null"),
            &missing
        ));
        rule.required = true;
        assert!(!unavailable_terminal(&rule, tty, &missing));
        rule.required = false;
        rule.access = Access::ReadWrite;
        assert!(!unavailable_terminal(&rule, tty, &missing));
        rule.access = Access::Device;
        rule.path = PathBuf::from("/dev/other");
        assert!(!unavailable_terminal(&rule, tty, &missing));
    }

    /// The resolved paths of the protected host configuration names: the
    /// real path of each existing name (and of the name itself under its
    /// resolved parent, so a link swapped later is still covered).
    fn protected_paths(parents: &[PathBuf]) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for parent in parents {
            let base = std::fs::canonicalize(parent).unwrap_or_else(|_| parent.clone());
            for name in HOST_CONFIG_NAMES {
                let named = base.join(name);
                if let Ok(real) = std::fs::canonicalize(&named)
                    && !out.contains(&real)
                {
                    out.push(real);
                }
                if !out.contains(&named) {
                    out.push(named);
                }
            }
        }
        out
    }

    /// Resolve every rule (a missing required path is an error, a missing
    /// system entry is skipped) and build the SBPL.
    pub fn prepare(
        _backend: Backend,
        profile: &Profile,
        protected_parents: &[PathBuf],
    ) -> Result<Prepared, PrepareError> {
        let mut rules = Vec::new();
        let mut writable_roots = Vec::new();
        for rule in &profile.rules {
            let shown = rule.path.display().to_string();
            let real = match std::fs::canonicalize(&rule.path) {
                Ok(real) => real,
                Err(error) if !rule.required && absent(&error) => continue,
                Err(error) => {
                    return Err(PrepareError::Path {
                        path: shown,
                        reason: error.to_string(),
                    });
                }
            };
            let is_dir = Path::new(&real).is_dir();
            if rule.access != Access::Read {
                let fd = match std::fs::File::open(&real) {
                    Ok(fd) => fd,
                    Err(error) if unavailable_terminal(rule, &real, &error) => continue,
                    Err(error) => {
                        return Err(PrepareError::Path {
                            path: shown,
                            reason: error.to_string(),
                        });
                    }
                };
                writable_roots.push(OwnedFd::from(fd));
            }
            rules.push(Resolved {
                path: real,
                access: rule.access,
                is_dir,
            });
        }
        let mut protected = protected_paths(protected_parents);
        for path in profile
            .protected_roots
            .iter()
            .chain(profile.optional_deny_writes.iter())
        {
            let resolution =
                crate::protect::resolve(path).map_err(|reason| PrepareError::Path {
                    path: path.display().to_string(),
                    reason,
                })?;
            protected.push(path.clone());
            protected.push(resolution.path);
        }
        Ok(Prepared {
            policy: sbpl_for_profile_kind(
                &rules,
                profile.network,
                &protected,
                profile.kind,
                profile.allow_private_pty,
            ),
            writable_roots,
        })
    }

    impl Prepared {
        pub fn writable_roots(&self) -> &[OwnedFd] {
            &self.writable_roots
        }

        /// `sandbox-exec -p <SBPL> -- <program> <args…>`.
        pub fn command_line(
            &self,
            program: &OsString,
            args: &[OsString],
        ) -> (OsString, Vec<OsString>) {
            let mut out: Vec<OsString> = vec!["-p".into(), self.policy.clone().into(), "--".into()];
            out.push(program.clone());
            out.extend(args.iter().cloned());
            (SANDBOX_EXEC.into(), out)
        }

        /// Nothing to do in the child: `sandbox-exec` confines it.
        pub fn confine_in_child(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(path: &str, access: Access, is_dir: bool) -> Resolved {
        Resolved {
            path: PathBuf::from(path),
            access,
            is_dir,
        }
    }

    #[test]
    fn rules_become_read_and_write_filters_in_order() {
        let policy = sbpl(
            &[
                rule("/usr", Access::Read, true),
                rule("/private/etc/passwd", Access::Read, false),
                rule("/run/checkout", Access::ReadWrite, true),
                rule("/dev/null", Access::Device, false),
            ],
            Network::Inherit,
            &[],
        );
        assert!(policy.starts_with("(version 1)\n(deny default)\n"));
        assert!(policy.contains("(allow file-read* (subpath \"/usr\"))\n"));
        assert!(!policy.contains("(allow file-write* (subpath \"/usr\"))"));
        assert!(policy.contains("(allow file-read* (literal \"/private/etc/passwd\"))\n"));
        assert!(policy.contains("(allow file-write* (subpath \"/run/checkout\"))\n"));
        assert!(policy.contains("(allow file-ioctl (literal \"/dev/null\"))\n"));
        assert!(policy.contains("(allow network*)\n"));
        assert!(!policy.contains("(allow default)"));
    }

    #[test]
    fn an_isolated_profile_denies_the_network_and_protected_names_are_denied_last() {
        let protected = [
            PathBuf::from("/Users/a/.claude"),
            PathBuf::from("/Users/a/.codex"),
        ];
        let policy = sbpl(
            &[rule("/Users/a", Access::ReadWrite, true)],
            Network::Isolated,
            &protected,
        );
        assert!(policy.contains("(deny network*)\n") && !policy.contains("(allow network*)"));
        let write = policy
            .find("(allow file-write* (subpath \"/Users/a\"))")
            .unwrap();
        let deny = policy
            .find("(deny file-write* (subpath \"/Users/a/.claude\"))")
            .unwrap();
        assert!(
            deny > write,
            "the denial comes after the allow it overrides"
        );
        assert!(
            policy
                .trim_end()
                .ends_with("(deny file-write* (subpath \"/Users/a/.codex\"))")
        );
    }

    #[test]
    fn review_managed_policy_omits_global_posix_ipc() {
        let diagnostic = sbpl(&[], Network::Inherit, &[]);
        assert!(diagnostic.contains("(allow ipc-posix-shm* ipc-posix-sem)"));
        let managed = sbpl_for_kind(&[], Network::Inherit, &[], ProfileKind::ManagedWorker);
        assert!(
            !managed.contains("(allow ipc-posix-shm* ipc-posix-sem)"),
            "{managed}"
        );
    }

    #[test]
    fn only_managed_worker_policy_includes_kernel_scoped_private_pty_rules() {
        let pty_rules = [
            "(allow pseudo-tty)\n",
            "(allow file-read* file-write* file-ioctl (literal \"/dev/ptmx\"))\n",
            "(allow file-read* file-write* file-ioctl (require-all (regex #\"^/dev/ttys[0-9]+$\") (extension \"com.apple.sandbox.pty\")))\n",
        ];
        let agy_managed =
            sbpl_for_profile_kind(&[], Network::Inherit, &[], ProfileKind::ManagedWorker, true);
        for expected in pty_rules {
            assert!(
                agy_managed.contains(expected),
                "missing {expected} in {agy_managed}"
            );
        }
        let default_managed = sbpl_for_profile_kind(
            &[],
            Network::Inherit,
            &[],
            ProfileKind::ManagedWorker,
            false,
        );
        for forbidden in [
            "pseudo-tty",
            "/dev/ptmx",
            "com.apple.sandbox.pty",
            "/dev/ttys",
        ] {
            assert!(
                !default_managed.contains(forbidden),
                "unexpected {forbidden} in default ManagedWorker: {default_managed}"
            );
        }
        for kind in [ProfileKind::Verify, ProfileKind::Reviewer] {
            for flag in [false, true] {
                let policy = sbpl_for_profile_kind(&[], Network::Inherit, &[], kind, flag);
                for forbidden in [
                    "pseudo-tty",
                    "/dev/ptmx",
                    "com.apple.sandbox.pty",
                    "/dev/ttys",
                ] {
                    assert!(
                        !policy.contains(forbidden),
                        "unexpected {forbidden} in {kind:?} (flag={flag}): {policy}"
                    );
                }
            }
        }
    }

    #[test]
    fn every_profile_allows_literal_root_read_data_for_dyld_and_never_subpath_root() {
        for kind in [
            ProfileKind::Verify,
            ProfileKind::Reviewer,
            ProfileKind::ManagedWorker,
        ] {
            let policy = sbpl_for_kind(&[], Network::Inherit, &[], kind);
            assert!(policy.contains("(allow file-read-metadata)"));
            assert!(policy.contains("(allow file-read-data (literal \"/\"))"));
            assert!(!policy.contains("(allow file-read* (literal \"/\"))"));
            assert!(!policy.contains("(subpath \"/\")"));
        }
    }

    #[test]
    fn paths_are_quoted_as_sbpl_strings() {
        assert_eq!(quote(Path::new("/a \"b\"\\c")), "\"/a \\\"b\\\"\\\\c\"");
    }
}
