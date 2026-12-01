use crate::Host;

pub const SUPPORTED_HOSTS: [Host; 3] = [Host::Claude, Host::Codex, Host::Agy];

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
    pub host: Host,
    pub transport: ManagedTransport,
    pub spawn_enabled: bool,
    pub home_isolation: HomeIsolation,
    pub supports_macos_seatbelt: bool,
    pub supports_linux_landlock: bool,
    pub forbidden_flags: &'static [&'static str],
    pub stripped_env_keys: &'static [&'static str],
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

pub fn managed_launcher_spec(host: Host) -> Option<ManagedLauncherSpec> {
    match host {
        Host::Claude => Some(ManagedLauncherSpec {
            host,
            transport: ManagedTransport::CliArgs,
            spawn_enabled: true,
            home_isolation: HomeIsolation::CleanPerGeneration,
            supports_macos_seatbelt: true,
            supports_linux_landlock: true,
            forbidden_flags: &CLAUDE_FORBIDDEN_FLAGS,
            stripped_env_keys: &PARENT_SESSION_ENV_KEYS,
        }),
        Host::Codex => Some(ManagedLauncherSpec {
            host,
            transport: ManagedTransport::CliArgs,
            spawn_enabled: true,
            home_isolation: HomeIsolation::CleanPerGeneration,
            supports_macos_seatbelt: true,
            supports_linux_landlock: true,
            forbidden_flags: &CODEX_FORBIDDEN_FLAGS,
            stripped_env_keys: &PARENT_SESSION_ENV_KEYS,
        }),
        Host::Agy => Some(ManagedLauncherSpec {
            host,
            transport: ManagedTransport::AcpStdio,
            spawn_enabled: crate::agy::AGY_SPAWN_ENABLED,
            home_isolation: HomeIsolation::CallerHomeException,
            supports_macos_seatbelt: true,
            supports_linux_landlock: true,
            forbidden_flags: &crate::agy_acp::FORBIDDEN_FLAGS,
            stripped_env_keys: &crate::agy_acp::STRIPPED_ENV_KEYS,
        }),
        Host::Omp | Host::Pi | Host::Generic => None,
    }
}

pub fn enabled_managed_providers() -> Vec<&'static str> {
    SUPPORTED_HOSTS
        .into_iter()
        .filter_map(managed_launcher_spec)
        .filter(|spec| spec.spawn_enabled)
        .map(|spec| spec.host.name())
        .collect()
}

pub fn is_enabled_managed_provider(name: &str) -> bool {
    Host::parse(name)
        .and_then(managed_launcher_spec)
        .is_some_and(|spec| spec.spawn_enabled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_supported_host_shares_the_uniform_launcher_and_capability_contract() {
        for host in SUPPORTED_HOSTS {
            let spec = managed_launcher_spec(host).expect("supported host has launcher spec");
            assert_eq!(spec.host, host);
            assert!(spec.supports_macos_seatbelt && spec.supports_linux_landlock);
            assert!(!spec.forbidden_flags.is_empty());
            for parent_key in PARENT_SESSION_ENV_KEYS {
                assert!(
                    spec.stripped_env_keys.contains(&parent_key),
                    "{host:?} {parent_key}"
                );
            }
            let caps = crate::caps::capabilities(host).expect("supported host has capabilities");
            assert!(caps.roles.session.available, "{host:?} session role");
            assert!(!caps.registration.is_empty(), "{host:?} registration");
            assert!(
                caps.events
                    .registered
                    .contains(&crate::event::EventKind::PreTool),
                "{host:?} registers pre_tool"
            );
        }
        assert_eq!(enabled_managed_providers(), vec!["claude", "codex"]);
        assert!(is_enabled_managed_provider("claude"));
        assert!(is_enabled_managed_provider("codex"));
        assert!(!is_enabled_managed_provider("agy"));
        assert!(!is_enabled_managed_provider("unknown"));
    }
}
