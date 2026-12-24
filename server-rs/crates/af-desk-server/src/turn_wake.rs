use std::path::{Path, PathBuf};

use crate::features::af_cli::cli::{
    ScopeExecRole, resolve_af_executable_with_default_xdg, role_scope_exec_argv,
};
use crate::providers::TurnTransport;
use crate::providers::drivers::ProviderCli;

pub(crate) const GLOBAL_ROLE_PROJECT: &str = "global";

#[derive(Debug, Clone, PartialEq, Eq)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeProvenance {
    User,
    TransitionNotice,
    Relay,
}

impl WakeProvenance {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::TransitionNotice => "transition_notice",
            Self::Relay => "relay",
        }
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
        let mut wrapped_spawn = spawn.clone();
        wrapped_spawn.args = args;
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
