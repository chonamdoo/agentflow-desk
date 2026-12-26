use crate::Host;
use crate::caps::{Capabilities, capabilities};
use crate::cli::{
    ArgvRules, CLAUDE_AUTH_ENV, CLAUDE_ISOLATION, CODEX_AUTH_ENV, CODEX_BASE_ISOLATION,
    CODEX_TELEMETRY_ENV, CODEX_TELEMETRY_OFF, CliUsage, CliWorker, EffortArg, PrefixChannel,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ManagedHost {
    Claude,
    Codex,
    Agy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManagedTransport {
    CliArgs(CliWorker),
    AcpStdio,
}

impl ManagedTransport {
    pub const fn name(self) -> &'static str {
        match self {
            Self::CliArgs(_) => "cli_args",
            Self::AcpStdio => "acp_stdio",
        }
    }
}

/// Which starts without a person at the terminal a provider allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnattendedStart {
    None,
    FactoryIssue,
    Any,
}

impl UnattendedStart {
    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::FactoryIssue => "factory_issue",
            Self::Any => "any",
        }
    }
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
    pub id: &'static str,
    pub host: ManagedHost,
    /// A host session of this provider can carry out a run.
    pub attached: bool,
    /// `af run-tasks` can launch this provider.
    pub managed: bool,
    pub transport: ManagedTransport,
    pub spawn_enabled: bool,
    pub reinject_enabled: bool,
    pub home_isolation: HomeIsolation,
    pub supported_backends: SupportedBackends,
    pub unattended_start: UnattendedStart,
    /// A launch needs a passed measurement of this machine.
    pub live_gate: bool,
    /// A managed call of this provider reports its cost in USD.
    pub usd_expected: bool,
    /// The price-table models named without a provider belong to it.
    pub bare_model_prefix: Option<&'static str>,
    /// Names the CLI resolves itself; never a full model id.
    pub model_aliases: &'static [&'static str],
    /// The flags by which an attached session's argv names its model.
    pub attached_model_flags: &'static [&'static str],
    /// The worker of a new run whose start names none.
    pub default_worker: bool,
    /// The worker of an earlier kit's run that recorded none.
    pub unrecorded_worker: bool,
}

/// Every worker provider of this kit.
pub const WORKERS: [ManagedLauncherSpec; 3] = [
    ManagedHost::Claude.descriptor(),
    ManagedHost::Codex.descriptor(),
    ManagedHost::Agy.descriptor(),
];

impl ManagedLauncherSpec {
    pub const fn launchable(&self) -> bool {
        self.managed && self.spawn_enabled
    }

    pub fn owns_bare_model(&self, model: &str) -> bool {
        self.bare_model_prefix
            .is_some_and(|prefix| model.starts_with(prefix))
    }

    /// The model that the arguments of an attached session ask for.
    pub fn attached_model<'a>(&self, args: &'a [String]) -> Option<&'a str> {
        let mut model = None;
        let mut rest = args.iter().take_while(|arg| *arg != "--");
        while let Some(arg) = rest.next() {
            if self.attached_model_flags.contains(&arg.as_str()) {
                model = rest.next().map(String::as_str);
            } else if let Some((flag, value)) = arg.split_once('=')
                && self.attached_model_flags.contains(&flag)
            {
                model = Some(value);
            }
        }
        model.filter(|model| !model.is_empty())
    }
}

pub fn find<'a>(workers: &'a [ManagedLauncherSpec], id: &str) -> Option<&'a ManagedLauncherSpec> {
    workers.iter().find(|spec| spec.id == id)
}

/// The provider and the model name of a `run.created.providers` pin:
/// `<provider>:<model>`, or a price-table name owned by `bare_model_prefix`.
pub fn split_model_pin<'a>(
    workers: &'a [ManagedLauncherSpec],
    pin: &'a str,
) -> Option<(&'a str, &'a str)> {
    pin.split_once(':').or_else(|| {
        workers
            .iter()
            .find(|spec| spec.owns_bare_model(pin))
            .map(|spec| (spec.id, pin))
    })
}

pub fn default_worker(workers: &[ManagedLauncherSpec]) -> Option<&ManagedLauncherSpec> {
    workers.iter().find(|spec| spec.default_worker)
}

