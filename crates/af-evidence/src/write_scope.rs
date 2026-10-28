//! `evidence.integrity.flags.write_scope_violation{paths[]}` (design §9 R11
//! D-R7): the changed paths of the same diff as `evidence.tree` that lie
//! outside the plan task's `write_scope[]`. `.agent-flow/spec.md` is
//! implicitly in scope (D-R14). Stage 1 records it only
//! (`enforcement: none`, `policy.integrity.write_scope_violation: warn`).

use crate::glob;

/// The spec artifact every `write_scope` implicitly contains.
pub const IMPLICIT: &str = ".agent-flow/spec.md";

/// Paths of `changed` outside `scope`, in their given order.
pub fn violations(changed: &[String], scope: &[String]) -> Vec<String> {
    changed
        .iter()
        .filter(|p| p.as_str() != IMPLICIT && !glob::any(scope, p))
        .cloned()
        .collect()
}

/// Whether a scope declares everything (`**`): a validator banner, not a refusal.
pub fn is_wildcard(scope: &[String]) -> bool {
    scope.iter().any(|p| p == "**" || p == "**/*")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn paths_outside_the_scope_are_violations() {
        let changed = v(&["src/a.rs", "docs/x.md", ".agent-flow/spec.md", "README.md"]);
        assert_eq!(
            violations(&changed, &v(&["src/**", "docs/"])),
            v(&["README.md"])
        );
        assert!(violations(&changed, &v(&["**"])).is_empty());
        assert!(is_wildcard(&v(&["**"])));
        assert!(!is_wildcard(&v(&["src/**"])));
    }
}
