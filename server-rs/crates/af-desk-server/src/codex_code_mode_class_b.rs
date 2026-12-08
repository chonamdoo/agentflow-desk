#![forbid(unsafe_code)]

use crate::providers::CodexCodeModeExperiment;

/// Exact upstream removal trigger and 1-commit Unship sites for this Class B module (ADR-0002, ADR-0016 §2.4).
pub const UNSHIP_TRIGGER: &str = "Remove codex_code_mode_class_b.rs, its export in lib.rs, its single call site in providers/codex.rs, and mod codex_code_mode_class_b_tests in tests/mcp_codemode_contract_e2e.rs when `codex features list` promotes `code_mode` to stable=true, removes the `code_mode`/`code_mode_only` flags, or live benchmarks confirm negative ROI versus composite tools.";

/// Primary environment variable disabling all Class B harness flags with 0-arg pass-through.
pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";

/// Legacy alias environment variable disabling all Class B harness flags with 0-arg pass-through.
pub const LEGACY_CLASS_B_OFF_ENV: &str = "AF_B_OFF";

/// Opt-in environment variable selecting experimental Codex Code Mode (`code_mode` | `code_mode_only`).
pub const CODEX_CODE_MODE_ENV: &str = "AFDESK_CODEX_CODE_MODE";

/// Top-level `codex` CLI flag keeping `codex-code-mode-host` inside the local cgroup leaf (`P1a/P1b`).
pub const CODEX_NO_DAEMON_ARG: &str = "--no-daemon";

/// Resolved Class B CLI arguments to inject for a Codex turn.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CodexCodeModeArgs {
    pub pre_exec_args: Vec<String>,
    pub exec_args: Vec<String>,
}

impl CodexCodeModeArgs {
    /// Returns `true` when zero CLI flags are injected.
    pub fn is_empty(&self) -> bool {
        self.pre_exec_args.is_empty() && self.exec_args.is_empty()
    }
}

/// Returns `true` when either `AFDESK_B_OFF` or `AF_B_OFF` is explicitly set to `"1"`.
pub fn is_class_b_disabled_values(afdesk_b_off: Option<&str>, af_b_off: Option<&str>) -> bool {
    is_flag_enabled(afdesk_b_off) || is_flag_enabled(af_b_off)
}

/// Returns `true` when `AFDESK_B_OFF=1` or `AF_B_OFF=1` is set in the process environment.
pub fn is_class_b_disabled() -> bool {
    let afdesk = std::env::var(CLASS_B_OFF_ENV).ok();
    let legacy = std::env::var(LEGACY_CLASS_B_OFF_ENV).ok();
    is_class_b_disabled_values(afdesk.as_deref(), legacy.as_deref())
}

/// Parses `AFDESK_CODEX_CODE_MODE` (`code_mode` | `code_mode_only`), returning an error for invalid non-empty values.
pub fn parse_codex_code_mode_env_checked(
    raw: Option<&str>,
) -> Result<Option<CodexCodeModeExperiment>, String> {
    let Some(value) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if value.eq_ignore_ascii_case("code_mode") {
        Ok(Some(CodexCodeModeExperiment::CodeMode))
    } else if value.eq_ignore_ascii_case("code_mode_only") {
        Ok(Some(CodexCodeModeExperiment::CodeModeOnly))
    } else {
        Err(format!(
            "Invalid {CODEX_CODE_MODE_ENV} value '{value}'; expected 'code_mode' or 'code_mode_only' (failing closed to disabled)"
        ))
    }
}

/// Parses `AFDESK_CODEX_CODE_MODE` (`code_mode` | `code_mode_only`); defaults to `None`.
pub fn parse_codex_code_mode_env(raw: Option<&str>) -> Option<CodexCodeModeExperiment> {
    parse_codex_code_mode_env_checked(raw).ok().flatten()
}

/// Returns the `--no-daemon` guard flag when Codex Code Mode is enabled, keeping `codex-code-mode-host` in the local cgroup leaf.
pub fn no_daemon_guard_args(code_mode_enabled: bool) -> &'static [&'static str] {
    if code_mode_enabled {
        &[CODEX_NO_DAEMON_ARG]
    } else {
        &[]
    }
}

/// Resolves Class B Codex Code Mode arguments from explicit override and supplied environment values.
pub fn resolve_codex_code_mode_args_with_env(
    has_internal_mcp: bool,
    explicit_override: Option<CodexCodeModeExperiment>,
    afdesk_b_off: Option<&str>,
    af_b_off: Option<&str>,
    code_mode_env: Option<&str>,
) -> CodexCodeModeArgs {
    if is_class_b_disabled_values(afdesk_b_off, af_b_off) || !has_internal_mcp {
        return CodexCodeModeArgs::default();
    }
    let Some(mode) = explicit_override.or_else(|| parse_codex_code_mode_env(code_mode_env)) else {
        return CodexCodeModeArgs::default();
    };
    let feature = match mode {
        CodexCodeModeExperiment::CodeMode => "code_mode",
        CodexCodeModeExperiment::CodeModeOnly => "code_mode_only",
    };
    CodexCodeModeArgs {
        pre_exec_args: no_daemon_guard_args(true)
            .iter()
            .map(|arg| (*arg).to_string())
            .collect(),
        exec_args: vec!["--enable".to_string(), feature.to_string()],
    }
}

