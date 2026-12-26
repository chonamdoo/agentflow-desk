use std::fs;
use std::path::Path;

pub const AGY_PM_SANDBOX_OPT_IN_ENV: &str = "AFDESK_AGY_PM_SANDBOX";

pub const MACOS_SANDBOX_EXEC_BIN: &str = "/usr/bin/sandbox-exec";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgyPmSandboxUnsupportedReason {
    OptInDisabled,
    ClassBDisabled,
    UnsupportedPlatform,
    SandboxExecMissing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgyPmSandboxSupport {
    Supported,
    Unsupported(AgyPmSandboxUnsupportedReason),
}

impl AgyPmSandboxSupport {
    pub const fn is_supported(self) -> bool {
        matches!(self, Self::Supported)
    }

    pub const fn unsupported_reason(self) -> Option<AgyPmSandboxUnsupportedReason> {
        match self {
            Self::Supported => None,
            Self::Unsupported(reason) => Some(reason),
        }
    }

    pub const fn diagnostic_message(self) -> &'static str {
        match self {
            Self::Supported => "Antigravity PM OS sandbox is supported on this host.",
            Self::Unsupported(AgyPmSandboxUnsupportedReason::OptInDisabled) => {
                "Antigravity PM OS sandbox requires providers.agyReadOnlySandbox or AFDESK_AGY_PM_SANDBOX=1."
            }
            Self::Unsupported(AgyPmSandboxUnsupportedReason::ClassBDisabled) => {
                "Antigravity PM OS sandbox is disabled because Class B workarounds are turned off (AFDESK_B_OFF=1 or AF_B_OFF=1)."
            }
            Self::Unsupported(AgyPmSandboxUnsupportedReason::UnsupportedPlatform) => {
                "Antigravity PM OS sandbox requires macOS Seatbelt (/usr/bin/sandbox-exec) and is not supported on this platform."
            }
            Self::Unsupported(AgyPmSandboxUnsupportedReason::SandboxExecMissing) => {
                "Antigravity PM OS sandbox requires an executable /usr/bin/sandbox-exec binary on this host."
            }
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
fn is_workaround_disabled_values(afdesk_b_off: Option<&str>, af_b_off: Option<&str>) -> bool {
    crate::mcp_schema_compat::is_class_b_off_value(afdesk_b_off)
        || crate::mcp_schema_compat::is_class_b_off_value(af_b_off)
}

pub fn is_agy_pm_sandbox_opted_in_value(raw: Option<&str>) -> bool {
    raw.is_some_and(|val| val.trim() == "1")
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn probe_host(
    is_macos: bool,
    sandbox_exec_path: &Path,
    class_b_disabled: bool,
) -> AgyPmSandboxSupport {
    if class_b_disabled {
        return AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::ClassBDisabled);
    }
    if !is_macos {
        return AgyPmSandboxSupport::Unsupported(
            AgyPmSandboxUnsupportedReason::UnsupportedPlatform,
        );
    }
    if !is_executable_file(sandbox_exec_path) {
        return AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::SandboxExecMissing);
    }
    AgyPmSandboxSupport::Supported
}

#[cfg(any(test, feature = "test-support"))]
pub fn probe_agy_pm_sandbox_support_with(
    is_macos: bool,
    sandbox_exec_path: &Path,
    afdesk_b_off: Option<&str>,
    af_b_off: Option<&str>,
) -> AgyPmSandboxSupport {
    probe_host(
        is_macos,
        sandbox_exec_path,
        is_workaround_disabled_values(afdesk_b_off, af_b_off),
    )
}

pub fn probe_agy_pm_sandbox_support() -> AgyPmSandboxSupport {
    probe_host(
        cfg!(target_os = "macos"),
        Path::new(MACOS_SANDBOX_EXEC_BIN),
        crate::mcp_schema_compat::is_class_b_disabled(),
    )
}

pub fn agy_pm_sandbox_effective_support_with(
    opt_in_env: Option<&str>,
    host_support: AgyPmSandboxSupport,
) -> AgyPmSandboxSupport {
    if !is_agy_pm_sandbox_opted_in_value(opt_in_env) {
        return AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::OptInDisabled);
    }
    host_support
}

#[cfg(any(test, feature = "test-support"))]
pub fn agy_pm_sandbox_effective_support() -> AgyPmSandboxSupport {
    agy_pm_sandbox_support_for_desk(None)
}

pub fn agy_pm_sandbox_support_for_desk(data_dir: Option<&Path>) -> AgyPmSandboxSupport {
    let settings = data_dir.map(af_desk_db::read_settings_json);
    agy_pm_sandbox_support_for_settings(settings.as_ref())
}

pub(crate) fn agy_pm_sandbox_support_for_settings(
    settings: Option<&serde_json::Value>,
) -> AgyPmSandboxSupport {
    let opted_in = settings
        .and_then(|s| s.pointer("/providers/agyReadOnlySandbox"))
        .and_then(serde_json::Value::as_bool);
    agy_pm_sandbox_support_for_opt_in(opted_in)
}

pub(crate) fn agy_pm_sandbox_support_for_opt_in_with(
    opted_in: Option<bool>,
    env_raw: Option<&str>,
) -> AgyPmSandboxSupport {
    match opted_in {
        Some(false) => {
            AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::OptInDisabled)
        }
        Some(true) => probe_agy_pm_sandbox_support(),
        None => agy_pm_sandbox_effective_support_with(env_raw, probe_agy_pm_sandbox_support()),
    }
}

pub fn agy_pm_sandbox_support_for_opt_in(opted_in: Option<bool>) -> AgyPmSandboxSupport {
    let env_raw = std::env::var(AGY_PM_SANDBOX_OPT_IN_ENV).ok();
    agy_pm_sandbox_support_for_opt_in_with(opted_in, env_raw.as_deref())
}
