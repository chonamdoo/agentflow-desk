pub mod claude;
pub mod codex;

/// Unship condition under which the whole `orchestration/transport/` directory can be deleted in a single commit.
pub const UNSHIP_TRIGGER: &str = "Remove orchestration/transport/, its declaration in orchestration/mod.rs, and the single call sites in providers/claude.rs and providers/codex.rs when the Claude and Codex CLIs converge on a standard local MCP session transport that exposes project-scoped orchestration tools to role sessions.";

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
