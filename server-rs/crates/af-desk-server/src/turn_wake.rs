use std::path::{Path, PathBuf};

use af_desk_db::pm_swarm::RoleTurnGuard;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::af_exec::{ScopeExecRole, resolve_af_executable_with_default_xdg, role_scope_exec_argv};
use crate::providers::TurnTransport;
use crate::providers::drivers::ProviderCli;

pub const GLOBAL_ROLE_PROJECT: &str = "global";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RoleTarget {
    Orchestrator,
    Pm(String),
}

impl RoleTarget {
    pub fn role(&self) -> &'static str {
        match self {
            Self::Orchestrator => "orchestrator",
            Self::Pm(_) => "pm",
        }
    }

    pub fn project_id(&self) -> Option<&str> {
        match self {
            Self::Orchestrator => None,
            Self::Pm(project_id) => Some(project_id),
        }
    }

    pub fn from_session(role: &str, project_id: Option<&str>) -> Option<Self> {
        match role.trim().to_ascii_lowercase().as_str() {
            "orchestrator" => Some(Self::Orchestrator),
            "pm" => project_id
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(|id| Self::Pm(id.to_string())),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WakeProvenance {
    User,
    TransitionNotice,
    Relay,
    TaskChange,
}

impl WakeProvenance {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::TransitionNotice => "transition_notice",
            Self::Relay => "relay",
            Self::TaskChange => "task_change",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnWake {
    pub grant: WakeGrant,
    pub user_turn_id: String,
}

impl TurnWake {
    pub fn encode(&self) -> Option<String> {
        serde_json::to_string(self).ok()
    }

    pub fn decode(raw: &str) -> Option<Self> {
        serde_json::from_str(raw).ok()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WakeGrant {
    home_relay: Option<af_desk_db::pm_swarm::HomeRelay>,
    target: RoleTarget,
    provenance: WakeProvenance,
    estop_epoch: i64,
    binding_id: Option<String>,
    pending_consume: Option<String>,
    turn_index: i64,
    may_start_sessions: bool,
    #[serde(default)]
    pm_wake_only_failures: bool,
}

impl WakeGrant {
    pub fn new(
        target: RoleTarget,
        provenance: WakeProvenance,
        estop_epoch: i64,
        binding_id: Option<String>,
        pending_consume: Option<String>,
        turn_index: i64,
        may_start_sessions: bool,
    ) -> Self {
        Self {
            home_relay: None,
            target,
            provenance,
            estop_epoch,
            binding_id,
            pending_consume,
            turn_index,
            may_start_sessions,
            pm_wake_only_failures: false,
        }
    }

    pub fn with_pm_wake_only_failures(mut self, only_failures: bool) -> Self {
        self.pm_wake_only_failures = only_failures;
        self
    }

    pub fn with_home_relay(mut self, home_relay: af_desk_db::pm_swarm::HomeRelay) -> Self {
        self.home_relay = Some(home_relay);
        self
    }

    pub fn target(&self) -> &RoleTarget {
        &self.target
    }

    pub fn provenance(&self) -> WakeProvenance {
        self.provenance
    }

    pub fn estop_epoch(&self) -> i64 {
        self.estop_epoch
    }

    pub fn binding_id(&self) -> Option<&str> {
        self.binding_id.as_deref()
    }

    pub fn turn_index(&self) -> i64 {
        self.turn_index
    }

    pub fn may_start_sessions(&self) -> bool {
        self.may_start_sessions
    }

    pub fn user_turn_id<'a>(&'a self, local_turn: &'a str) -> &'a str {
        self.home_relay
            .as_ref()
            .map_or(local_turn, |relay| &relay.home_turn)
    }

    pub fn turn_guard(&self) -> RoleTurnGuard {
        RoleTurnGuard {
            home_relay: self.home_relay.clone(),
            estop_epoch: self.estop_epoch,
            binding: self.binding_id.clone().zip(self.pending_consume.clone()),
            pm_wake: matches!(
                self.provenance,
                WakeProvenance::TaskChange | WakeProvenance::TransitionNotice
            ),
            pm_wake_only_failures: self.pm_wake_only_failures,
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "role": self.target.role(),
            "projectId": self.target.project_id(),
            "provenance": self.provenance.as_str(),
            "estopEpoch": self.estop_epoch,
            "bindingId": self.binding_id,
            "turnIndex": self.turn_index,
            "mayStartSessions": self.may_start_sessions,
        })
    }
}

/// Linux scope wrapper that runs a PM or Orchestrator provider process under `af scope exec --role`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleScopeExec {
    af_bin: PathBuf,
    provider_bin: PathBuf,
    role: ScopeExecRole,
    project: String,
}

/// Builds the `af` arguments that run `provider_bin args…` under a role scope; `None` off Linux or for unsafe inputs.
pub fn role_scope_exec_args(
    linux: bool,
    role: ScopeExecRole,
    project: &str,
    provider_bin: &Path,
    args: &[String],
) -> Option<Vec<String>> {
    if !linux {
        return None;
    }
    let mut argv = vec![provider_bin.display().to_string()];
    argv.extend(args.iter().cloned());
    role_scope_exec_argv(role, project, None, &argv)
}

impl RoleScopeExec {
    /// Returns the wrapper for a PM or Orchestrator session when running on Linux with a resolvable `af` binary.
    pub fn for_session(
        linux: bool,
        home_dir: &Path,
        role: &str,
        project_id: Option<&str>,
        provider_bin: &Path,
    ) -> Option<Self> {
        if !linux {
            return None;
        }
        let (role, project) = match role.trim().to_ascii_lowercase().as_str() {
            "pm" => (ScopeExecRole::Pm, project_id?.trim().to_string()),
            "orchestrator" => (ScopeExecRole::Orchestrator, GLOBAL_ROLE_PROJECT.to_string()),
            _ => return None,
        };
        let af_bin = resolve_af_executable_with_default_xdg(home_dir, None).ok()?;
        Some(Self {
            af_bin,
            provider_bin: provider_bin.to_path_buf(),
            role,
            project,
        })
    }

    /// Rewrites a one-shot transport so the provider runs under `af scope exec`; ACP transports are left untouched.
    pub fn wrap(
        &self,
        cli: &ProviderCli,
        transport: &TurnTransport,
    ) -> Option<(ProviderCli, TurnTransport)> {
        let TurnTransport::OneShotCli {
            spawn,
            dialect,
            startup_timeout,
            interactive_control,
        } = transport
        else {
            return None;
        };
        let args = role_scope_exec_args(
            true,
            self.role,
            &self.project,
            &self.provider_bin,
            &spawn.args,
        )?;
        let mut wrapped_cli = cli.clone();
        wrapped_cli.binary = self.af_bin.clone();
        let prefix = args.len() - spawn.args.len();
        let mut wrapped_spawn = spawn.clone();
        wrapped_spawn.args = args;
        wrapped_spawn.settings_at = spawn.settings_at.map(|at| at + prefix);
        Some((
            wrapped_cli,
            TurnTransport::OneShotCli {
                spawn: wrapped_spawn,
                dialect: *dialect,
                startup_timeout: *startup_timeout,
                interactive_control: interactive_control.clone(),
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_scope_wrap_keeps_the_turn_input() {
        let scope = RoleScopeExec {
            af_bin: PathBuf::from("/bin/af"),
            provider_bin: PathBuf::from("/bin/claude"),
            role: ScopeExecRole::Pm,
            project: "proj-1".to_string(),
        };
        let cli = ProviderCli {
            binary: PathBuf::from("/bin/claude"),
            path: String::new(),
            cwd: std::env::temp_dir(),
            sandbox_host: crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext::default(),
            clear_inherited_env: false,
            project_ci_env: false,
            strip_ci_env: false,
            test_exec_env: None,
        };
        let transport = TurnTransport::OneShotCli {
            spawn: crate::providers::ProcessSpec {
                input: Some("  task\n".to_string()),
                args: ["-p", "--settings", "{}"].map(str::to_string).to_vec(),
                env: std::collections::BTreeMap::new(),
                env_remove: Vec::new(),
                login_guard: Default::default(),
                settings_at: Some(2),
                write_boundary: Default::default(),
            },
            dialect: crate::providers::StreamDialect::ClaudeStreamJson,
            startup_timeout: crate::providers::StartupTimeout::Standard,
            interactive_control: None,
        };
        let Some((wrapped_cli, TurnTransport::OneShotCli { spawn, .. })) =
            scope.wrap(&cli, &transport)
        else {
            panic!("wrapped one-shot transport");
        };
        assert_eq!(wrapped_cli.binary, PathBuf::from("/bin/af"));
        assert_eq!(spawn.input.as_deref(), Some("  task\n"));
        assert_eq!(
            spawn.settings_at.map(|at| spawn.args[at].as_str()),
            Some("{}")
        );
    }
}
