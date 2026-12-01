use crate::Host;
use crate::caps::{Capabilities, capabilities};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ManagedHost {
    Claude,
    Codex,
    Agy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManagedTransport {
    CliArgs,
    AcpStdio,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeIsolation {
    CleanPerGeneration,
    CallerHomeException,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ManagedLauncherSpec {
    pub host: ManagedHost,
    pub transport: ManagedTransport,
    pub spawn_enabled: bool,
    pub reinject_enabled: bool,
    pub home_isolation: HomeIsolation,
    pub supports_macos_seatbelt: bool,
    pub supports_linux_landlock: bool,
    pub forbidden_flags: &'static [&'static str],
    pub stripped_env_keys: &'static [&'static str],
    pub protected_config_names: &'static [&'static str],
}

const CLAUDE_FORBIDDEN_FLAGS: [&str; 2] = [
    "--dangerously-skip-permissions",
    "--permission-mode=bypassPermissions",
];
const CODEX_FORBIDDEN_FLAGS: [&str; 2] = [
    "--dangerously-bypass-approvals-and-sandbox",
    "--dangerously-bypass-hook-trust",
];
const PARENT_SESSION_ENV_KEYS: [&str; 3] = ["CLAUDECODE", "CODEX_THREAD_ID", "AF_HOST_SESSION"];
const CLAUDE_PROTECTED_CONFIG: [&str; 1] = [".claude"];
const CODEX_PROTECTED_CONFIG: [&str; 1] = [".codex"];
const AGY_PROTECTED_CONFIG: [&str; 2] = [".gemini", ".agents"];

impl ManagedHost {
    pub const ALL: [Self; 3] = [Self::Claude, Self::Codex, Self::Agy];

    pub fn from_name(name: &str) -> Result<Self, &'static str> {
        match name {
            "claude" => Ok(Self::Claude),
            "codex" => Ok(Self::Codex),
            "agy" => Ok(Self::Agy),
            _ => Err("unsupported managed host"),
        }
    }

    pub const fn from_host(host: Host) -> Option<Self> {
        match host {
            Host::Claude => Some(Self::Claude),
            Host::Codex => Some(Self::Codex),
            Host::Agy => Some(Self::Agy),
            Host::Omp | Host::Pi | Host::Generic => None,
        }
    }

    pub const fn as_host(self) -> Host {
        match self {
            Self::Claude => Host::Claude,
            Self::Codex => Host::Codex,
            Self::Agy => Host::Agy,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Agy => "agy",
        }
    }

    pub const fn descriptor(self) -> ManagedLauncherSpec {
        match self {
            Self::Claude => ManagedLauncherSpec {
                host: self,
                transport: ManagedTransport::CliArgs,
                spawn_enabled: true,
                reinject_enabled: true,
                home_isolation: HomeIsolation::CleanPerGeneration,
                supports_macos_seatbelt: true,
                supports_linux_landlock: true,
                forbidden_flags: &CLAUDE_FORBIDDEN_FLAGS,
                stripped_env_keys: &PARENT_SESSION_ENV_KEYS,
                protected_config_names: &CLAUDE_PROTECTED_CONFIG,
            },
            Self::Codex => ManagedLauncherSpec {
                host: self,
                transport: ManagedTransport::CliArgs,
                spawn_enabled: true,
                reinject_enabled: true,
                home_isolation: HomeIsolation::CleanPerGeneration,
                supports_macos_seatbelt: true,
                supports_linux_landlock: true,
                forbidden_flags: &CODEX_FORBIDDEN_FLAGS,
                stripped_env_keys: &PARENT_SESSION_ENV_KEYS,
                protected_config_names: &CODEX_PROTECTED_CONFIG,
            },
            Self::Agy => ManagedLauncherSpec {
                host: self,
                transport: ManagedTransport::AcpStdio,
                spawn_enabled: crate::agy::AGY_SPAWN_ENABLED,
                reinject_enabled: crate::agy::REINJECT_ENABLED,
                home_isolation: HomeIsolation::CallerHomeException,
                supports_macos_seatbelt: true,
                supports_linux_landlock: true,
                forbidden_flags: &crate::agy_acp::FORBIDDEN_FLAGS,
                stripped_env_keys: &crate::agy_acp::STRIPPED_ENV_KEYS,
                protected_config_names: &AGY_PROTECTED_CONFIG,
            },
        }
    }

    pub fn capabilities(self) -> Option<Capabilities> {
        capabilities(self.as_host())
    }

    pub const fn is_enabled(self) -> bool {
        self.descriptor().spawn_enabled
    }
}

pub fn managed_launcher_spec(host: Host) -> Option<ManagedLauncherSpec> {
    ManagedHost::from_host(host).map(ManagedHost::descriptor)
}

pub fn enabled_managed_providers() -> Vec<&'static str> {
    ManagedHost::ALL
        .into_iter()
        .filter(|h| h.is_enabled())
        .map(ManagedHost::name)
        .collect()
}

pub fn is_enabled_managed_provider(name: &str) -> bool {
    ManagedHost::from_name(name).is_ok_and(ManagedHost::is_enabled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_supported_host_shares_the_uniform_launcher_and_capability_contract() {
        for managed in ManagedHost::ALL {
            assert_eq!(ManagedHost::from_name(managed.name()), Ok(managed));
            assert_eq!(ManagedHost::from_host(managed.as_host()), Some(managed));
            let spec = managed.descriptor();
            assert_eq!(spec.host, managed);
            assert_eq!(managed_launcher_spec(managed.as_host()), Some(spec));
            assert!(spec.supports_macos_seatbelt && spec.supports_linux_landlock);
            assert!(!spec.forbidden_flags.is_empty());
            assert!(!spec.protected_config_names.is_empty());
            for parent_key in PARENT_SESSION_ENV_KEYS {
                assert!(
                    spec.stripped_env_keys.contains(&parent_key),
                    "{managed:?} {parent_key}"
                );
            }
            let caps = managed
                .capabilities()
                .expect("every managed host declares capabilities");
            assert!(caps.roles.session.available, "{managed:?} session role");
            assert!(!caps.registration.is_empty(), "{managed:?} registration");
            assert!(
                caps.events
                    .registered
                    .contains(&crate::event::EventKind::PreTool),
                "{managed:?} registers pre_tool"
            );
        }
        assert!(ManagedHost::from_name("unknown").is_err());
        assert_eq!(enabled_managed_providers(), vec!["claude", "codex"]);
        assert!(is_enabled_managed_provider("claude"));
        assert!(is_enabled_managed_provider("codex"));
        assert!(!is_enabled_managed_provider("agy"));
        assert!(!is_enabled_managed_provider("unknown"));
    }
}
