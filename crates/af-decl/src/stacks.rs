//! Stack declarations (R15 K-P2 §2.3, V29): `team.yaml.stacks[]` (or the
//! sugar `profile: <id>` = `[{id: default, profile: <id>, root: .}]`),
//! `.agent-flow/stacks.local.yaml` (D-P4) and their merge.
//!
//! A stack is `(id, profile, root, provision_root, depends_on, gates_always)`;
//! `provision_root` defaults to `root` (no upward search), `depends_on` to
//! `[]`, `gates_always` to `false`. `root`·`provision_root` are normalized
//! checkout-relative paths. Set rules: unique ids, unique `(profile, root)`,
//! `depends_on` names existing ids without a cycle; the profile must exist
//! and no path component may be a symlink (checked by the caller's lookup,
//! which sees the checkout).

use serde_json::{Value as J, json};

use crate::canonical_digest;
use crate::schema::{Cx, R, boolean, index, join, name, obj, rel_path, seq};
use crate::yaml::Node;

pub const STACK_KEYS: &[&str] = &[
    "id",
    "profile",
    "root",
    "provision_root",
    "depends_on",
    "gates_always",
];

#[derive(Debug, Clone, PartialEq)]
pub struct Stack {
    pub id: String,
    pub profile: String,
    pub root: String,
    pub provision_root: String,
    pub depends_on: Vec<String>,
    pub gates_always: bool,
    /// The declaring node (a mapping, or the `profile:` scalar of the sugar).
    pub node: Node,
    pub path: String,
    pub sugar: bool,
}

impl Stack {
    /// The node and key path of one field, for diagnostics.
    pub fn field(&self, key: &str) -> (&Node, String) {
        if self.sugar {
            return (&self.node, "profile".to_owned());
        }
        (
            self.node.get(key).unwrap_or(&self.node),
            join(&self.path, key),
        )
    }

    /// The declaration projection (design §5 `effective_digest` inputs).
    pub fn to_json(&self) -> J {
        json!({
            "id": self.id,
            "profile": self.profile,
            "root": self.root,
            "provision_root": self.provision_root,
            "depends_on": self.depends_on,
            "gates_always": self.gates_always,
        })
    }
}

/// The sugar `profile: <id>`.
pub fn sugar(cx: &Cx, node: &Node) -> R<Stack> {
    let profile = name(cx, node, "profile")?;
    Ok(Stack {
        id: "default".to_owned(),
        profile: profile.to_owned(),
        root: ".".to_owned(),
        provision_root: ".".to_owned(),
        depends_on: Vec::new(),
        gates_always: false,
        node: node.clone(),
        path: "profile".to_owned(),
        sugar: true,
    })
}

/// One stack mapping.
pub fn stack(cx: &Cx, node: &Node, path: &str) -> R<Stack> {
    let o = obj(cx, node, path, STACK_KEYS)?;
    let id = name(cx, o.req(cx, "id")?, &o.at("id"))?;
    let profile = name(cx, o.req(cx, "profile")?, &o.at("profile"))?;
    let root = rel_path(cx, o.req(cx, "root")?, &o.at("root"))?;
    let provision_root = match o.get("provision_root") {
        Some(n) => rel_path(cx, n, &o.at("provision_root"))?,
        None => root,
    };
    let mut depends_on: Vec<String> = Vec::new();
    if let Some(n) = o.get("depends_on") {
        let p = o.at("depends_on");
        for (i, item) in seq(cx, n, &p)?.iter().enumerate() {
            let dep = name(cx, item, &index(&p, i))?;
            if depends_on.iter().any(|d| d == dep) {
                return Err(cx.err(item, &p, format_args!("duplicate stack id '{dep}'")));
            }
            depends_on.push(dep.to_owned());
        }
    }
    let gates_always = match o.get("gates_always") {
        Some(n) => boolean(cx, n, &o.at("gates_always"))?,
        None => false,
    };
    Ok(Stack {
        id: id.to_owned(),
        profile: profile.to_owned(),
        root: root.to_owned(),
        provision_root: provision_root.to_owned(),
        depends_on,
        gates_always,
        node: node.clone(),
        path: path.to_owned(),
        sugar: false,
    })
}

