//! Skill declarations (R14 §2.2, V28): `team.yaml` `skill_sources[]`·
//! `skills[]`·`attach{}` and the personal `.agent-flow/skills.local.yaml`
//! (`skills[]{name, source: path, path}`·`attach{}`·`detach{}`).
//!
//! Names follow `[a-z0-9-]{1,64}`; paths are normalized relative paths (no
//! absolute path is shared through a declaration file). `attach`/`detach`
//! keys are `<composition>@<version>`, then node paths, then name lists (the
//! order is the injection order). Whether a name resolves to exactly one
//! registered skill and whether a node path exists in the expanded graph are
//! `start`'s checks (V22·V25), not this file's.

use serde_json::{Value as J, json};

use crate::schema::{
    Cx, R, boolean, hex, index, is_name, join, mapping, name, obj, one_of, rel_path, seq, text,
};
use crate::yaml::Node;

pub fn is_composition_key(s: &str) -> bool {
    s.split_once('@').is_some_and(|(id, ver)| {
        is_name(id)
            && !ver.is_empty()
            && !ver.starts_with('0')
            && ver.bytes().all(|b| b.is_ascii_digit())
    })
}

/// A node path in an expanded graph: `[a-z0-9_.-]+` segments joined by `/`.
pub fn is_node_path(s: &str) -> bool {
    !s.is_empty()
        && s.split('/').all(|seg| {
            !seg.is_empty()
                && seg.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.' | b'-')
                })
        })
}

/// An attach/detach target: a node path, or `<node path>:<angle>` (R14
/// §2.3 V26 — that the node is a review node and the angle is pinned is
/// `start`'s check).
pub fn is_attach_target(s: &str) -> bool {
    match s.split_once(':') {
        None => is_node_path(s),
        Some((path, angle)) => is_node_path(path) && is_name(angle),
    }
}

/// A name list (unique, in order).
fn names(cx: &Cx, node: &Node, path: &str) -> R<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for (i, item) in seq(cx, node, path)?.iter().enumerate() {
        let n = name(cx, item, &index(path, i))?;
        if out.iter().any(|o| o == n) {
            return Err(cx.err(item, path, format_args!("duplicate skill name '{n}'")));
        }
        out.push(n.to_owned());
    }
    Ok(out)
}

/// `attach{}` / `detach{}`: `{<comp>@<ver>: {<node path>: [names]}}`.
pub fn overlay(cx: &Cx, node: &Node, path: &str) -> R<J> {
    let mut out = serde_json::Map::new();
    for comp in mapping(cx, node, path)? {
        if !is_composition_key(&comp.key) {
            return Err(cx.err_at(
                node.src,
                comp.line,
                path,
                format_args!("'{}' must be <composition>@<version>", comp.key),
            ));
        }
        let cpath = join(path, &comp.key);
        let mut nodes = serde_json::Map::new();
        for entry in mapping(cx, &comp.value, &cpath)? {
            if !is_attach_target(&entry.key) {
                return Err(cx.err_at(
                    comp.value.src,
                    entry.line,
                    &cpath,
                    format_args!("'{}' is not a node path", entry.key),
                ));
            }
            let list = names(cx, &entry.value, &join(&cpath, &entry.key))?;
            nodes.insert(entry.key.clone(), json!(list));
        }
        out.insert(comp.key.clone(), J::Object(nodes));
    }
    Ok(J::Object(out))
}