pub fn unrecorded_worker(workers: &[ManagedLauncherSpec]) -> Option<&ManagedLauncherSpec> {
    workers.iter().find(|spec| spec.unrecorded_worker)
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
                id: self.name(),
                host: self,
                attached: true,
                managed: true,
                transport: ManagedTransport::CliArgs(CliWorker {
                    fixed: &[&CLAUDE_ISOLATION],
                    overrides: &[("--permission-mode", "acceptEdits")],
                    checkout_flag: None,
                    model_flag: "--model",
                    effort: EffortArg::Flag("--effort"),
                    prefix: PrefixChannel::SystemFile("--append-system-prompt-file"),
                    budget_flag: Some("--max-budget-usd"),
                    auth_env: &CLAUDE_AUTH_ENV,
                    env: &[],
                    usage: CliUsage::ClaudeResultJson,
                    argv_rules: ArgvRules::Unrestricted,
                }),
                spawn_enabled: true,
                reinject_enabled: true,
                home_isolation: HomeIsolation::CleanPerGeneration,
                supported_backends: SupportedBackends::LinuxLandlockOnly,
                unattended_start: UnattendedStart::Any,
                live_gate: false,
                usd_expected: true,
                bare_model_prefix: Some("claude-"),
                model_aliases: &[
                    "default", "best", "opusplan", "fable", "opus", "sonnet", "haiku",
                ],
                attached_model_flags: &["--model"],
                default_worker: true,
                unrecorded_worker: true,
            },
            Self::Codex => ManagedLauncherSpec {
                id: self.name(),
                host: self,
                attached: true,
                managed: true,
                transport: ManagedTransport::CliArgs(CliWorker {
                    fixed: &[
                        &CODEX_BASE_ISOLATION,
                        &CODEX_TELEMETRY_OFF,
                        &["--sandbox", "danger-full-access"],
                    ],
                    overrides: &[],
                    checkout_flag: Some("--cd"),
                    model_flag: "--model",
                    effort: EffortArg::Config {
                        flag: "-c",
                        key: "model_reasoning_effort",
                    },
                    prefix: PrefixChannel::ReadRequest,
                    budget_flag: None,
                    auth_env: &CODEX_AUTH_ENV,
                    env: &CODEX_TELEMETRY_ENV,
                    usage: CliUsage::CodexTotalTokens,
                    argv_rules: ArgvRules::CodexExec,
                }),
                spawn_enabled: true,
                reinject_enabled: true,
                home_isolation: HomeIsolation::CleanPerGeneration,
                supported_backends: SupportedBackends::LinuxLandlockOnly,
                unattended_start: UnattendedStart::Any,
                live_gate: false,
                usd_expected: false,
                bare_model_prefix: None,
                model_aliases: &["default"],
                attached_model_flags: &["--model", "-m"],
                default_worker: false,
                unrecorded_worker: false,
            },
            Self::Agy => ManagedLauncherSpec {
                id: self.name(),
                host: self,
                attached: false,
                managed: true,
                transport: ManagedTransport::AcpStdio,
                spawn_enabled: crate::agy::AGY_SPAWN_ENABLED,
                reinject_enabled: crate::agy::REINJECT_ENABLED,
                home_isolation: HomeIsolation::CallerHomeException,
                supported_backends: SupportedBackends::MacOsSeatbeltAndLinuxLandlock,
                unattended_start: UnattendedStart::None,
                live_gate: true,
                usd_expected: false,
                bare_model_prefix: None,
                model_aliases: &["default"],
                attached_model_flags: &[],
                default_worker: false,
                unrecorded_worker: false,
            },
        }
    }

    pub fn capabilities(self) -> Option<Capabilities> {
        capabilities(self.as_host())
    }

    pub const fn is_enabled(self) -> bool {
        self.descriptor().launchable()
    }
}

pub fn managed_launcher_spec(host: Host) -> Option<ManagedLauncherSpec> {
    ManagedHost::from_host(host).map(ManagedHost::descriptor)
}

pub fn enabled_managed_providers() -> Vec<&'static str> {
    WORKERS
        .iter()
        .filter(|spec| spec.launchable())
        .map(|spec| spec.id)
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

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(|w| (*w).to_owned()).collect()
    }

    fn worker_argv(host: ManagedHost, model: Option<&str>, effort: Option<&str>) -> Vec<String> {
        let ManagedTransport::CliArgs(cli) = host.descriptor().transport else {
            panic!("{host:?} is not started from the command line");
        };
        cli.argv(&crate::cli::CliLaunch {
            checkout: "/ws",
            model,
            effort,
            prefix_file: "/r/prefix.md",
            message: "do it",
            budget_usd: Some(1.5),
        })
    }

    #[test]
    fn worker_argv_is_the_argv_of_earlier_kits() {
        assert_eq!(
            worker_argv(ManagedHost::Claude, Some("claude-opus-5-5"), Some("high")),
            words(&[
                "--max-budget-usd",
                "1.500000",
                "-p",
                "--safe-mode",
                "--permission-mode",
                "acceptEdits",
                "--no-session-persistence",
                "--output-format",
                "json",
                "--model",
                "claude-opus-5-5",
                "--effort",
                "high",
                "--append-system-prompt-file",
                "/r/prefix.md",
                "do it",
            ])
        );
        assert_eq!(
            worker_argv(ManagedHost::Codex, Some("gpt-6.1-sol"), Some("high")),
            words(&[
                "exec",
                "--skip-git-repo-check",
                "--ephemeral",
                "--ignore-user-config",
                "-c",
                "project_doc_max_bytes=0",
                "-c",
                "skills.include_instructions=false",
                "-c",
                "analytics.enabled=false",
                "-c",
                "otel.metrics_exporter=\"none\"",
                "-c",
                "feedback.enabled=false",
                "--sandbox",
                "danger-full-access",
                "--cd",
                "/ws",
                "--model",
                "gpt-6.1-sol",
                "-c",
                "model_reasoning_effort=\"high\"",
                "Read and follow the stable instructions in /r/prefix.md before working.\ndo it",
            ])
        );
    }

    #[test]
    fn a_launch_without_a_model_passes_no_model_flag() {
        for host in [ManagedHost::Claude, ManagedHost::Codex] {
            let with = worker_argv(host, Some("some-model"), None);
            let without = worker_argv(host, None, None);
            assert!(!without.iter().any(|w| w == "--model"), "{without:?}");
            let expected: Vec<String> = with
                .into_iter()
                .filter(|w| w != "--model" && w != "some-model")
                .collect();
            assert_eq!(without, expected);
        }
    }

    #[test]
    fn exactly_one_descriptor_holds_each_exclusive_mark() {
        let count = |mark: fn(&ManagedLauncherSpec) -> bool| {
            WORKERS.iter().filter(|spec| mark(spec)).count()
        };
        assert_eq!(count(|spec| spec.default_worker), 1);
        assert_eq!(count(|spec| spec.unrecorded_worker), 1);
        assert_eq!(WORKERS.map(|spec| spec.host), ManagedHost::ALL);
        let mut ids = WORKERS.map(|spec| spec.id).to_vec();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), WORKERS.len());
    }
}
