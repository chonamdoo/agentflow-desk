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

/// Why `url` is not a git source URL (design §32.x `feat/1b-skill-sources`):
/// `https://` (no userinfo — a credential belongs to the credential helper,
/// never to a shared file), `ssh://`, `file:///<abs>`, or scp-like
/// `[user@]host:path`; never `git://`/`http://` (no TLS), a transport helper
/// (`<x>::`), a leading `-`, whitespace or control characters.
pub fn git_url_problem(url: &str) -> Option<&'static str> {
    if url.is_empty() || url.starts_with('-') {
        return Some("must not be empty or start with '-'");
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Some("must not contain whitespace or control characters");
    }
    if url.contains("::") {
        return Some("a git transport helper (`<x>::`) is not a source");
    }
    if let Some(rest) = url.strip_prefix("https://") {
        return authority_problem(rest);
    }
    if let Some(rest) = url.strip_prefix("ssh://") {
        return (rest.is_empty() || rest.starts_with('/')).then_some("ssh:// needs a host");
    }
    if let Some(rest) = url.strip_prefix("file://") {
        return (!rest.starts_with('/') || rest.len() < 2)
            .then_some("file:// needs an absolute path");
    }
    if url.contains("://") {
        return Some(
            "only https://, ssh://, file:// or scp-like host:path (no plain-text transports)",
        );
    }
    match url.split_once(':') {
        Some((host, path)) if !host.is_empty() && !host.contains('/') && !path.is_empty() => None,
        _ => Some("only https://, ssh://, file:// or scp-like host:path"),
    }
}

fn authority_problem(rest: &str) -> Option<&'static str> {
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() {
        Some("needs a host")
    } else if authority.contains('@') {
        Some(
            "must not carry userinfo (credentials go to the credential helper or the proxy, never into team.yaml)",
        )
    } else {
        None
    }
}

/// Whether `authority` (`host[:port]`) is the loopback interface.
pub fn is_loopback(authority: &str) -> bool {
    let host = match authority.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(""),
        None => authority.split(':').next().unwrap_or(""),
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

/// Why `url` is not a tarball source URL: `https://` (no userinfo),
/// `file:///<abs>`, or `http://` to the loopback interface only.
pub fn tarball_url_problem(url: &str) -> Option<&'static str> {
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Some("must not contain whitespace or control characters");
    }
    if let Some(rest) = url.strip_prefix("https://") {
        return authority_problem(rest);
    }
    if let Some(rest) = url.strip_prefix("file://") {
        return (!rest.starts_with('/') || rest.len() < 2)
            .then_some("file:// needs an absolute path");
    }
    if let Some(rest) = url.strip_prefix("http://") {
        let authority = rest.split('/').next().unwrap_or("");
        return match authority_problem(rest) {
            Some(p) => Some(p),
            None if is_loopback(authority) => None,
            None => Some(
                "plain http:// only to the loopback interface (127.0.0.1, localhost, [::1]); use https://",
            ),
        };
    }
    Some("only https://, file:///<abs> or http:// to the loopback interface")
}

/// Whether `url` is a path source: a normalized relative path from the
/// leader checkout, which may climb out of it with leading `../` segments
/// (no absolute path in a shared file).
pub fn is_source_path(url: &str) -> bool {
    let mut rest = url;
    while let Some(r) = rest.strip_prefix("../") {
        rest = r;
    }
    rest == ".." || (crate::schema::is_rel_path(rest) && rest != ".")
}

/// Whether `r` is a git ref a source may name (`main`, `v1.2`,
/// `release/2026`, a commit id): `[A-Za-z0-9._/-]`, no `..`, no leading `-`
/// or `/`, no trailing `/` or `.lock`, ≤ 255 bytes.
pub fn is_ref(r: &str) -> bool {
    !r.is_empty()
        && r.len() <= 255
        && !r.starts_with(['-', '/'])
        && !r.ends_with('/')
        && !r.ends_with(".lock")
        && !r.contains("..")
        && !r.contains("//")
        && r.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'-'))
}