/// `team.yaml` `skill_sources[]` (1b sources; declared and checked now).
fn skill_sources(cx: &Cx, node: &Node) -> R<Vec<String>> {
    let mut ids: Vec<String> = Vec::new();
    for (i, item) in seq(cx, node, "skill_sources")?.iter().enumerate() {
        let p = index("skill_sources", i);
        let o = obj(cx, item, &p, &["id", "kind", "url", "ref", "sha256"])?;
        let id_node = o.req(cx, "id")?;
        let id = name(cx, id_node, &o.at("id"))?;
        if ids.iter().any(|x| x == id) || matches!(id, "kit" | "repo") {
            return Err(cx.err(
                id_node,
                &o.at("id"),
                format_args!("duplicate or reserved source id '{id}'"),
            ));
        }
        let kind = one_of(
            cx,
            o.req(cx, "kind")?,
            &o.at("kind"),
            &["git", "tarball", "path"],
        )?;
        text(cx, o.req(cx, "url")?, &o.at("url"))?;
        match (kind, o.get("ref"), o.get("sha256")) {
            (_, Some(r), Some(_)) => {
                return Err(cx.err(r, &o.at("ref"), "not allowed together with sha256"));
            }
            ("git", None, _) => return Err(cx.err(item, &p, "missing required key 'ref'")),
            ("tarball", _, None) => return Err(cx.err(item, &p, "missing required key 'sha256'")),
            (_, Some(r), None) => {
                text(cx, r, &o.at("ref"))?;
            }
            (_, None, Some(s)) => {
                hex(cx, s, &o.at("sha256"), 64)?;
            }
            (_, None, None) => {}
        }
        ids.push(id.to_owned());
    }
    Ok(ids)
}

fn not_allowed(cx: &Cx, o: &crate::schema::Obj<'_>, keys: &[&str], why: &str) -> R<()> {
    for key in keys {
        if let Some(n) = o.get(key) {
            return Err(cx.err(n, &o.at(key), why));
        }
    }
    Ok(())
}

/// `team.yaml` `skills[]`, checked against the declared source ids.
fn team_skill_list(cx: &Cx, node: &Node, sources: &[String]) -> R<J> {
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for (i, item) in seq(cx, node, "skills")?.iter().enumerate() {
        let p = index("skills", i);
        let o = obj(
            cx,
            item,
            &p,
            &[
                "name",
                "source",
                "path",
                "commit",
                "digest",
                "lock",
                "shadowable",
            ],
        )?;
        let name_node = o.req(cx, "name")?;
        let n = name(cx, name_node, &o.at("name"))?;
        if seen.iter().any(|s| s == n) {
            return Err(cx.err(
                name_node,
                &o.at("name"),
                format_args!("duplicate skill name '{n}'"),
            ));
        }
        seen.push(n.to_owned());
        let source_node = o.req(cx, "source")?;
        let source = text(cx, source_node, &o.at("source"))?;
        match source {
            "kit" => not_allowed(
                cx,
                &o,
                &["path", "commit", "digest"],
                "not allowed for source kit",
            )?,
            "repo" => {
                not_allowed(cx, &o, &["commit", "digest"], "not allowed for source repo")?;
                rel_path(cx, o.req(cx, "path")?, &o.at("path"))?;
            }
            other if sources.iter().any(|s| s == other) => {
                rel_path(cx, o.req(cx, "path")?, &o.at("path"))?;
                hex(cx, o.req(cx, "commit")?, &o.at("commit"), 40)?;
                hex(cx, o.req(cx, "digest")?, &o.at("digest"), 64)?;
            }
            other => {
                return Err(cx.err(
                    source_node,
                    &o.at("source"),
                    format_args!("'{other}' is not kit, repo or a declared skill_sources id"),
                ));
            }
        }
        for key in ["lock", "shadowable"] {
            if let Some(v) = o.get(key) {
                boolean(cx, v, &o.at(key))?;
            }
        }
        out.push(item.to_json());
    }
    Ok(J::Array(out))
}

/// The skill part of a checked `team.yaml` object.
pub fn team(cx: &Cx, team: &crate::schema::Obj<'_>) -> R<J> {
    let sources = match team.get("skill_sources") {
        Some(n) => skill_sources(cx, n)?,
        None => Vec::new(),
    };
    let skills = match team.get("skills") {
        Some(n) => team_skill_list(cx, n, &sources)?,
        None => J::Array(Vec::new()),
    };
    let attach = match team.get("attach") {
        Some(n) => overlay(cx, n, "attach")?,
        None => J::Object(serde_json::Map::new()),
    };
    Ok(json!({
        "skill_sources": team.get("skill_sources").map(Node::to_json),
        "skills": skills,
        "attach": attach,
    }))
}

