//! The team pin file `.agent-flow/team.yaml` (design §16; R12 v2.7 form +
//! R14 skills + R15 stacks): `schema: 1`, `kit{min_version, pin}`,
//! `profile` (sugar) or `stacks[]`, `composition{id, version}` (or a custom
//! `{path, blob_digest}`), `policy_envelope`, `skill_sources[]`, `skills[]`,
//! `attach{}`. The only shared configuration; closed at every level.

use serde_json::{Value as J, json};

use crate::policy::{self, Envelope};
use crate::schema::{Cx, R, hex, obj, one_of, positive, rel_path, schema_one, text};
use crate::skills;
use crate::stacks::{self, Stack};
use crate::yaml::Node;

const TOP: &[&str] = &[
    "schema",
    "kit",
    "profile",
    "stacks",
    "composition",
    "policy_envelope",
    "architecture",
    "skill_sources",
    "skills",
    "attach",
];

#[derive(Debug, Clone, PartialEq)]
pub struct Team {
    /// The stack declaration (sugar expanded); `None` when the file declares
    /// no stacks.
    pub stacks: Option<Vec<Stack>>,
    pub envelope: Envelope,
    pub architecture: Option<String>,
    /// `{skill_sources, skills, attach}`.
    pub skills: J,
    pub json: J,
}

fn composition(cx: &Cx, node: &Node) -> R<()> {
    let o = obj(
        cx,
        node,
        "composition",
        &["id", "version", "path", "blob_digest"],
    )?;
    match (o.get("id"), o.get("path")) {
        (Some(id), None) => {
            crate::schema::name(cx, id, &o.at("id"))?;
            positive(cx, o.req(cx, "version")?, &o.at("version"))?;
            if let Some(n) = o.get("blob_digest") {
                return Err(cx.err(n, &o.at("blob_digest"), "only allowed with path"));
            }
        }
        (None, Some(path)) => {
            rel_path(cx, path, &o.at("path"))?;
            hex(cx, o.req(cx, "blob_digest")?, &o.at("blob_digest"), 64)?;
            if let Some(n) = o.get("version") {
                return Err(cx.err(n, &o.at("version"), "only allowed with id"));
            }
        }
        _ => {
            return Err(cx.err(
                node,
                "composition",
                "must name either id and version or path and blob_digest",
            ));
        }
    }
    Ok(())
}

pub fn validate(cx: &Cx, node: &Node) -> R<Team> {
    let o = obj(cx, node, "", TOP)?;
    schema_one(cx, &o)?;
    if let Some(kit) = o.get("kit") {
        let k = obj(cx, kit, "kit", &["min_version", "pin"])?;
        text(cx, k.req(cx, "min_version")?, &k.at("min_version"))?;
        one_of(
            cx,
            k.req(cx, "pin")?,
            &k.at("pin"),
            &["exact", "compatible"],
        )?;
    }
    let stacks = match (o.get("profile"), o.entry("stacks")) {
        (Some(_), Some(entry)) => {
            return Err(cx.err_at(
                node.src,
                entry.line,
                "stacks",
                "not allowed together with profile",
            ));
        }
        (Some(p), None) => Some(vec![stacks::sugar(cx, p)?]),
        (None, Some(entry)) => Some(stacks::stack_list(cx, &entry.value, "stacks")?),
        (None, None) => None,
    };
    if let Some(n) = o.get("composition") {
        composition(cx, n)?;
    }
    let envelope = match o.get("policy_envelope") {
        Some(n) => policy::envelope(cx, n, "policy_envelope")?,
        None => Envelope {
            allow_override: Vec::new(),
            json: J::Null,
        },
    };
    let architecture = match o.get("architecture") {
        Some(n) => Some(one_of(cx, n, "architecture", skills::ARCHITECTURES)?.to_owned()),
        None => None,
    };
    let skills = skills::team(cx, &o)?;
    Ok(Team {
        stacks,
        envelope,
        architecture,
        skills,
        json: node.to_json(),
    })
}

/// The normalized output of `af decl check team`.
pub fn report(team: &Team) -> J {
    json!({
        "stacks": team.stacks.as_ref().map(|s| s.iter().map(Stack::to_json).collect::<Vec<_>>()),
        "allow_override": team.envelope.allow_override,
    })
}