/// Applies resolved Class B Codex Code Mode flags into a `codex exec` argv vector using supplied environment values.
pub fn apply_codex_code_mode_args_with_env(
    args: &mut Vec<String>,
    has_internal_mcp: bool,
    explicit_override: Option<CodexCodeModeExperiment>,
    afdesk_b_off: Option<&str>,
    af_b_off: Option<&str>,
    code_mode_env: Option<&str>,
) {
    let resolved = resolve_codex_code_mode_args_with_env(
        has_internal_mcp,
        explicit_override,
        afdesk_b_off,
        af_b_off,
        code_mode_env,
    );
    if resolved.is_empty() {
        return;
    }

    if !resolved.pre_exec_args.is_empty() {
        let exec_idx = args.iter().position(|arg| arg == "exec").unwrap_or(0);
        let mut insert_at = exec_idx;
        for flag in resolved.pre_exec_args {
            if !args[..insert_at].iter().any(|existing| existing == &flag) {
                args.insert(insert_at, flag);
                insert_at += 1;
            }
        }
    }

    if !resolved.exec_args.is_empty() {
        if let Some(sep_idx) = args.iter().position(|arg| arg == "--") {
            let mut insert_at = sep_idx;
            for flag in resolved.exec_args {
                args.insert(insert_at, flag);
                insert_at += 1;
            }
        } else {
            args.extend(resolved.exec_args);
        }
    }
}

/// Applies Class B Codex Code Mode flags into a `codex exec` argv vector using the live process environment.
pub fn apply_codex_code_mode_args(
    args: &mut Vec<String>,
    has_internal_mcp: bool,
    explicit_override: Option<CodexCodeModeExperiment>,
) {
    if is_class_b_disabled() || !has_internal_mcp {
        return;
    }
    let code_mode_env = std::env::var(CODEX_CODE_MODE_ENV).ok();
    if explicit_override.is_none()
        && let Err(warn) = parse_codex_code_mode_env_checked(code_mode_env.as_deref())
    {
        eprintln!("af-desk-server: {warn}");
    }
    apply_codex_code_mode_args_with_env(
        args,
        has_internal_mcp,
        explicit_override,
        None,
        None,
        code_mode_env.as_deref(),
    );
}

fn is_flag_enabled(raw: Option<&str>) -> bool {
    raw.map(str::trim) == Some("1")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_b_off_env_guarantees_zero_args_for_primary_and_legacy_env() {
        let off_primary = resolve_codex_code_mode_args_with_env(
            true,
            Some(CodexCodeModeExperiment::CodeMode),
            Some("1"),
            None,
            Some("code_mode_only"),
        );
        assert!(off_primary.is_empty());

        let off_legacy = resolve_codex_code_mode_args_with_env(
            true,
            Some(CodexCodeModeExperiment::CodeModeOnly),
            None,
            Some(" 1 "),
            Some("code_mode"),
        );
        assert!(off_legacy.is_empty());

        let mut args = vec!["exec".to_string(), "--json".to_string(), "--".to_string()];
        let before = args.clone();
        apply_codex_code_mode_args_with_env(
            &mut args,
            true,
            Some(CodexCodeModeExperiment::CodeMode),
            Some("1"),
            None,
            Some("code_mode"),
        );
        assert_eq!(args, before);
    }

    #[test]
    fn disabled_by_default_and_never_injects_without_internal_mcp() {
        let default_off = resolve_codex_code_mode_args_with_env(true, None, None, None, None);
        assert!(default_off.is_empty());

        let no_mcp = resolve_codex_code_mode_args_with_env(
            false,
            Some(CodexCodeModeExperiment::CodeMode),
            None,
            None,
            Some("code_mode"),
        );
        assert!(no_mcp.is_empty());
    }

    #[test]
    fn injects_no_daemon_before_exec_and_enable_flag_before_separator() {
        let mut bot_args = vec![
            "--search".to_string(),
            "exec".to_string(),
            "--json".to_string(),
            "--".to_string(),
        ];
        apply_codex_code_mode_args_with_env(
            &mut bot_args,
            true,
            Some(CodexCodeModeExperiment::CodeMode),
            None,
            None,
            None,
        );
        assert_eq!(
            bot_args,
            vec![
                "--search",
                "--no-daemon",
                "exec",
                "--json",
                "--enable",
                "code_mode",
                "--",
            ]
        );

        let mut session_args = vec!["exec".to_string(), "--json".to_string()];
        apply_codex_code_mode_args_with_env(
            &mut session_args,
            true,
            None,
            None,
            None,
            Some("code_mode_only"),
        );
        assert_eq!(
            session_args,
            vec![
                "--no-daemon",
                "exec",
                "--json",
                "--enable",
                "code_mode_only",
            ]
        );
    }

    #[test]
    fn unship_trigger_and_guard_helper_are_explicit() {
        assert!(UNSHIP_TRIGGER.contains("codex features list"));
        assert!(UNSHIP_TRIGGER.contains("codex_code_mode_class_b.rs"));
        assert!(UNSHIP_TRIGGER.contains("providers/codex.rs"));
        assert!(UNSHIP_TRIGGER.contains("lib.rs"));
        assert_eq!(no_daemon_guard_args(true), &[CODEX_NO_DAEMON_ARG]);
        assert!(no_daemon_guard_args(false).is_empty());
        assert!(parse_codex_code_mode_env_checked(Some("bogus_mode")).is_err());
        assert_eq!(parse_codex_code_mode_env(Some("bogus_mode")), None);
        assert_eq!(parse_codex_code_mode_env_checked(Some("  ")), Ok(None));
    }
}