/// A `stacks:` list (ids unique within it).
pub fn stack_list(cx: &Cx, node: &Node, path: &str) -> R<Vec<Stack>> {
    let items = seq(cx, node, path)?;
    if items.is_empty() {
        return Err(cx.err(node, path, "must not be empty"));
    }
    let mut out: Vec<Stack> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let s = stack(cx, item, &index(path, i))?;
        if out.iter().any(|o| o.id == s.id) {
            let (n, p) = s.field("id");
            return Err(cx.err(n, &p, format_args!("duplicate stack id '{}'", s.id)));
        }
        out.push(s);
    }
    Ok(out)
}

/// `.agent-flow/stacks.local.yaml`.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalStacks {
    pub stacks: Vec<Stack>,
    /// Ids to remove, with their nodes.
    pub remove: Vec<(String, Node)>,
    pub node: Node,
}

impl LocalStacks {
    pub fn to_json(&self) -> J {
        json!({
            "stacks": self.stacks.iter().map(Stack::to_json).collect::<Vec<_>>(),
            "remove": self.remove.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>(),
        })
    }
}

pub fn local(cx: &Cx, node: &Node) -> R<LocalStacks> {
    let o = obj(cx, node, "", &["schema", "stacks", "remove"])?;
    if o.get("schema").is_some() {
        crate::schema::schema_one(cx, &o)?;
    }
    let stacks = match o.get("stacks") {
        Some(n) => stack_list(cx, n, "stacks")?,
        None => Vec::new(),
    };
    let mut remove: Vec<(String, Node)> = Vec::new();
    if let Some(n) = o.get("remove") {
        for (i, item) in seq(cx, n, "remove")?.iter().enumerate() {
            let id = name(cx, item, &index("remove", i))?;
            if remove.iter().any(|(r, _)| r == id) {
                return Err(cx.err(item, "remove", format_args!("duplicate stack id '{id}'")));
            }
            if stacks.iter().any(|s| s.id == id) {
                return Err(cx.err(
                    item,
                    "remove",
                    format_args!("stack id '{id}' is also declared in stacks"),
                ));
            }
            remove.push((id.to_owned(), item.clone()));
        }
    }
    Ok(LocalStacks {
        stacks,
        remove,
        node: node.clone(),
    })
}

/// Merge by stack id (D-P4): same id replaces in place, a new id is
/// appended, `remove` drops an existing id (an unknown id is an error).
pub fn merge(cx: &Cx, base: &[Stack], local: &LocalStacks) -> R<Vec<Stack>> {
    let mut out: Vec<Stack> = base.to_vec();
    for s in &local.stacks {
        match out.iter_mut().find(|o| o.id == s.id) {
            Some(slot) => *slot = s.clone(),
            None => out.push(s.clone()),
        }
    }
    for (id, node) in &local.remove {
        let before = out.len();
        out.retain(|s| &s.id != id);
        if out.len() == before {
            return Err(cx.err(node, "remove", format_args!("unknown stack id '{id}'")));
        }
    }
    Ok(out)
}

fn cycle(stacks: &[Stack]) -> Option<Vec<String>> {
    fn visit(
        stacks: &[Stack],
        id: &str,
        trail: &mut Vec<String>,
        done: &mut Vec<String>,
    ) -> Option<Vec<String>> {
        if let Some(at) = trail.iter().position(|t| t == id) {
            let mut found = trail[at..].to_vec();
            found.push(id.to_owned());
            return Some(found);
        }
        if done.iter().any(|d| d == id) {
            return None;
        }
        trail.push(id.to_owned());
        if let Some(s) = stacks.iter().find(|s| s.id == id) {
            for dep in &s.depends_on {
                if let Some(found) = visit(stacks, dep, trail, done) {
                    return Some(found);
                }
            }
        }
        trail.pop();
        done.push(id.to_owned());
        None
    }
    let mut done = Vec::new();
    for s in stacks {
        if let Some(found) = visit(stacks, &s.id, &mut Vec::new(), &mut done) {
            return Some(found);
        }
    }
    None
}

