use std::fs;
use std::path::{Path, PathBuf};

use crate::provider_update::version::parse_strict_cli_version;
use crate::providers::{
    CliInstallMethod, CliInstallMethodSpec, CliUpdateSpec, OfficialVersionSource, SupportedProvider,
};
pub use crate::setup_status::{SetupProbeEnv, find_executable};

pub const CLAUDE_INSTALL_METHODS: &[CliInstallMethodSpec] = &[
    CliInstallMethodSpec {
        method: CliInstallMethod::Native,
        version_source: OfficialVersionSource::GithubReleases {
            owner: "anthropics",
            repo: "claude-code",
            tag_prefixes: &["v"],
        },
        channel: "stable",
        self_update_supported: true,
        update_argv: &["update"],
        min_compatible_version: Some("1.0.0"),
        max_compatible_major: None,
    },
    CliInstallMethodSpec {
        method: CliInstallMethod::Npm,
        version_source: OfficialVersionSource::NpmRegistry {
            package: "@anthropic-ai/claude-code",
            github_release_repo: Some(("anthropics", "claude-code", &["v"])),
        },
        channel: "stable",
        self_update_supported: true,
        update_argv: &["update"],
        min_compatible_version: Some("1.0.0"),
        max_compatible_major: None,
    },
    CliInstallMethodSpec {
        method: CliInstallMethod::Homebrew,
        version_source: OfficialVersionSource::GithubReleases {
            owner: "anthropics",
            repo: "claude-code",
            tag_prefixes: &["v"],
        },
        channel: "stable",
        self_update_supported: false,
        update_argv: &[],
        min_compatible_version: Some("1.0.0"),
        max_compatible_major: None,
    },
];

pub const CODEX_INSTALL_METHODS: &[CliInstallMethodSpec] = &[
    CliInstallMethodSpec {
        method: CliInstallMethod::Npm,
        version_source: OfficialVersionSource::NpmRegistry {
            package: "@openai/codex",
            github_release_repo: Some(("openai", "codex", &["rust-v", "v"])),
        },
        channel: "stable",
        self_update_supported: true,
        update_argv: &["update"],
        min_compatible_version: Some("0.1.0"),
        max_compatible_major: None,
    },
    CliInstallMethodSpec {
        method: CliInstallMethod::Native,
        version_source: OfficialVersionSource::GithubReleases {
            owner: "openai",
            repo: "codex",
            tag_prefixes: &["rust-v", "v"],
        },
        channel: "stable",
        self_update_supported: true,
        update_argv: &["update"],
        min_compatible_version: Some("0.1.0"),
        max_compatible_major: None,
    },
    CliInstallMethodSpec {
        method: CliInstallMethod::Homebrew,
        version_source: OfficialVersionSource::GithubReleases {
            owner: "openai",
            repo: "codex",
            tag_prefixes: &["rust-v", "v"],
        },
        channel: "stable",
        self_update_supported: false,
        update_argv: &[],
        min_compatible_version: Some("0.1.0"),
        max_compatible_major: None,
    },
];

pub const AGY_INSTALL_METHODS: &[CliInstallMethodSpec] = &[CliInstallMethodSpec {
    method: CliInstallMethod::Native,
    version_source: OfficialVersionSource::None,
    channel: "stable",
    self_update_supported: true,
    update_argv: &["update"],
    min_compatible_version: Some("0.1.0"),
    max_compatible_major: None,
}];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliUpdateDescriptor {
    pub id: String,
    pub binary_name: String,
    pub spec: CliUpdateSpec,
}

#[derive(Debug, Clone, Default)]
pub struct CliUpdateRegistry {
    entries: Vec<CliUpdateDescriptor>,
}

impl CliUpdateRegistry {
    pub fn for_supported_providers() -> Self {
        let mut registry = Self::default();
        for provider in SupportedProvider::ALL {
            let desc = provider.descriptor();
            registry.register(CliUpdateDescriptor {
                id: desc.id.to_string(),
                binary_name: desc.binary_name.to_string(),
                spec: desc.cli_update,
            });
        }
        registry
    }

    pub fn register(&mut self, descriptor: CliUpdateDescriptor) {
        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|item| item.id.eq_ignore_ascii_case(&descriptor.id))
        {
            *existing = descriptor;
        } else {
            self.entries.push(descriptor);
        }
    }

    pub fn get(&self, id: &str) -> Option<&CliUpdateDescriptor> {
        let key = id.trim();
        self.entries
            .iter()
            .find(|item| item.id.eq_ignore_ascii_case(key))
    }

    pub fn supports_local_cli_management(&self, id: &str) -> bool {
        self.get(id)
            .is_some_and(|entry| entry.spec.managed_local_cli)
    }

    pub fn entries(&self) -> &[CliUpdateDescriptor] {
        &self.entries
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledCliTarget {
    pub raw_path: PathBuf,
    pub normalized_raw_path: PathBuf,
    pub resolved_path: PathBuf,
    pub canonical_path_str: String,
    pub install_method: CliInstallMethod,
    pub install_method_supported: bool,
    pub channel: &'static str,
    pub update_argv: &'static [&'static str],
    pub version_source: OfficialVersionSource,
    pub min_compatible_version: Option<&'static str>,
    pub max_compatible_major: Option<u64>,
}