/// `team.yaml` `skill_sources[]` (§32.x `feat/1b-skill-sources`): the
/// declared ids with their kinds.
fn skill_sources(cx: &Cx, node: &Node) -> R<Vec<(String, String)>> {
    let mut ids: Vec<(String, String)> = Vec::new();
    for (i, item) in seq(cx, node, "skill_sources")?.iter().enumerate() {
        let p = index("skill_sources", i);
        let o = obj(cx, item, &p, &["id", "kind", "url", "ref", "sha256"])?;
        let id_node = o.req(cx, "id")?;
        let id = name(cx, id_node, &o.at("id"))?;
        if ids.iter().any(|x| x.0 == id) || matches!(id, "kit" | "repo") {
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
        let url_node = o.req(cx, "url")?;
        let url = text(cx, url_node, &o.at("url"))?;
        if af_core::secret::secret_shaped(url).is_some() {
            return Err(cx.err(url_node, &o.at("url"), "is secret-shaped (value not shown)"));
        }
        let problem = match kind {
            "git" => git_url_problem(url),
            "tarball" => tarball_url_problem(url),
            _ => (!is_source_path(url)).then_some(
                "a path source is a normalized relative path from the checkout (leading ../ allowed, no absolute path)",
            ),
        };
        if let Some(problem) = problem {
            return Err(cx.err(url_node, &o.at("url"), problem));
        }
        match (kind, o.get("ref"), o.get("sha256")) {
            ("git", None, _) => return Err(cx.err(item, &p, "missing required key 'ref'")),
            ("git", Some(r), sha) => {
                if let Some(s) = sha {
                    return Err(cx.err(s, &o.at("sha256"), "not allowed for kind git"));
                }
                let r_text = text(cx, r, &o.at("ref"))?;
                if !is_ref(r_text) {
                    return Err(cx.err(r, &o.at("ref"), "is not a git ref name"));
                }
            }
            ("tarball", r, sha) => {
                if let Some(r) = r {
                    return Err(cx.err(r, &o.at("ref"), "not allowed for kind tarball"));
                }
                match sha {
                    None => return Err(cx.err(item, &p, "missing required key 'sha256'")),
                    Some(s) => {
                        hex(cx, s, &o.at("sha256"), 64)?;
                    }
                }
            }
            (_, r, sha) => {
                if let Some(n) = r.or(sha) {
                    let key = if r.is_some() { "ref" } else { "sha256" };
                    return Err(cx.err(n, &o.at(key), "not allowed for kind path"));
                }
            }
        }
        ids.push((id.to_owned(), kind.to_owned()));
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
fn team_skill_list(cx: &Cx, node: &Node, sources: &[(String, String)]) -> R<J> {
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
            other if sources.iter().any(|s| s.0 == other) => {
                let kind = sources
                    .iter()
                    .find(|s| s.0 == other)
                    .map_or("", |s| s.1.as_str());
                rel_path(cx, o.req(cx, "path")?, &o.at("path"))?;
                // The pin (§32.x 1b-skill-sources): the tree digest always,
                // the commit for a git source only (a tarball is pinned by
                // its source sha256, a path source by the digest alone).
                if kind == "git" {
                    hex(cx, o.req(cx, "commit")?, &o.at("commit"), 40)?;
                } else {
                    not_allowed(
                        cx,
                        &o,
                        &["commit"],
                        "not allowed for a tarball or path source (the tree digest is the pin)",
                    )?;
                }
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

/// Valid `skip_when.mode` values (`code`, `doc`, `general`).
pub const SKIP_MODES: &[&str] = &["code", "doc", "general"];

/// Valid project `architecture` values shared between `team.yaml` and
/// skill `manifest.yaml` `skip_when.architecture`.
pub const ARCHITECTURES: &[&str] = &[
    "none",
    "custom",
    "clean",
    "hexagonal",
    "fsd",
    "feature",
    "compiler",
    "cli",
    "library",
];

const SKIP_WHEN_KEYS: &[&str] = &["mode", "architecture", "stacks_any", "stacks_none"];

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
    "required_read",
];

/// Validate a skill manifest's `skip_when` object (closed schema: unknown
/// sub-keys fail V28).
pub fn parse_skip_when(cx: &Cx, node: &Node) -> R<J> {
    let o = obj(cx, node, "skip_when", SKIP_WHEN_KEYS)?;
    let mut mode = Vec::new();
    if let Some(n) = o.get("mode") {
        for (i, item) in seq(cx, n, "skip_when.mode")?.iter().enumerate() {
            let v = one_of(cx, item, &index("skip_when.mode", i), SKIP_MODES)?;
            if !mode.iter().any(|x| x == v) {
                mode.push(v.to_owned());
            }
        }
    }
    let mut architecture = Vec::new();
    if let Some(n) = o.get("architecture") {
        for (i, item) in seq(cx, n, "skip_when.architecture")?.iter().enumerate() {
            let v = one_of(cx, item, &index("skip_when.architecture", i), ARCHITECTURES)?;
            if !architecture.iter().any(|x| x == v) {
                architecture.push(v.to_owned());
            }
        }
    }
    let stacks_any = match o.get("stacks_any") {
        Some(n) => names(cx, n, "skip_when.stacks_any")?,
        None => Vec::new(),
    };
    let stacks_none = match o.get("stacks_none") {
        Some(n) => names(cx, n, "skip_when.stacks_none")?,
        None => Vec::new(),
    };
    Ok(json!({
        "mode": mode,
        "architecture": architecture,
        "stacks_any": stacks_any,
        "stacks_none": stacks_none,
    }))
}

/// A skill's `manifest.yaml` (strict: unknown keys are errors, V28):
/// `{requires_skills: [names], inject: [rel paths] | null, skip_when: obj | null, required_read: bool}`.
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
    let skip_when = match o.get("skip_when") {
        Some(n) => parse_skip_when(cx, n)?,
        None => J::Null,
    };
    let required_read = match o.get("required_read") {
        Some(n) => boolean(cx, n, "required_read")?,
        None => false,
    };
    if let Some(n) = o.get("name") {
        name(cx, n, "name")?;
    }
    if let Some(n) = o.get("host_delivery") {
        one_of(cx, n, "host_delivery", &["explicit", "implicit", "none"])?;
    }
    Ok(json!({
        "requires_skills": requires,
        "inject": inject,
        "skip_when": skip_when,
        "required_read": required_read,
    }))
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

    #[test]
    fn manifest_parses_skip_when_and_required_read_strictly() {
        let parse = |yaml_src: &str| {
            let mut cx = Cx::new();
            let src = cx.add("manifest.yaml");
            let node = crate::yaml::load(yaml_src.as_bytes(), "manifest.yaml", src).unwrap();
            manifest(&cx, &node)
        };
        let ok = parse(
            r#"name: clean-architecture-core
required_read: true
skip_when:
  mode: [doc, general]
  architecture: [none, custom, compiler]
  stacks_any: [rust]
  stacks_none: [android, kotlin]
"#,
        )
        .expect("valid manifest");
        assert_eq!(ok["required_read"], json!(true));
        assert_eq!(ok["skip_when"]["mode"], json!(["doc", "general"]));
        assert_eq!(
            ok["skip_when"]["architecture"],
            json!(["none", "custom", "compiler"])
        );
        assert_eq!(ok["skip_when"]["stacks_any"], json!(["rust"]));
        assert_eq!(ok["skip_when"]["stacks_none"], json!(["android", "kotlin"]));

        assert!(
            parse("name: x\nskip_when:\n  unknown_key: [a]\n").is_err(),
            "unknown skip_when sub-key must fail V28"
        );
        assert!(
            parse("name: x\nskip_when:\n  mode: [invalid]\n").is_err(),
            "unknown mode must fail V28"
        );
        assert!(
            parse("name: x\nskip_when:\n  architecture: [monolith]\n").is_err(),
            "unknown architecture must fail V28"
        );
        assert!(
            parse("name: x\nrequired_read: \"yes\"\n").is_err(),
            "non-boolean required_read must fail V28"
        );
    }
}