/// Rules over the final stack set; `lookup` checks one stack against the
/// checkout (profile exists, no symlink path component).
pub fn check_set(cx: &Cx, stacks: &[Stack], lookup: &mut dyn FnMut(&Stack) -> R<()>) -> R<()> {
    for (i, s) in stacks.iter().enumerate() {
        if let Some(first) = stacks[..i]
            .iter()
            .find(|o| o.profile == s.profile && o.root == s.root)
        {
            return Err(cx.err(
                &s.node,
                &s.path,
                format_args!(
                    "duplicate (profile, root) ('{}', '{}') — first at {}",
                    s.profile, s.root, first.path
                ),
            ));
        }
        for dep in &s.depends_on {
            if !stacks.iter().any(|o| &o.id == dep) {
                let (n, p) = s.field("depends_on");
                return Err(cx.err(n, &p, format_args!("unknown stack id '{dep}'")));
            }
        }
    }
    if let Some(found) = cycle(stacks) {
        let first = stacks
            .iter()
            .find(|s| s.id == found[0])
            .expect("cycle members are declared");
        return Err(cx.err(
            &first.node,
            "stacks",
            format_args!("depends_on cycle {}", found.join(" -> ")),
        ));
    }
    for s in stacks {
        lookup(s)?;
    }
    Ok(())
}

/// Path components of `path` (normalized relative) from the shortest prefix.
pub fn prefixes(path: &str) -> Vec<&str> {
    if path == "." {
        return Vec::new();
    }
    path.match_indices('/')
        .map(|(i, _)| &path[..i])
        .chain(std::iter::once(path))
        .collect()
}

/// `stacks_declaration_digest` (design §5): the canonical digest of the
/// declaration inputs — team stacks (sugar expanded) with the overrides it
/// allows, the personal file and the staging entries.
pub fn declaration_digest(
    team: Option<(&[Stack], &[String])>,
    local: Option<&LocalStacks>,
    staging: &[J],
) -> String {
    let team = team.map(|(stacks, allow)| {
        json!({
            "stacks": stacks.iter().map(Stack::to_json).collect::<Vec<_>>(),
            "allow_override": allow,
        })
    });
    canonical_digest(&json!({
        "team": team,
        "local": local.map(LocalStacks::to_json),
        "staging": staging,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::yaml::load;

    fn stacks(text: &str) -> (Cx, Vec<Stack>) {
        let mut cx = Cx::new();
        let src = cx.add("t.yaml");
        let node = load(text.as_bytes(), "t.yaml", src).unwrap();
        let list = stack_list(&cx, &node, "stacks").unwrap();
        (cx, list)
    }

    #[test]
    fn cycles_are_reported_in_declaration_order() {
        let (cx, s) = stacks(
            "- {id: a, profile: p, root: x, depends_on: [b]}\n- {id: b, profile: p, root: y, depends_on: [a]}\n",
        );
        let err = check_set(&cx, &s, &mut |_| Ok(())).unwrap_err();
        assert_eq!(
            err.to_string(),
            "t.yaml:1: stacks: depends_on cycle a -> b -> a"
        );
        let (cx, s) = stacks("- {id: a, profile: p, root: x, depends_on: [a]}\n");
        assert!(
            check_set(&cx, &s, &mut |_| Ok(()))
                .unwrap_err()
                .to_string()
                .ends_with("a -> a")
        );
    }

    #[test]
    fn prefixes_walk_every_component() {
        assert_eq!(prefixes("a/b/c"), vec!["a", "a/b", "a/b/c"]);
        assert!(prefixes(".").is_empty());
    }
}