pub fn normalize_entry_path_preserving_leaf_symlink(raw: &Path) -> PathBuf {
    let Some(file_name) = raw.file_name() else {
        return raw.to_path_buf();
    };
    match raw.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => fs::canonicalize(parent)
            .map(|canon_parent| canon_parent.join(file_name))
            .unwrap_or_else(|_| raw.to_path_buf()),
        _ => raw.to_path_buf(),
    }
}

pub fn detect_install_method(raw_path: &Path, resolved_path: &Path) -> CliInstallMethod {
    let resolved_low = resolved_path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    let raw_low = raw_path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();

    if resolved_low.contains("/nix/store/") || raw_low.contains("/nix/store/") {
        return CliInstallMethod::Nix;
    }
    if resolved_low.contains("/snap/") || raw_low.contains("/snap/") {
        return CliInstallMethod::Snap;
    }
    if resolved_low.contains("/cellar/") || resolved_low.contains("/caskroom/") {
        return CliInstallMethod::Homebrew;
    }
    if resolved_low.contains("/node_modules/")
        || resolved_low.contains("/.pnpm/")
        || resolved_low.contains("/.yarn/")
        || resolved_low.contains("/.bun/install/global/")
        || resolved_low.contains("/.volta/tools/image/packages/")
    {
        return CliInstallMethod::Npm;
    }
    if resolved_low.starts_with("/usr/bin/")
        || resolved_low.starts_with("/bin/")
        || resolved_low.starts_with("/usr/sbin/")
        || resolved_low.starts_with("/sbin/")
    {
        return CliInstallMethod::SystemPackage;
    }
    CliInstallMethod::Native
}

pub fn resolve_install_policy(
    spec: &CliUpdateSpec,
    method: CliInstallMethod,
) -> Option<&'static CliInstallMethodSpec> {
    if !spec.managed_local_cli {
        return None;
    }
    spec.install_methods
        .iter()
        .find(|policy| policy.method == method)
}

pub fn inspect_installed_cli_target(
    binary_name: &str,
    spec: &CliUpdateSpec,
    probe_env: &SetupProbeEnv,
) -> Option<InstalledCliTarget> {
    if !spec.managed_local_cli {
        return None;
    }
    let raw_path = find_executable(binary_name, probe_env)?;
    let normalized_raw_path = normalize_entry_path_preserving_leaf_symlink(&raw_path);
    let resolved_path = fs::canonicalize(&raw_path).ok()?;
    if !resolved_path.is_file() {
        return None;
    }
    let canonical_path_str = resolved_path.to_string_lossy().into_owned();
    let install_method = detect_install_method(&normalized_raw_path, &resolved_path);
    let policy = resolve_install_policy(spec, install_method);
    let (
        install_method_supported,
        channel,
        update_argv,
        version_source,
        min_compatible_version,
        max_compatible_major,
    ) = match policy {
        Some(p) => (
            p.self_update_supported && !p.update_argv.is_empty(),
            p.channel,
            p.update_argv,
            if spec.latest_version_check {
                p.version_source
            } else {
                OfficialVersionSource::None
            },
            p.min_compatible_version,
            p.max_compatible_major,
        ),
        None => (
            false,
            "stable",
            &[][..],
            OfficialVersionSource::None,
            None,
            None,
        ),
    };
    Some(InstalledCliTarget {
        raw_path,
        normalized_raw_path,
        resolved_path,
        canonical_path_str,
        install_method,
        install_method_supported,
        channel,
        update_argv,
        version_source,
        min_compatible_version,
        max_compatible_major,
    })
}

