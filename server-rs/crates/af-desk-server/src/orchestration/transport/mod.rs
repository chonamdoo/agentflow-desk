pub mod claude;
pub mod codex;

/// Environment variable disabling the Class B `afdesk_pm` provider transports (pass-through mode).
pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";

/// Unship condition under which the whole `orchestration/transport/` directory can be deleted in a single commit.
pub const UNSHIP_TRIGGER: &str = "Remove orchestration/transport/, its declaration in orchestration/mod.rs, and the single call sites in providers/claude.rs and providers/codex.rs when the Claude and Codex CLIs converge on a standard local MCP session transport that exposes project-scoped orchestration tools to role sessions.";

/// Returns whether the `afdesk_pm` provider transports attach anything (`false` under `AFDESK_B_OFF=1`).
pub fn pm_transport_attached() -> bool {
    !std::env::var(CLASS_B_OFF_ENV).is_ok_and(|raw| raw.trim() == "1")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unship_trigger_names_the_deletion_surface() {
        assert!(UNSHIP_TRIGGER.contains("orchestration/transport/"));
        assert!(UNSHIP_TRIGGER.contains("providers/claude.rs"));
        assert!(UNSHIP_TRIGGER.contains("providers/codex.rs"));
    }
}