/// `.agent-flow/skills.local.yaml`.
pub fn local(cx: &Cx, node: &Node) -> R<J> {
    let o = obj(cx, node, "", &["schema", "skills", "attach", "detach"])?;
    if o.get("schema").is_some() {
        crate::schema::schema_one(cx, &o)?;
    }
    let mut skills = Vec::new();
    if let Some(list) = o.get("skills") {
        let mut seen: Vec<String> = Vec::new();
        for (i, item) in seq(cx, list, "skills")?.iter().enumerate() {
            let p = index("skills", i);
            let s = obj(cx, item, &p, &["name", "source", "path"])?;
            let name_node = s.req(cx, "name")?;
            let n = name(cx, name_node, &s.at("name"))?;
            if seen.iter().any(|x| x == n) {
                return Err(cx.err(
                    name_node,
                    &s.at("name"),
                    format_args!("duplicate skill name '{n}'"),
                ));
            }
            seen.push(n.to_owned());
            one_of(cx, s.req(cx, "source")?, &s.at("source"), &["path"])?;
            rel_path(cx, s.req(cx, "path")?, &s.at("path"))?;
            skills.push(item.to_json());
        }
    }
    let attach = match o.get("attach") {
        Some(n) => overlay(cx, n, "attach")?,
        None => J::Object(serde_json::Map::new()),
    };
    let detach = match o.get("detach") {
        Some(n) => overlay(cx, n, "detach")?,
        None => J::Object(serde_json::Map::new()),
    };
    Ok(json!({"skills": skills, "attach": attach, "detach": detach}))
}

/// The keys of a skill `manifest.yaml` (R14 §2.8). 1a reads `inject[]` and
/// `requires_skills[]`; the other keys are checked for presence only (their
/// stages own their meaning).
const MANIFEST_KEYS: &[&str] = &[
    "name",
    "version",
    "attach",
    "inject",
    "requires_skills",
    "also_review",
    "requires",
    "produces",
    "cost_hint",
    "host_delivery",
    "hosts",
    "routing",
    "skip_when",
];

/// A skill's `manifest.yaml` (strict: unknown keys are errors, V28):
/// `{requires_skills: [names], inject: [rel paths] | null}`.
pub fn manifest(cx: &Cx, node: &Node) -> R<J> {
    let o = obj(cx, node, "", MANIFEST_KEYS)?;
    let requires = match o.get("requires_skills") {
        Some(n) => names(cx, n, "requires_skills")?,
        None => Vec::new(),
    };
    let inject = match o.get("inject") {
        Some(n) => {
            let mut out = Vec::new();
            for (i, item) in seq(cx, n, "inject")?.iter().enumerate() {
                out.push(rel_path(cx, item, &index("inject", i))?.to_owned());
            }
            J::from(out)
        }
        None => J::Null,
    };
    if let Some(n) = o.get("name") {
        name(cx, n, "name")?;
    }
    if let Some(n) = o.get("host_delivery") {
        one_of(cx, n, "host_delivery", &["explicit", "implicit", "none"])?;
    }
    Ok(json!({"requires_skills": requires, "inject": inject}))
}

/// The skills declaration digest (R14 `declaration_digests`; the staging CAS
/// input of `af skill attach|detach|add`).
pub fn declaration_digest(team: Option<&J>, local: Option<&J>, staging: &[J]) -> String {
    crate::canonical_digest(&json!({"team": team, "local": local, "staging": staging}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composition_keys_and_node_paths() {
        assert!(is_composition_key("core-stage1@1"));
        assert!(!is_composition_key("core-stage1"));
        assert!(!is_composition_key("core-stage1@01"));
        assert!(is_node_path("fan_out.each/task-core/work"));
        assert!(!is_node_path("work/"));
        assert!(!is_node_path("Work"));
        assert!(is_attach_target("review:correctness"));
        assert!(!is_attach_target("review:"));
        assert!(!is_attach_target("review:a:b"));
    }
}