pub fn is_same_install_target(
    before_normalized_raw: &Path,
    before_resolved: &Path,
    after_normalized_raw: &Path,
    after_resolved: &Path,
) -> bool {
    if before_normalized_raw != after_normalized_raw {
        return false;
    }
    if before_resolved == after_resolved {
        return true;
    }
    let before_parent = before_resolved.parent();
    let after_parent = after_resolved.parent();
    if before_parent.is_none() || before_parent != after_parent {
        return false;
    }
    let before_is_symlink_target = before_normalized_raw != before_resolved;
    let after_is_symlink_target = after_normalized_raw != after_resolved;
    if !before_is_symlink_target || !after_is_symlink_target {
        return false;
    }
    let before_leaf = before_resolved.file_name().and_then(|s| s.to_str());
    let after_leaf = after_resolved.file_name().and_then(|s| s.to_str());
    match (before_leaf, after_leaf) {
        (Some(b), Some(a)) => {
            parse_strict_cli_version(b).is_some() && parse_strict_cli_version(a).is_some()
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_install_methods_from_resolved_paths() {
        assert_eq!(
            detect_install_method(
                Path::new("/Users/dev/.nvm/versions/node/v24/bin/codex"),
                Path::new(
                    "/Users/dev/.nvm/versions/node/v24/lib/node_modules/@openai/codex/bin/codex.js"
                )
            ),
            CliInstallMethod::Npm
        );
        assert_eq!(
            detect_install_method(
                Path::new("/Users/dev/.local/bin/claude"),
                Path::new("/Users/dev/.local/share/claude/versions/2.1.353")
            ),
            CliInstallMethod::Native
        );
        assert_eq!(
            detect_install_method(
                Path::new("/opt/homebrew/bin/codex"),
                Path::new("/opt/homebrew/Cellar/codex/0.179.0/bin/codex")
            ),
            CliInstallMethod::Homebrew
        );
        assert_eq!(
            detect_install_method(
                Path::new("/opt/homebrew/bin/codex"),
                Path::new(
                    "/opt/homebrew/Cellar/codex/0.179.0/libexec/lib/node_modules/@openai/codex/bin/codex.js"
                )
            ),
            CliInstallMethod::Homebrew
        );
        assert_eq!(
            detect_install_method(
                Path::new("/opt/homebrew/bin/codex"),
                Path::new("/opt/homebrew/lib/node_modules/@openai/codex/bin/codex.js")
            ),
            CliInstallMethod::Npm
        );
        assert_eq!(
            detect_install_method(
                Path::new("/home/linuxbrew/.linuxbrew/bin/codex"),
                Path::new("/home/linuxbrew/.linuxbrew/lib/node_modules/@openai/codex/bin/codex.js")
            ),
            CliInstallMethod::Npm
        );
        assert_eq!(
            detect_install_method(
                Path::new("/run/current-system/sw/bin/claude"),
                Path::new("/nix/store/abc123-claude/bin/claude")
            ),
            CliInstallMethod::Nix
        );
        assert_eq!(
            detect_install_method(
                Path::new("/snap/bin/claude"),
                Path::new("/snap/claude/42/bin/claude")
            ),
            CliInstallMethod::Snap
        );
        assert_eq!(
            detect_install_method(Path::new("/usr/bin/codex"), Path::new("/usr/bin/codex")),
            CliInstallMethod::SystemPackage
        );
    }

    #[test]
    fn same_install_target_allows_versioned_symlink_swap_and_rejects_path_hijack() {
        assert!(is_same_install_target(
            Path::new("/Users/dev/.local/bin/claude"),
            Path::new("/Users/dev/.local/share/claude/versions/2.1.353"),
            Path::new("/Users/dev/.local/bin/claude"),
            Path::new("/Users/dev/.local/share/claude/versions/2.1.354"),
        ));
        assert!(!is_same_install_target(
            Path::new("/Users/dev/.local/bin/claude"),
            Path::new("/Users/dev/.local/share/claude/versions/2.1.353"),
            Path::new("/opt/other/bin/claude"),
            Path::new("/opt/other/bin/claude"),
        ));
        assert!(!is_same_install_target(
            Path::new("/Users/dev/.local/bin/claude"),
            Path::new("/Users/dev/.local/share/claude/versions/2.1.353"),
            Path::new("/Users/dev/.local/bin/claude"),
            Path::new("/tmp/hijack/2.1.354"),
        ));
    }

    #[test]
    fn registry_supports_extensible_cli_and_excludes_api_only_providers() {
        let mut reg = CliUpdateRegistry::for_supported_providers();
        assert!(reg.supports_local_cli_management("claude"));
        assert!(reg.supports_local_cli_management("codex"));
        assert!(reg.supports_local_cli_management("agy"));

        reg.register(CliUpdateDescriptor {
            id: "future-cli".to_string(),
            binary_name: "future-cli".to_string(),
            spec: CliUpdateSpec {
                managed_local_cli: true,
                latest_version_check: true,
                opt_in_auto_update: false,
                update_argv: &["self-update"],
                disable_auto_update_env: None,
                latest_version_source: None,
                install_methods: CLAUDE_INSTALL_METHODS,
            },
        });
        reg.register(CliUpdateDescriptor {
            id: "openai-responses".to_string(),
            binary_name: "".to_string(),
            spec: CliUpdateSpec {
                managed_local_cli: false,
                latest_version_check: false,
                opt_in_auto_update: false,
                update_argv: &[],
                disable_auto_update_env: None,
                latest_version_source: None,
                install_methods: &[],
            },
        });

        assert!(reg.supports_local_cli_management("future-cli"));
        assert!(!reg.supports_local_cli_management("openai-responses"));
    }
}
