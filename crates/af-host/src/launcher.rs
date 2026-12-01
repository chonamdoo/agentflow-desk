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
pub enum SupportedBackends {
    LinuxLandlockOnly,
    MacOsSeatbeltAndLinuxLandlock,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ManagedLauncherSpec {
    pub host: ManagedHost,
    pub transport: ManagedTransport,
    pub spawn_enabled: bool,
    pub reinject_enabled: bool,
    pub home_isolation: HomeIsolation,
    pub supported_backends: SupportedBackends,
}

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
                supported_backends: SupportedBackends::LinuxLandlockOnly,
            },
            Self::Codex => ManagedLauncherSpec {
                host: self,
                transport: ManagedTransport::CliArgs,
                spawn_enabled: true,
                reinject_enabled: true,
                home_isolation: HomeIsolation::CleanPerGeneration,
                supported_backends: SupportedBackends::LinuxLandlockOnly,
            },
            Self::Agy => ManagedLauncherSpec {
                host: self,
                transport: ManagedTransport::AcpStdio,
                spawn_enabled: crate::agy::AGY_SPAWN_ENABLED,
                reinject_enabled: crate::agy::REINJECT_ENABLED,
                home_isolation: HomeIsolation::CallerHomeException,
                supported_backends: SupportedBackends::MacOsSeatbeltAndLinuxLandlock,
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
        assert_eq!(
            ManagedHost::Agy.descriptor().supported_backends,
            SupportedBackends::MacOsSeatbeltAndLinuxLandlock
        );
        assert_eq!(
            ManagedHost::Claude.descriptor().supported_backends,
            SupportedBackends::LinuxLandlockOnly
        );
        assert_eq!(
            ManagedHost::Codex.descriptor().supported_backends,
            SupportedBackends::LinuxLandlockOnly
        );
        assert_eq!(enabled_managed_providers(), vec!["claude", "codex"]);
        assert!(is_enabled_managed_provider("claude"));
        assert!(is_enabled_managed_provider("codex"));
        assert!(!is_enabled_managed_provider("agy"));
        assert!(!is_enabled_managed_provider("unknown"));
    }
}
