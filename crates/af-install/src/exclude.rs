//! `<common>/info/exclude` management (design §16, skill-sources r1 D-S2,
//! #22·#270·#20).
//!
//! The installer owns one block of root-anchored patterns: the six
//! `.agent-flow/` patterns (everything ignored except the files a team
//! tracks) and the host files it creates. User lines are kept byte for
//! byte; a pattern the user already carries outside the block is not
//! added again; the tracked `.gitignore` is never written.

pub const BEGIN: &str = "# >>> agent-flow (managed by `af install`; edit outside this block)";
pub const END: &str = "# <<< agent-flow";

/// The six `.agent-flow/` patterns (skill-sources r1 D-S2).
pub const AGENT_FLOW_PATTERNS: [&str; 6] = [
    "/.agent-flow/*",
    "!/.agent-flow/team.yaml",
    "!/.agent-flow/spec.md",
    "!/.agent-flow/compositions/",
    "!/.agent-flow/node-types/",
    "!/.agent-flow/project-skills/",
];

/// Rewrite `existing` (the exclude file text) with the managed block;
/// `host_patterns` are the host files this install created.
pub fn rewrite(existing: &str, host_patterns: &[&str]) -> String {
    let mut user: Vec<&str> = Vec::new();
    let mut inside = false;
    for line in existing.lines() {
        if line == BEGIN {
            inside = true;
        } else if line == END {
            inside = false;
        } else if !inside {
            user.push(line);
        }
    }
    while user.last().is_some_and(|l| l.is_empty()) {
        user.pop();
    }
    let carried = |pattern: &str| user.iter().any(|l| l.trim() == pattern);
    let mut out = String::new();
    for line in &user {
        out.push_str(line);
        out.push('\n');
    }
    if !user.is_empty() {
        out.push('\n');
    }
    out.push_str(BEGIN);
    out.push('\n');
    for pattern in AGENT_FLOW_PATTERNS.iter().chain(host_patterns) {
        if !carried(pattern) {
            out.push_str(pattern);
            out.push('\n');
        }
    }
    out.push_str(END);
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrite_is_idempotent_keeps_user_lines_and_skips_carried_patterns() {
        let start = "# user\n*.tmp\n/.claude/settings.local.json\n";
        let once = rewrite(
            start,
            &["/.claude/settings.local.json", "/.claude/skills/agent-flow"],
        );
        let twice = rewrite(
            &once,
            &["/.claude/settings.local.json", "/.claude/skills/agent-flow"],
        );
        assert_eq!(once, twice);
        assert!(once.starts_with(start));
        assert_eq!(once.matches("/.claude/settings.local.json").count(), 1);
        assert!(
            once.lines()
                .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.contains("tmp"))
                .all(|l| l.starts_with('/') || l.starts_with("!/"))
        );
    }
}
