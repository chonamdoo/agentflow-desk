//! The affected-stack rule (design §9, R15 K-P4): a pure function of the
//! pinned stacks and the controller-recorded `changed_paths`.

use alloc::string::String;
use alloc::vec::Vec;

use crate::record::{StackPin, VerifyStacks};

/// `p ⊆ root`: the path is the root itself or below it. Roots are compared
/// as written in the pin, without a trailing `/`.
fn under(path: &str, root: &str) -> bool {
    let root = root.trim_end_matches('/');
    path == root
        || path
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// The ids of the stacks whose gates run, in pinned order.
///
/// * `policy.verify.stacks: all` (the default) → every stack.
/// * `touched` = stacks with a non-`.` root containing a changed path, plus
///   `gates_always` stacks; then the reverse dependency closure (a stack
///   joins when it `depends_on` one already in the set) to a fixed point.
/// * Any unclassified path (under no non-`.` root), an empty `touched` set
///   or a truncated path list → every stack.
pub fn affected(
    stacks: &[StackPin],
    changed_paths: &[String],
    truncated: bool,
    policy: VerifyStacks,
) -> Vec<String> {
    let all = || stacks.iter().map(|s| s.id.clone()).collect::<Vec<_>>();
    if policy == VerifyStacks::All || truncated {
        return all();
    }
    let classified = |path: &String| stacks.iter().any(|s| s.root != "." && under(path, &s.root));
    if !changed_paths.iter().all(classified) {
        return all();
    }
    let mut chosen: Vec<bool> = stacks
        .iter()
        .map(|s| {
            s.gates_always || (s.root != "." && changed_paths.iter().any(|p| under(p, &s.root)))
        })
        .collect();
    if !chosen.iter().any(|c| *c) {
        return all();
    }
    loop {
        let mut grew = false;
        for (i, stack) in stacks.iter().enumerate() {
            if chosen[i] {
                continue;
            }
            let joins = stack.depends_on.iter().any(|dep| {
                stacks
                    .iter()
                    .zip(&chosen)
                    .any(|(other, picked)| *picked && &other.id == dep)
            });
            if joins {
                chosen[i] = true;
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    stacks
        .iter()
        .zip(chosen)
        .filter(|(_, picked)| *picked)
        .map(|(s, _)| s.id.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::StackSelectedBy;
    use alloc::string::ToString;
    use alloc::vec;

    fn stack(id: &str, root: &str, deps: &[&str], always: bool) -> StackPin {
        StackPin {
            id: id.into(),
            profile: "generic".into(),
            digest: "d".into(),
            root: root.into(),
            provision_root: root.into(),
            depends_on: deps.iter().map(|d| d.to_string()).collect(),
            gates_always: always,
            selected_by: StackSelectedBy::Explicit,
            overrides_team: false,
            ignored_overrides: vec![],
            signals: vec![],
            disagreement: None,
            local_override_digest: None,
        }
    }

    fn paths(items: &[&str]) -> Vec<String> {
        items.iter().map(|p| p.to_string()).collect()
    }

    #[test]
    fn closure_runs_to_a_fixed_point_regardless_of_pin_order() {
        let stacks = vec![
            stack("app", "app", &["web"], false),
            stack("web", "web", &["shared"], false),
            stack("shared", "libs/shared", &[], false),
        ];
        let got = affected(
            &stacks,
            &paths(&["libs/shared/a"]),
            false,
            VerifyStacks::Affected,
        );
        assert_eq!(got, paths(&["app", "web", "shared"]));
    }

    #[test]
    fn fallbacks_are_all() {
        let stacks = vec![stack("a", "a", &[], false), stack("b", "b", &[], false)];
        let all = paths(&["a", "b"]);
        assert_eq!(
            affected(&stacks, &paths(&["a/x"]), false, VerifyStacks::All),
            all
        );
        assert_eq!(
            affected(&stacks, &paths(&["a/x"]), true, VerifyStacks::Affected),
            all
        );
        assert_eq!(affected(&stacks, &[], false, VerifyStacks::Affected), all);
        assert_eq!(
            affected(&stacks, &paths(&["c"]), false, VerifyStacks::Affected),
            all
        );
        assert_eq!(
            affected(&stacks, &paths(&["ab/x"]), false, VerifyStacks::Affected),
            all
        );
        assert_eq!(
            affected(&stacks, &paths(&["b"]), false, VerifyStacks::Affected),
            paths(&["b"])
        );
    }
}
