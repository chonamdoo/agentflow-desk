//! The skill resolver `start` and `af skill list|show|check|attach|detach|add`
//! share (design §11 R14; skill-sources r1 §2.1·§2.3·§8.1; §20.2 PR 16).
//!
//! Input: the declarations (`team.yaml` `skills[]`·`attach{}`, the personal
//! `skills.local.yaml`, the staged entries in `seq` order) and the placement
//! of skill directories under the leader (`.agent-flow/local-skills/`,
//! `.agent-flow/project-skills/` — placement registers, it never attaches,
//! #109) plus the kit's embedded skills. Output: the node sets in injection
//! order with their causes, the resolved skill bytes, and the V22–V25
//! findings. Nothing is written and nothing is fetched.
//!
//! * Overlay order (r1 §2.3): `team.yaml.attach` (`attached:team`) →
//!   `skills.local.yaml.attach` (`attached:local`) → the staged entries
//!   (`attached:local`) → `skills.local.yaml.detach` → the `requires_skills`
//!   closure appended per node (`dependency_of:<attached name>`, a diamond
//!   once, first requirer order; a cycle attaches each name once, §33.9).
//! * The same name on the same node from two declaration layers is V25. A
//!   staged entry that no longer changes anything (attach of a name already
//!   there, detach of an absent one) is a warning: a staged entry is
//!   withdrawn by staging its opposite, never by editing the runtime root.
//! * Resolution (D-S1): a team-declared name is its declaration; a local copy
//!   of it is V23 unless the team marked it `shadowable` (W-S2, `shadows`) —
//!   never for a `lock`ed name or a name in a locked skill's dependency
//!   closure. A declaration not `source: kit` of a kit skill's name warns
//!   W-S2 `… hides kit` like the project path, pin unchanged (skill-sources
//!   §16). An undeclared name resolves `local > project > kit` (W-S2 when
//!   one hides another). Unregistered is V22, so is a staged `add` whose
//!   bytes no longer have the recorded content digest.
//! * Detach: a locked name, a team attach under `local_detach: refuse`, or a
//!   name a remaining skill requires is V25 with the reason.
//! * Manifest (§33.9): `inject` names the files beyond SKILL.md (SKILL.md
//!   itself once), each read without following a symlink and pinned with its
//!   own digest; `requires_skills` names the closure. A manifest that cannot
//!   be applied exactly refuses `start` (`unsupported_manifest`), a body that
//!   is not plain UTF-8 text refuses it as `skill_encoding` (§33.3).
//! * Budget (V24): a skill's injected bytes (SKILL.md + inject files) over
//!   `per_skill` is an error, a node's sum over `per_node` a warning
//!   (`policy_envelope.skills.max_bytes`, kit defaults 32 KiB / 128 KiB
//!   `[추정]` D-S5).

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};

use af_install::user_skills::{Class, Managed};

use crate::start::Decls;

pub const PER_SKILL_DEFAULT: u64 = 32 * 1024;
pub const PER_NODE_DEFAULT: u64 = 128 * 1024;

pub const LOCAL_DIR: &str = ".agent-flow/local-skills";
pub const PROJECT_DIR: &str = ".agent-flow/project-skills";
/// The user tier below the state root (§11 R14, P5).
pub const USER_DIR: &str = "skills";

/// Host skill roots in a checkout: a path below one is never registered in
/// place (copy promotion is PR 10, r1 §4.1 B H-5), and a declared canonical
/// path below one is W-S4′ (the host may read the original implicitly).
pub const HOST_ROOTS: [&str; 5] = [
    ".claude/skills",
    ".agents/skills",
    ".omp/skills",
    ".pi/skills",
    ".codex/skills",
];

pub fn under_host_root(path: &str) -> bool {
    HOST_ROOTS
        .iter()
        .any(|root| path == *root || path.starts_with(&format!("{root}/")))
}

/// A V-code finding (`code` is the validator id or a W-code). `refusal`
/// is the `start` refusal code when it is not the default (V22 →
/// `unknown_skill`, else `declaration`, §32.x PR 16) — §33.3·§33.9 name
/// their own (`unsupported_manifest`, `skill_encoding`, `skill_dependency`),
/// and a team-source copy that is not the pin is `skills_out_of_sync`
/// (§32.x `feat/1b-skill-sources`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub code: &'static str,
    pub message: String,
    pub refusal: Option<&'static str>,
    pub reason: Option<&'static str>,
}

impl Finding {
    /// The `start` refusal code of this finding.
    pub fn refusal(&self) -> &'static str {
        self.refusal.unwrap_or(if self.code == "V22" {
            "unknown_skill"
        } else {
            "declaration"
        })
    }
    pub fn value(&self) -> Value {
        match self.reason {
            Some(reason) => json!({"code": self.code, "message": self.message, "reason": reason}),
            None => json!({"code": self.code, "message": self.message}),
        }
    }
    pub fn banner(&self) -> Value {
        match self.reason {
            Some(reason) => json!({"code": self.code, "text": self.message, "reason": reason}),
            None => json!({"code": self.code, "text": self.message}),
        }
    }
}

fn finding(code: &'static str, message: impl Into<String>) -> Finding {
    Finding {
        code,
        message: message.into(),
        refusal: None,
        reason: None,
    }
}

fn refusing(code: &'static str, refusal: &'static str, message: impl Into<String>) -> Finding {
    Finding {
        refusal: Some(refusal),
        ..finding(code, message)
    }
}

/// A render input is plain UTF-8 text (§33.3, 2026-10-28): no invalid
/// UTF-8, no byte-order mark, no NUL. Checked before genesis, so the render
/// puts the pinned bytes in as they are (no lossy conversion, one digest).
pub(crate) fn text_problem(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\xef\xbb\xbf") {
        Some("starts with a byte-order mark")
    } else if bytes.contains(&0) {
        Some("contains a NUL byte")
    } else if std::str::from_utf8(bytes).is_err() {
        Some("is not valid UTF-8")
    } else {
        None
    }
}

fn plain_text(name: &str, what: &str, bytes: &[u8]) -> Result<(), Finding> {
    match text_problem(bytes) {
        None => Ok(()),
        Some(problem) => Err(refusing(
            "V28",
            "skill_encoding",
            format!(
                "skill {name:?}: {what} {problem} — render inputs are plain UTF-8 text (§33.3)"
            ),
        )),
    }
}

/// Applicability skip rules parsed from a skill's `manifest.yaml` `skip_when`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SkipWhen {
    pub mode: Vec<String>,
    pub architecture: Vec<String>,
    pub stacks_any: Vec<String>,
    pub stacks_none: Vec<String>,
}

/// Project context evaluated against each skill's `skip_when` at `start`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SkipContext {
    pub mode: String,
    pub architecture: Option<String>,
    pub stacks: Vec<String>,
}

impl SkipWhen {
    pub fn from_value(v: &Value) -> Self {
        let strings = |key: &str| -> Vec<String> {
            v.get(key)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        };
        Self {
            mode: strings("mode"),
            architecture: strings("architecture"),
            stacks_any: strings("stacks_any"),
            stacks_none: strings("stacks_none"),
        }
    }

    pub fn matches(&self, ctx: &SkipContext) -> Option<String> {
        if !ctx.mode.is_empty() && self.mode.iter().any(|m| m == &ctx.mode) {
            return Some(format!("mode:{}", ctx.mode));
        }
        if let Some(arch) = ctx.architecture.as_deref()
            && self.architecture.iter().any(|a| a == arch)
        {
            return Some(format!("architecture:{arch}"));
        }
        if let Some(stack) = self
            .stacks_any
            .iter()
            .find(|s| ctx.stacks.iter().any(|active| active == *s))
        {
            return Some(format!("stacks_any:{stack}"));
        }
        if !self.stacks_none.is_empty()
            && !self
                .stacks_none
                .iter()
                .any(|s| ctx.stacks.iter().any(|active| active == s))
        {
            return Some(format!("stacks_none:{}", self.stacks_none.join(",")));
        }
        None
    }
}

/// One resolved skill.
#[derive(Clone, Debug)]
pub struct Skill {
    pub name: String,
    pub tier: &'static str,
    /// The checkout-relative directory (`None` for a kit skill).
    pub path: Option<String>,
    /// SKILL.md (the body; `sha256` is its digest and `skill-<name>.md` its
    /// bundle copy).
    pub bytes: Vec<u8>,
    pub sha256: String,
    pub source: Value,
    pub requires: Vec<String>,
    /// The manifest `inject` files beyond SKILL.md, in declaration order
    /// (§33.9: pinned one by one, copied as `skill-<name>.inject-<k>.md`).
    pub inject: Vec<(String, Vec<u8>)>,
    pub skip_when: SkipWhen,
    pub required_read: bool,
    pub locked: bool,
    pub shadowable: bool,
    pub shadows: Vec<String>,
}

pub(crate) const REPLACES_KIT: &str = "managed user copy replaces kit skill";

impl Skill {
    pub(crate) fn is_managed(&self) -> bool {
        self.source["origin"] == "managed"
    }

    pub(crate) fn managed_facts(&self, row: &mut Value) {
        if !self.is_managed() {
            return;
        }
        row["origin"] = self.source["origin"].clone();
        row["release"] = self.source["release"].clone();
        row["signer"] = self.source["signer"].clone();
        if self.shadows.iter().any(|s| s == "kit") {
            row["replaces"] = json!(REPLACES_KIT);
        }
    }

    /// The bytes the render injects (SKILL.md + every inject file, V24).
    pub fn injected_bytes(&self) -> u64 {
        (self.bytes.len() + self.inject.iter().map(|(_, b)| b.len()).sum::<usize>()) as u64
    }
    /// The injected files, SKILL.md first (`af skill show`).
    pub fn files(&self) -> Vec<String> {
        std::iter::once("SKILL.md".to_owned())
            .chain(self.inject.iter().map(|(p, _)| p.clone()))
            .collect()
    }
    /// `bundle.pinned.skills[name].inject` (§33.9).
    pub fn inject_pin(&self) -> Value {
        Value::Array(
            self.inject
                .iter()
                .map(|(path, bytes)| {
                    json!({"path": path, "sha256": af_core::ledger::sha256_hex(bytes), "bytes": bytes.len()})
                })
                .collect(),
        )
    }
    /// The placement's `inject_digest`: sha256 of the canonical inject pin,
    /// `sha256("")` for none (§33.9).
    pub fn inject_digest(&self) -> String {
        if self.inject.is_empty() {
            af_core::ledger::sha256_hex(b"")
        } else {
            af_core::ledger::sha256_hex(&af_core::ledger::canonical(&self.inject_pin()))
        }
    }
}

/// The resolved overlay of one composition.
#[derive(Debug, Default)]
pub struct Set {
    /// node path → `[(name, cause)]` in injection order (closure included).
    pub nodes: BTreeMap<String, Vec<(String, String)>>,
    /// node path → `[(name, reason)]` skipped by `skip_when` guards.
    pub skipped: BTreeMap<String, Vec<(String, String)>>,
    pub skills: BTreeMap<String, Skill>,
    pub errors: Vec<Finding>,
    pub warnings: Vec<Finding>,
    /// The largest staged `seq` this overlay read.
    pub staged_seq_max: Option<u64>,
    pub per_skill: u64,
    pub per_node: u64,
    /// The leader the skill directories were read from (companion files).
    pub leader: std::path::PathBuf,
    /// The user state root when available (companion files of `user` tier).
    pub user_root: Option<std::path::PathBuf>,
}

impl Set {
    /// The injected bytes of each node.
    pub fn budget(&self) -> BTreeMap<String, u64> {
        self.nodes
            .iter()
            .map(|(node, list)| {
                let used = list
                    .iter()
                    .filter_map(|(n, _)| self.skills.get(n))
                    .map(Skill::injected_bytes)
                    .sum();
                (node.clone(), used)
            })
            .collect()
    }

    /// `skills_placements` (T input): `[name, sha256, inject_digest, angle]`.
    pub fn placements(&self) -> serde_json::Map<String, Value> {
        self.nodes
            .iter()
            .map(|(node, list)| {
                let placed: Vec<Value> = list
                    .iter()
                    .filter_map(|(n, _)| self.skills.get(n))
                    .map(|s| json!([s.name, s.sha256, s.inject_digest(), null]))
                    .collect();
                (node.clone(), Value::Array(placed))
            })
            .collect()
    }

    /// The agent-step nodes whose skills render as an index: the injected
    /// bytes over [`INLINE_SKILLS_MAX`] (§32.x `feat/1b-skill-index`; pinned
    /// bytes and a kit constant only — never a host value). Review nodes stay
    /// inline (§9).
    pub fn forms(&self, agent_step: impl Fn(&str) -> bool) -> serde_json::Map<String, Value> {
        self.budget()
            .into_iter()
            .filter(|(node, used)| *used > INLINE_SKILLS_MAX && agent_step(node))
            .map(|(node, _)| (node, json!("index")))
            .collect()
    }

    /// The skills placed on an index node, in name order.
    pub fn indexed(&self, forms: &serde_json::Map<String, Value>) -> Vec<&Skill> {
        let mut names: Vec<&String> = forms
            .keys()
            .filter_map(|node| self.nodes.get(node))
            .flatten()
            .map(|(n, _)| n)
            .collect();
        af_core::sort::ord(&mut names);
        names.dedup();
        names.iter().filter_map(|n| self.skills.get(*n)).collect()
    }

    /// Companion files of `skill` resolved against this set's leader and user root.
    pub fn companions_in(&self, skill: &Skill) -> Companions {
        companions_with_root(&self.leader, self.user_root.as_deref(), skill)
    }

    /// The T inputs an index node adds (§32.x `feat/1b-skill-index`):
    /// `None` when every node is inline (T as before).
    pub fn index_inputs(&self, forms: &serde_json::Map<String, Value>) -> Option<Value> {
        if forms.is_empty() {
            return None;
        }
        let files: serde_json::Map<String, Value> = self
            .indexed(forms)
            .into_iter()
            .map(|s| {
                (
                    s.name.clone(),
                    json!(companion_digest(&self.companions_in(s).0)),
                )
            })
            .collect();
        Some(json!({"skill_forms": forms, "skill_files": files}))
    }
}

/// The node's injected-byte bound for the inline form (§32.x
/// `feat/1b-skill-index`; a kit constant — changing it changes the kit
/// version and so T).
pub const INLINE_SKILLS_MAX: u64 = 4096;

/// `bundle.pinned.skills[name].files` of companion files.
pub fn companion_pin(files: &[(String, Vec<u8>)]) -> Value {
    Value::Array(
        files
            .iter()
            .map(|(path, bytes)| {
                json!({"path": path, "sha256": af_core::ledger::sha256_hex(bytes), "bytes": bytes.len()})
            })
            .collect(),
    )
}

/// sha256 of the canonical companion pin.
pub fn companion_digest(files: &[(String, Vec<u8>)]) -> String {
    af_core::ledger::sha256_hex(&af_core::ledger::canonical(&companion_pin(files)))
}

impl Set {
    /// The node sets as JSON rows.
    pub fn rows(&self) -> Value {
        let mut out = serde_json::Map::new();
        for (node, list) in &self.nodes {
            let rows: Vec<Value> = list
                .iter()
                .map(|(n, cause)| {
                    let s = self.skills.get(n);
                    let mut row = json!({
                        "name": n, "cause": cause,
                        "tier": s.map(|s| s.tier),
                        "sha256": s.map(|s| s.sha256.clone()),
                        "bytes": s.map(Skill::injected_bytes),
                    });
                    if let Some(s) = s {
                        s.managed_facts(&mut row);
                    }
                    row
                })
                .collect();
            out.insert(node.clone(), Value::Array(rows));
        }
        Value::Object(out)
    }
}

fn validated_rel_path(rel: &str) -> Result<&Path, String> {
    let rel_path = Path::new(rel);
    if rel.is_empty()
        || !rel_path
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return Err(format!("{rel}: not a plain checkout-relative path"));
    }
    Ok(rel_path)
}

/// `leader/rel` read through directory fds without following any symlink
/// (every component `O_NOFOLLOW`, PR 16 review): `Ok(None)` only when it
/// is absent; a symlinked component, a non-regular file, `..`, an absolute
/// path or an I/O error is `Err` — never treated as absent.
pub fn read_under(leader: &Path, rel: &str) -> Result<Option<Vec<u8>>, String> {
    let rel_path = validated_rel_path(rel)?;
    let root = af_install::fsutil::Root::open(leader).map_err(|e| format!("{rel}: {e}"))?;
    root.read(rel_path).map_err(|e| format!("{rel}: {e}"))
}

/// Like [`read_under`], failing fast without reading past `max_bytes + 1`
/// bytes when the target file exceeds `max_bytes`.
pub fn read_under_capped(
    leader: &Path,
    rel: &str,
    max_bytes: usize,
) -> Result<Option<Vec<u8>>, String> {
    let rel_path = validated_rel_path(rel)?;
    let root = af_install::fsutil::Root::open(leader).map_err(|e| format!("{rel}: {e}"))?;
    root.read_capped(rel_path, max_bytes)
        .map_err(|e| format!("{rel}: {e}"))
}

/// A skill directory's render inputs: `(SKILL.md, requires_skills, inject
/// files beyond SKILL.md, skip_when, required_read)`.
pub type Injected = (Vec<u8>, Vec<String>, Vec<(String, Vec<u8>)>, SkipWhen, bool);

#[derive(Clone, Debug, Default)]
struct ParsedManifest {
    requires: Vec<String>,
    inject: Vec<String>,
    skip_when: SkipWhen,
    required_read: bool,
}

/// The render inputs of the skill directory `rel`, every file read through
/// [`read_under`] (PR 16 review): SKILL.md — its digest is the skill's
/// `sha256` and the staged `add`'s `content_digest` — and each manifest
/// `inject` file beyond it, kept apart and pinned one by one (§33.9). All
/// of them are plain UTF-8 text (§33.3).
pub fn injected(leader: &Path, name: &str, rel: &str) -> Result<Injected, Finding> {
    let manifest = manifest_of(leader, name, rel)?;
    let body = match read_under(leader, &format!("{rel}/SKILL.md")) {
        Ok(Some(b)) => b,
        Ok(None) => {
            return Err(finding(
                "V22",
                format!("skill {name:?}: {rel}/SKILL.md does not exist"),
            ));
        }
        Err(e) => {
            return Err(finding(
                "V22",
                format!("skill {name:?}: {e} (read without following symlinks)"),
            ));
        }
    };
    plain_text(name, &format!("{rel}/SKILL.md"), &body)?;
    let mut inject = Vec::new();
    for file in manifest.inject {
        // Every component a real directory or regular file inside the skill
        // directory, never through a symlink (§33.9, Codex P2).
        let part = match read_under(leader, &format!("{rel}/{file}")) {
            Ok(Some(b)) => b,
            Ok(None) => {
                return Err(refusing(
                    "V22",
                    "unsupported_manifest",
                    format!(
                        "skill {name:?}: manifest.yaml inject file {rel}/{file} does not exist (or is not a regular file)"
                    ),
                ));
            }
            Err(e) => {
                return Err(refusing(
                    "V22",
                    "unsupported_manifest",
                    format!(
                        "skill {name:?}: manifest.yaml inject {file:?}: {e} (read without following symlinks)"
                    ),
                ));
            }
        };
        plain_text(name, &format!("{rel}/{file} (inject)"), &part)?;
        inject.push((file, part));
    }
    Ok((
        body,
        manifest.requires,
        inject,
        manifest.skip_when,
        manifest.required_read,
    ))
}

fn injected_tree(
    name: &str,
    prefix: Option<&str>,
    tree: &af_install::skill_source::Tree,
    require_skill_md: bool,
) -> Result<Injected, Finding> {
    let label = |file: &str| match prefix {
        Some(dir) => format!("{dir}/{file}"),
        None => file.to_owned(),
    };
    let body = match tree.get("SKILL.md") {
        Some(bytes) => bytes.clone(),
        None if require_skill_md => {
            return Err(finding("V22", format!("skill {name:?}: no SKILL.md")));
        }
        None => Vec::new(),
    };
    plain_text(name, &label("SKILL.md"), &body)?;
    let manifest = match tree.get("manifest.yaml") {
        Some(m) => manifest_bytes(name, &label("manifest.yaml"), m)?,
        None => ParsedManifest::default(),
    };
    let mut inject = Vec::new();
    for file in manifest.inject {
        let part = tree.get(&file).cloned().ok_or_else(|| {
            refusing(
                "V22",
                "unsupported_manifest",
                format!(
                    "skill {name:?}: manifest.yaml inject file {} does not exist",
                    label(&file)
                ),
            )
        })?;
        plain_text(name, &format!("{} (inject)", label(&file)), &part)?;
        inject.push((file, part));
    }
    Ok((
        body,
        manifest.requires,
        inject,
        manifest.skip_when,
        manifest.required_read,
    ))
}
fn team_skills(decls: &Decls) -> Vec<Value> {
    decls
        .team
        .as_ref()
        .and_then(|t| t.skills["skills"].as_array().cloned())
        .unwrap_or_default()
}

fn team_decl(decls: &Decls, name: &str) -> Option<Value> {
    team_skills(decls).into_iter().find(|s| s["name"] == name)
}

/// The latest staged `add` of `name`: `(path, content_digest)`.
fn staged_add<'a>(staging: &'a [Value], name: &str) -> Option<(&'a str, &'a str)> {
    staging.iter().rev().find_map(|e| {
        (e["op"] == "add" && e["name"] == name)
            .then(|| Some((e["path"].as_str()?, e["content_digest"].as_str()?)))
            .flatten()
    })
}

/// A directory-based candidate: `(tier, rel dir, origin, expected digest)`.
type Candidate = (
    &'static str,
    String,
    &'static str,
    Option<String>,
    Option<Managed>,
);

fn w_s10(reason: &'static str, message: String) -> Finding {
    Finding {
        reason: Some(reason),
        ..finding("W-S10", message)
    }
}

fn exits(candidate: &Candidate, shadowable_exit: bool) -> String {
    let name = candidate.1.rsplit('/').next().unwrap_or_default();
    match (candidate.0, shadowable_exit) {
        ("user", true) => format!(
            "edit/remove `<state root>/{USER_DIR}/{name}`, or write `shadowable: true` in the team declaration"
        ),
        ("user", false) => format!("edit/remove `<state root>/{USER_DIR}/{name}`"),
        (_, true) => {
            "write `shadowable: true` in the team declaration or remove the local copy".to_owned()
        }
        (_, false) => "remove the local copy".to_owned(),
    }
}

fn user_candidate(
    decls: &Decls,
    name: &str,
    team_bound: bool,
    warnings: &mut Vec<Finding>,
) -> Option<Candidate> {
    let rel = format!("{USER_DIR}/{name}");
    let placement = || ("user", rel.clone(), "placement", None, None);
    let class = decls
        .user_view
        .as_ref()
        .map_or(Class::Placement, |view| view.classify(name));
    match class {
        Class::Placement => Some(placement()),
        Class::Managed(m) if team_bound => {
            warnings.push(finding(
                "W-S9",
                format!(
                    "skill {name:?}: managed user copy {} ignored — declared by the team",
                    m.release
                ),
            ));
            None
        }
        Class::Managed(m) => Some(("user", rel.clone(), "managed", None, Some(m))),
        Class::Unlisted(m) => {
            warnings.push(w_s10(
                "untrusted_signer",
                format!(
                    "skill {name:?}: managed copy {} excluded — signer {} is not a trusted key or its signature does not verify (the directory is left as it is)",
                    m.release, m.signer
                ),
            ));
            None
        }
        Class::TreeMismatch => {
            warnings.push(w_s10(
                "tree_mismatch",
                format!(
                    "skill {name:?}: managed record does not match the directory — treated as hand-placed"
                ),
            ));
            Some(placement())
        }
        Class::RecordUnreadable => {
            let outcome = if team_bound {
                "excluded"
            } else {
                "treated as hand-placed"
            };
            warnings.push(w_s10(
                "record_unreadable",
                format!(
                    "skill {name:?}: the managed record is unreadable or lists this name as lost — origin unknown, {outcome}"
                ),
            ));
            (!team_bound).then(placement)
        }
    }
}

fn local_candidates(
    leader: &Path,
    decls: &Decls,
    staging: &[Value],
    name: &str,
    team_bound: bool,
    warnings: &mut Vec<Finding>,
) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = Vec::new();
    if let Some(entry) = decls.skills_local.as_ref().and_then(|l| {
        l["skills"]
            .as_array()
            .and_then(|a| a.iter().find(|s| s["name"] == name))
    }) && let Some(path) = entry["path"].as_str()
    {
        out.push(("local", path.to_owned(), "skills.local.yaml", None, None));
    }
    if let Some((path, digest)) = staged_add(staging, name)
        && let Some(same) = out.iter_mut().find(|c| c.1 == path)
    {
        // The same path declared and staged: the staged content digest still
        // binds (PR #27 review) — never dropped by the merge.
        same.3 = Some(digest.to_owned());
    } else if let Some((path, digest)) = staged_add(staging, name) {
        let tier = if path.starts_with(&format!("{PROJECT_DIR}/")) {
            "project"
        } else {
            "local"
        };
        out.push((
            tier,
            path.to_owned(),
            "staging",
            Some(digest.to_owned()),
            None,
        ));
    }
    let placed = format!("{LOCAL_DIR}/{name}");
    if leader.join(&placed).join("SKILL.md").is_file() && !out.iter().any(|c| c.1 == placed) {
        out.push(("local", placed, "placement", None, None));
    }
    // The user tier (§32.x 1b-skill-apply): any entry there is a candidate,
    // so a symlink or a non-regular SKILL.md is V22, never "absent".
    if let Some(user) = &decls.user_root
        && std::fs::symlink_metadata(user.join(format!("{USER_DIR}/{name}"))).is_ok()
    {
        out.extend(user_candidate(decls, name, team_bound, warnings));
    }
    out
}

/// The directory a candidate of `tier` is read below.
fn base<'a>(leader: &'a Path, decls: &'a Decls, tier: &str) -> &'a Path {
    match (tier, &decls.user_root) {
        ("user", Some(user)) => user,
        _ => leader,
    }
}

/// The manifest of the skill directory `rel`: `(requires_skills, inject
/// files beyond SKILL.md)`. Only absence means "no manifest"; a read
/// failure is V28 (fail-closed, PR 16 review) — never an empty closure. A
/// manifest this stage cannot apply exactly (strict keys, `inject` not a
/// list of plain relative paths, a `requires_skills` name off
/// `[a-z0-9-]{1,64}`) refuses `start` as `unsupported_manifest` (§33.9).
fn manifest_of(leader: &Path, name: &str, rel: &str) -> Result<ParsedManifest, Finding> {
    let label = format!("{rel}/manifest.yaml");
    let bytes = match read_under(leader, &label) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Ok(ParsedManifest::default()),
        Err(e) => return Err(finding("V28", format!("{e}: manifest.yaml cannot be read"))),
    };
    manifest_bytes(name, &label, &bytes)
}

/// [`manifest_of`] over the manifest bytes `label` names.
fn manifest_bytes(name: &str, label: &str, bytes: &[u8]) -> Result<ParsedManifest, Finding> {
    let label = label.to_owned();
    let mut cx = af_decl::schema::Cx::new();
    let src = cx.add(label.clone());
    let parsed = af_decl::yaml::load(bytes, &label, src)
        .and_then(|node| af_decl::skills::manifest(&cx, &node))
        .map_err(|e| {
            refusing(
                "V28",
                "unsupported_manifest",
                format!("skill {name:?}: {e}"),
            )
        })?;
    Ok(manifest_lists(&parsed))
}

fn manifest_lists(parsed: &Value) -> ParsedManifest {
    let strings = |key: &str| -> Vec<String> {
        parsed[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    let mut requires: Vec<String> = Vec::new();
    for dep in strings("requires_skills") {
        if !requires.contains(&dep) {
            requires.push(dep);
        }
    }
    let mut inject: Vec<String> = Vec::new();
    for path in strings("inject") {
        if path != "SKILL.md" && !inject.contains(&path) {
            inject.push(path);
        }
    }
    let skip_when = parsed
        .get("skip_when")
        .filter(|v| v.is_object())
        .map(SkipWhen::from_value)
        .unwrap_or_default();
    let required_read = parsed
        .get("required_read")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    ParsedManifest {
        requires,
        inject,
        skip_when,
        required_read,
    }
}

fn from_dir(
    leader: &Path,
    name: &str,
    tier: &'static str,
    rel: &str,
    source: Value,
    expected: Option<&str>,
) -> Result<Skill, Finding> {
    let (bytes, requires, inject, skip_when, required_read) = injected(leader, name, rel)?;
    let sha256 = af_core::ledger::sha256_hex(&bytes);
    if let Some(expected) = expected
        && expected != sha256
    {
        return Err(finding(
            "V22",
            format!(
                "skill {name:?}: {rel}/SKILL.md changed since `af skill add` (recorded {}, now {}); run `af skill add {rel}` again",
                &expected[..expected.len().min(12)],
                &sha256[..12]
            ),
        ));
    }
    Ok(Skill {
        name: name.to_owned(),
        tier,
        path: Some(rel.to_owned()),
        bytes,
        sha256,
        source,
        requires,
        inject,
        skip_when,
        required_read,
        locked: false,
        shadowable: false,
        shadows: Vec::new(),
    })
}

const RETIRED_KIT_SKILLS: [&str; 2] = ["grilling", "solid-architecture-review"];

fn retired_hint(name: &str) -> String {
    if !RETIRED_KIT_SKILLS.contains(&name) {
        return String::new();
    }
    format!(
        " — the kit retired {name:?}: first drop it from every skill whose `requires_skills` lists it, then run `af skill remove {name} --detach` to remove its declaration and attach entries"
    )
}

fn kit_has(name: &str) -> bool {
    af_install::asset_bytes(&format!("skills/{name}/SKILL.md")).is_some()
}

fn kit(name: &str) -> Result<Option<Skill>, Finding> {
    let Some(bytes) = af_install::asset_bytes(&format!("skills/{name}/SKILL.md")) else {
        return Ok(None);
    };
    let bytes = bytes.to_vec();
    plain_text(name, "kit SKILL.md", &bytes)?;
    let manifest = match af_install::asset_bytes(&format!("skills/{name}/manifest.yaml")) {
        None => ParsedManifest::default(),
        Some(m) => {
            let label = format!("kit skill {name} manifest.yaml");
            let mut cx = af_decl::schema::Cx::new();
            let src = cx.add(label.clone());
            let node = af_decl::yaml::load(m, &label, src)
                .map_err(|e| refusing("V28", "unsupported_manifest", format!("{label}: {e}")))?;
            let doc = node.to_json();
            for key in ["inject", "requires_skills"] {
                let ok = match &doc[key] {
                    Value::Null => true,
                    Value::Array(items) => items.iter().all(Value::is_string),
                    _ => false,
                };
                if !ok {
                    return Err(refusing(
                        "V28",
                        "unsupported_manifest",
                        format!("{label}: {key} is not a list of strings"),
                    ));
                }
            }
            let mut parsed = manifest_lists(&doc);
            if let af_decl::yaml::Value::Map(entries) = &node.value {
                if let Some(entry) = entries.iter().find(|e| e.key == "skip_when") {
                    let sw = af_decl::skills::parse_skip_when(&cx, &entry.value).map_err(|e| {
                        refusing("V28", "unsupported_manifest", format!("{label}: {e}"))
                    })?;
                    parsed.skip_when = SkipWhen::from_value(&sw);
                }
                if let Some(entry) = entries.iter().find(|e| e.key == "required_read") {
                    match &entry.value.value {
                        af_decl::yaml::Value::Bool(b) => parsed.required_read = *b,
                        _ => {
                            return Err(refusing(
                                "V28",
                                "unsupported_manifest",
                                format!("{label}: required_read must be a boolean"),
                            ));
                        }
                    }
                }
            }
            parsed
        }
    };
    let mut inject = Vec::new();
    for file in manifest.inject {
        let part = af_install::asset_bytes(&format!("skills/{name}/{file}")).ok_or_else(|| {
            refusing(
                "V22",
                "unsupported_manifest",
                format!("kit skill {name:?}: inject file {file:?} does not exist"),
            )
        })?;
        plain_text(name, &format!("kit {file} (inject)"), part)?;
        inject.push((file, part.to_vec()));
    }
    Ok(Some(Skill {
        name: name.to_owned(),
        tier: "kit",
        path: None,
        sha256: af_core::ledger::sha256_hex(&bytes),
        bytes,
        source: json!({"kind": "kit"}),
        requires: manifest.requires,
        inject,
        skip_when: manifest.skip_when,
        required_read: manifest.required_read,
        locked: false,
        shadowable: false,
        shadows: Vec::new(),
    }))
}

/// A team-source skill (§32.x `feat/1b-skill-sources`): the materialized
/// copy `.agent-flow/team-skills/<name>/`, read through the safe set, whose
/// tree digest must be the `team.yaml` pin — absent, unsafe or different is
/// `skills_out_of_sync` (fail-closed; `start` never fetches and never reads
/// a leader file at the declared path in its place, §33.3).
fn team_source(
    leader: &Path,
    decls: &Decls,
    name: &str,
    source: &str,
    decl: &Value,
) -> Result<Skill, Finding> {
    use af_install::skill_source as ss;
    let pinned = decl["digest"].as_str().unwrap_or("");
    let dir = format!("{}/{name}", ss::MATERIAL_DIR);
    let out_of_sync = |why: String| {
        refusing(
            "V22",
            "skills_out_of_sync",
            format!(
                "skill {name:?} (team source {source:?}): {why} — skills out of sync: run `af skill sync`"
            ),
        )
    };
    let tree = match decls.team_trees.get(name) {
        Some(t) => t.clone(),
        None => match ss::materialized(leader, name) {
            Ok(Some(t)) => t,
            Ok(None) => return Err(out_of_sync(format!("{dir}/ has not been materialized"))),
            Err(why) => return Err(out_of_sync(format!("{dir}/ is not a safe copy ({why})"))),
        },
    };
    let got = ss::tree_digest(&tree);
    if got != pinned {
        return Err(out_of_sync(format!(
            "{dir}/ holds digest {} but team.yaml pins {}",
            &got[..12],
            &pinned[..pinned.len().min(12)]
        )));
    }
    let (body, requires, inject, skip_when, required_read) =
        injected_tree(name, Some(&dir), &tree, false)?;
    Ok(Skill {
        name: name.to_owned(),
        tier: "team",
        path: Some(dir),
        sha256: af_core::ledger::sha256_hex(&body),
        bytes: body,
        source: json!({"kind": "team", "source": source, "path": decl["path"], "commit": decl["commit"], "digest": pinned}),
        requires,
        inject,
        skip_when,
        required_read,
        locked: false,
        shadowable: false,
        shadows: Vec::new(),
    })
}

/// Resolve one name (D-S1). `locked` = the name is locked by the team
/// (directly or as a locked skill's dependency).
pub fn resolve(
    leader: &Path,
    decls: &Decls,
    staging: &[Value],
    name: &str,
    locked: bool,
    warnings: &mut Vec<Finding>,
) -> Result<Skill, Finding> {
    let team_bound = locked || team_decl(decls, name).is_some();
    let locals = local_candidates(leader, decls, staging, name, team_bound, warnings);
    let candidate = |c: &Candidate| -> Result<Skill, Finding> {
        let mut source = json!({"kind": c.0, "path": c.1, "origin": c.2});
        if let Some(m) = &c.4 {
            source["release"] = json!(m.release);
            source["digest"] = json!(m.digest);
            source["signer"] = json!(m.signer);
        }
        from_dir(
            base(leader, decls, c.0),
            name,
            c.0,
            &c.1,
            source,
            c.3.as_deref(),
        )
    };
    if let Some(decl) = team_decl(decls, name) {
        let shadowable = decl["shadowable"].as_bool().unwrap_or(false);
        let locked = locked || decl["lock"].as_bool().unwrap_or(false);
        let declared = decl["path"].as_str().map(str::to_owned);
        let shadowing: Vec<&Candidate> = locals
            .iter()
            .filter(|c| Some(&c.1) != declared.as_ref())
            .collect();
        let canonical = || -> Result<Skill, Finding> {
            match (decl["source"].as_str(), declared.as_deref()) {
                (Some("kit"), _) => kit(name)?.ok_or_else(|| {
                    finding(
                        "V22",
                        format!(
                            "skill {name:?} is declared `source: kit` but the kit has no such skill{}",
                            retired_hint(name)
                        ),
                    )
                }),
                (Some("repo"), Some(path)) => from_dir(
                    leader,
                    name,
                    "project",
                    path,
                    json!({"kind": "project", "path": path}),
                    None,
                ),
                (Some(src), _) => team_source(leader, decls, name, src, &decl),
                _ => Err(finding("V22", format!("skill {name:?}: no path to read"))),
            }
        };
        let mut skill = match shadowing.first() {
            None => {
                let s = canonical()?;
                // A team declaration that is not `source: kit` hides the kit
                // skill of the same name: the project path's W-S2, in its
                // words (skill-sources §16.3 A1). Only the warning — the pin
                // (`shadows`) stays as it is.
                if decl["source"].as_str() != Some("kit") && kit_has(name) {
                    warnings.push(finding(
                        "W-S2",
                        format!(
                            "skill {name:?}: {} hides kit",
                            s.path.as_deref().unwrap_or("kit")
                        ),
                    ));
                }
                s
            }
            Some(c) if locked => {
                return Err(finding(
                    "V23",
                    format!(
                        "skill {name:?} is locked by the team (`lock`, or a dependency of a locked skill); {} ({}) may not shadow it — {}",
                        c.1,
                        c.2,
                        exits(c, false)
                    ),
                ));
            }
            Some(c) if !shadowable => {
                return Err(finding(
                    "V23",
                    format!(
                        "skill {name:?} is declared in .agent-flow/team.yaml; {} ({}) shadows it — {}",
                        c.1,
                        c.2,
                        exits(c, true)
                    ),
                ));
            }
            Some(c) => {
                let mut s = candidate(c)?;
                // `"<tier>:<path>"` of the team declaration it hides (W-S2).
                let tier = match decl["source"].as_str() {
                    Some("kit") => "kit",
                    Some("repo") => "project",
                    _ => "team",
                };
                s.shadows = vec![match &declared {
                    Some(path) if tier != "kit" => format!("{tier}:{path}"),
                    _ => tier.to_owned(),
                }];
                warnings.push(finding(
                    "W-S2",
                    format!(
                        "skill {name:?}: {} shadows the team declaration (shadowable)",
                        c.1
                    ),
                ));
                s
            }
        };
        skill.locked = locked;
        skill.shadowable = shadowable;
        host_original(&skill, warnings);
        return Ok(skill);
    }
    let project = format!("{PROJECT_DIR}/{name}");
    let mut all: Vec<Candidate> = locals;
    if leader.join(&project).join("SKILL.md").is_file() && !all.iter().any(|c| c.1 == project) {
        all.push(("project", project, "placement", None, None));
    }
    let kit_has = kit_has(name);
    if locked && all.len() + usize::from(kit_has) > 1 {
        // A locked name (a locked skill's dependency the team does not
        // declare itself) is never shadowed either (PR 16 review).
        return Err(finding(
            "V23",
            format!(
                "skill {name:?} is locked by the team (a dependency of a locked skill); {} ({}) may not shadow {} — {}",
                all[0].1,
                all[0].2,
                all.get(1).map_or("kit", |c| c.1.as_str()),
                exits(&all[0], false)
            ),
        ));
    }
    let mut skill = match all.first() {
        Some(c) => candidate(c)?,
        None => kit(name)?.ok_or_else(|| {
            finding(
                "V22",
                format!(
                    "skill {name:?} is attached but registered nowhere (kit, .agent-flow/team.yaml, skills.local.yaml, {LOCAL_DIR}/, {PROJECT_DIR}/, `af skill add`){}",
                    retired_hint(name)
                ),
            )
        })?,
    };
    let mut hidden: Vec<String> = all.iter().skip(1).map(|c| c.1.clone()).collect();
    if skill.tier != "kit" && kit_has {
        hidden.push("kit".to_owned());
    }
    skill.locked = locked;
    if !hidden.is_empty() {
        warnings.push(finding(
            "W-S2",
            format!(
                "skill {name:?}: {} hides {}",
                skill.path.as_deref().unwrap_or("kit"),
                hidden.join(", ")
            ),
        ));
        skill.shadows = hidden;
    }
    host_original(&skill, warnings);
    Ok(skill)
}

/// W-S8 (skill-sources §16.3 A2): the names the SKILL.md frontmatter
/// `requires` of `name` lists (v1's list, flow or block) that `node` of the
/// final set `after` does not hold — a command attaching `name` to `node`
/// says so, since v2 follows `manifest.yaml` `requires_skills` only. `None`
/// when every name is there, there is no such list, `name` did not resolve
/// or its frontmatter does not read. Nothing is attached for it.
pub fn frontmatter_requires(after: &Set, name: &str, node: &str) -> Option<Finding> {
    let skill = after.skills.get(name)?;
    let text = std::str::from_utf8(&skill.bytes).ok()?;
    let wanted = af_install::frontmatter::parse_frontmatter(text)
        .ok()??
        .list("requires")?;
    let held: Vec<&str> = after
        .nodes
        .get(node)
        .map(|list| list.iter().map(|(n, _)| n.as_str()).collect())
        .unwrap_or_default();
    let mut missing: Vec<&str> = Vec::new();
    for w in wanted.iter().map(String::as_str) {
        // A list item that is no skill name (a mapping item `name: x`) cannot
        // be attached, so it is not a missing skill (skill-sources §16.3 A2).
        if af_decl::schema::is_name(w) && !held.contains(&w) && !missing.contains(&w) {
            missing.push(w);
        }
    }
    if missing.is_empty() {
        return None;
    }
    Some(finding(
        "W-S8",
        format!(
            "skill {name:?}: SKILL.md frontmatter requires [{}] — not on node {node:?}; v2 follows manifest.yaml requires_skills only",
            missing.join(", ")
        ),
    ))
}

/// W-S4′ (§32.x 1b-skill-apply): a canonical path below a host skill root —
/// the host may load that original implicitly, beside the render.
fn host_original(skill: &Skill, warnings: &mut Vec<Finding>) {
    if let Some(path) = &skill.path
        && skill.tier != "user"
        && under_host_root(path)
    {
        warnings.push(finding(
            "W-S4",
            format!(
                "skill {:?}: {path} is below a host skill root — the host may load the original implicitly; move it or add a policy file",
                skill.name
            ),
        ));
    }
}

fn names_of(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

fn layer(attach: Option<&Value>) -> Vec<(String, Vec<String>)> {
    attach
        .and_then(Value::as_object)
        .map(|m| m.iter().map(|(k, v)| (k.clone(), names_of(v))).collect())
        .unwrap_or_default()
}

/// The overlay of composition `key` (`<id>@<version>`) over `staging`.
pub fn overlay(leader: &Path, decls: &Decls, staging: &[Value], key: &str) -> Set {
    overlay_with_context(leader, decls, staging, key, None)
}

/// The overlay of composition `key` (`<id>@<version>`) over `staging`,
/// applying `skip_when` applicability guards when `ctx` is supplied.
pub fn overlay_with_context(
    leader: &Path,
    decls: &Decls,
    staging: &[Value],
    key: &str,
    ctx: Option<&SkipContext>,
) -> Set {
    let envelope = decls
        .team
        .as_ref()
        .map(|t| t.envelope.json.clone())
        .unwrap_or(Value::Null);
    let max = &envelope["skills"]["max_bytes"];
    let mut set = Set {
        leader: leader.to_path_buf(),
        user_root: decls.user_root.clone(),
        per_skill: max["per_skill"].as_u64().unwrap_or(PER_SKILL_DEFAULT),
        per_node: max["per_node"].as_u64().unwrap_or(PER_NODE_DEFAULT),
        ..Set::default()
    };
    let local_detach_refused = envelope["skills"]["local_detach"] == "refuse";
    // node → [(name, cause)] (direct attachments).
    let mut direct: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let team_attach = decls.team.as_ref().map(|t| t.skills["attach"][key].clone());
    let local_attach = decls
        .skills_local
        .as_ref()
        .map(|l| l["attach"][key].clone());
    for (attach, cause) in [
        (team_attach.as_ref(), "attached:team"),
        (local_attach.as_ref(), "attached:local"),
    ] {
        for (node, names) in layer(attach) {
            let list = direct.entry(node.clone()).or_default();
            for name in names {
                if let Some((_, c)) = list.iter().find(|(n, _)| *n == name) {
                    set.errors.push(finding(
                        "V25",
                        format!(
                            "skill {name:?} is attached to {node:?} twice ({c} and {cause}); remove one declaration"
                        ),
                    ));
                    continue;
                }
                list.push((name, cause.to_owned()));
            }
        }
    }
    // Detach requests, checked against the closure afterwards: (node, name, origin).
    let mut detached: Vec<(String, String, &'static str)> = Vec::new();
    // Declared detaches whose name was not attached directly: (node, name).
    let mut not_direct: Vec<(String, String)> = Vec::new();
    // The cause a staged detach removed, so a later staged attach of the
    // same (name, node) withdraws that detach (PR 16 review, INV-9).
    let mut withdrawn: Vec<(String, String, String)> = Vec::new();
    // Composition-scoped staging (§32.x 1b-skill-apply): an entry applies to
    // the composition it names, or — without one (an earlier kit) — to the
    // composition this overlay is for.
    let mut staged: Vec<&Value> = staging
        .iter()
        .filter(|e| e["composition"].is_null() || e["composition"] == key)
        .collect();
    af_core::sort::by_key(&mut staged, |e| e["seq"].as_u64().unwrap_or(0));
    set.staged_seq_max = staged.last().and_then(|e| e["seq"].as_u64());
    for e in &staged {
        let (Some(name), Some(node)) = (e["name"].as_str(), e["node"].as_str()) else {
            continue;
        };
        let seq = e["seq"].as_u64().unwrap_or(0);
        let list = direct.entry(node.to_owned()).or_default();
        match e["op"].as_str() {
            Some("attach" | "add") => {
                if let Some(i) = withdrawn
                    .iter()
                    .position(|(n, nm, _)| n == node && nm == name)
                {
                    let (_, _, cause) = withdrawn.remove(i);
                    detached.retain(|(n, nm, o)| !(n == node && nm == name && *o == "staging"));
                    list.push((name.to_owned(), cause));
                } else if list.iter().any(|(n, _)| n == name) {
                    set.warnings.push(finding(
                        "W-S7",
                        format!(
                            "staged seq {seq}: {name:?} is already attached to {node:?} (no change)"
                        ),
                    ));
                } else {
                    list.push((name.to_owned(), "attached:local".to_owned()));
                }
            }
            Some("detach") => {
                if let Some(i) = list.iter().position(|(n, _)| n == name) {
                    let (_, cause) = list.remove(i);
                    detached.push((node.to_owned(), name.to_owned(), "staging"));
                    withdrawn.push((node.to_owned(), name.to_owned(), cause));
                } else {
                    set.warnings.push(finding(
                        "W-S7",
                        format!(
                            "staged seq {seq}: {name:?} is not attached to {node:?} (no change)"
                        ),
                    ));
                }
            }
            _ => {}
        }
    }
    for (node, names) in layer(
        decls
            .skills_local
            .as_ref()
            .map(|l| l["detach"][key].clone())
            .as_ref(),
    ) {
        // Every declared detach is recorded, attached directly or not: one
        // naming a dependency-only skill is checked against the expanded
        // closure below (V25), never silently re-attached (PR #27 review).
        for name in names {
            let removed = direct.get_mut(&node).is_some_and(|list| {
                let before = list.len();
                list.retain(|(n, _)| *n != name);
                list.len() != before
            });
            if !removed {
                not_direct.push((node.clone(), name.clone()));
            }
            detached.push((node.clone(), name.clone(), "skills.local.yaml"));
        }
    }
    direct.retain(|_, list| !list.is_empty());

    // Locked names: the team's `lock: true` and their dependency closure.
    let mut locked: Vec<String> = team_skills(decls)
        .iter()
        .filter(|s| s["lock"].as_bool().unwrap_or(false))
        .filter_map(|s| s["name"].as_str().map(str::to_owned))
        .collect();
    let mut cursor = 0;
    let mut scratch = Vec::new();
    while cursor < locked.len() {
        let name = locked[cursor].clone();
        cursor += 1;
        if let Ok(s) = resolve(leader, decls, staging, &name, true, &mut scratch)
            .or_else(|_| resolve(leader, decls, staging, &name, false, &mut scratch))
        {
            for dep in s.requires {
                if !locked.contains(&dep) {
                    locked.push(dep);
                }
            }
        }
    }

    // Resolve every name the overlay and the closures reach.
    let mut failed: Vec<String> = Vec::new();
    let mut get = |set: &mut Set, name: &str| -> Option<Vec<String>> {
        if let Some(s) = set.skills.get(name) {
            return Some(s.requires.clone());
        }
        if failed.iter().any(|f| f == name) {
            return None;
        }
        let lock = locked.iter().any(|l| l == name);
        match resolve(leader, decls, staging, name, lock, &mut set.warnings) {
            Ok(s) => {
                let req = s.requires.clone();
                set.skills.insert(name.to_owned(), s);
                Some(req)
            }
            Err(f) => {
                set.errors.push(f);
                failed.push(name.to_owned());
                None
            }
        }
    };
    for (node, list) in &direct {
        let mut out: Vec<(String, String)> = Vec::new();
        let mut node_skipped: Vec<(String, String)> = Vec::new();
        for (root, cause) in list {
            let Some(root_requires) = get(&mut set, root) else {
                out.push((root.clone(), cause.clone()));
                continue;
            };
            if let Some(skip_ctx) = ctx
                && let Some(reason) = set
                    .skills
                    .get(root)
                    .and_then(|s| s.skip_when.matches(skip_ctx))
            {
                if !node_skipped.iter().any(|(n, _)| n == root) {
                    node_skipped.push((root.clone(), reason));
                }
                continue;
            }
            if !out.iter().any(|(n, _)| n == root) {
                out.push((root.clone(), cause.clone()));
            }
            struct WalkCx<'a> {
                set: &'a mut Set,
                get: &'a mut dyn FnMut(&mut Set, &str) -> Option<Vec<String>>,
                ctx: Option<&'a SkipContext>,
                root: &'a str,
                path: Vec<String>,
                out: &'a mut Vec<(String, String)>,
                skipped: &'a mut Vec<(String, String)>,
            }
            fn walk(w: &mut WalkCx<'_>, requires: Vec<String>) {
                for dep in requires {
                    if w.path.contains(&dep) {
                        continue;
                    }
                    let dep_requires = (w.get)(w.set, &dep);
                    if let Some(skip_ctx) = w.ctx
                        && let Some(reason) = w
                            .set
                            .skills
                            .get(&dep)
                            .and_then(|s| s.skip_when.matches(skip_ctx))
                    {
                        if !w.skipped.iter().any(|(n, _)| n == &dep) {
                            w.skipped.push((dep.clone(), reason));
                        }
                        continue;
                    }
                    if !w.out.iter().any(|(n, _)| *n == dep) {
                        w.out
                            .push((dep.clone(), format!("dependency_of:{}", w.root)));
                    }
                    if let Some(next_req) = dep_requires {
                        w.path.push(dep.clone());
                        walk(w, next_req);
                        w.path.pop();
                    }
                }
            }
            let mut walk_cx = WalkCx {
                set: &mut set,
                get: &mut get,
                ctx,
                root,
                path: vec![root.clone()],
                out: &mut out,
                skipped: &mut node_skipped,
            };
            walk(&mut walk_cx, root_requires);
        }
        if !out.is_empty() {
            set.nodes.insert(node.clone(), out);
        }
        if !node_skipped.is_empty() {
            set.skipped.insert(node.clone(), node_skipped);
        }
    }
    if ctx.is_some() {
        let active: std::collections::BTreeSet<String> =
            af_core::sort::btree_set(set.nodes.values().flatten().map(|(n, _)| n.clone()));
        set.skills.retain(|n, _| active.contains(n));
    }
    set.errors.dedup();

    // Detach rules (r1 §2.3 (b)·(c), local_detach).
    for (node, name, origin) in &detached {
        // A declared detach of a name that is neither attached directly nor
        // reached by the closure changes nothing.
        if not_direct.iter().any(|(n, nm)| n == node && nm == name)
            && !set
                .nodes
                .get(node)
                .is_some_and(|l| l.iter().any(|(n, _)| n == name))
        {
            continue;
        }
        if locked.iter().any(|l| l == name) {
            set.errors.push(finding(
                "V25",
                format!(
                    "{origin}: {name:?} is locked by the team (`lock`, or a dependency of a locked skill) and cannot be detached from {node:?}"
                ),
            ));
            continue;
        }
        let team_attached = layer(team_attach.as_ref())
            .iter()
            .any(|(n, names)| n == node && names.iter().any(|x| x == name));
        if team_attached && local_detach_refused {
            set.errors.push(finding(
                "V25",
                format!(
                    "{origin}: the team's policy_envelope.skills.local_detach is refuse; {name:?} stays attached to {node:?}"
                ),
            ));
            continue;
        }
        if let Some(list) = set.nodes.get(node)
            && let Some((_, cause)) = list.iter().find(|(n, _)| n == name)
        {
            let requirer = cause.strip_prefix("dependency_of:").unwrap_or(cause);
            // §33.9: a personal detach the closure would re-attach refuses
            // `start` as `skill_dependency`.
            set.errors.push(refusing(
                "V25",
                "skill_dependency",
                format!(
                    "{origin}: {name:?} is a dependency of {requirer:?} on {node:?} — detach {requirer:?} too or change its requires_skills"
                ),
            ));
        }
    }

    // Budget (V24).
    for s in set.skills.values() {
        if s.injected_bytes() > set.per_skill {
            set.errors.push(finding(
                "V24",
                format!(
                    "skill {:?} injects {} bytes, over per_skill {} (policy_envelope.skills.max_bytes.per_skill)",
                    s.name,
                    s.injected_bytes(),
                    set.per_skill
                ),
            ));
        }
    }
    for (node, used) in set.budget() {
        if used > set.per_node {
            set.warnings.push(finding(
                "V24",
                format!(
                    "node {node:?} injects {used} bytes, over per_node {} (recorded; render.emitted.budget.over)",
                    set.per_node
                ),
            ));
        }
    }
    set
}

pub(crate) const REMOVING: &str = "제거 중(중단됨)";

pub(crate) fn user_tier_summary(decls: &Decls) -> Value {
    if let Some(why) = &decls.user_unavailable {
        return json!({"unavailable": why});
    }
    let (Some(root), Some(view)) = (&decls.user_root, &decls.user_view) else {
        return json!({"available": true, "managed": 0, "excluded": [], "removing": []});
    };
    let mut managed = 0usize;
    let mut excluded: Vec<Value> = Vec::new();
    let mut names: Vec<String> = std::fs::read_dir(root.join(USER_DIR))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .filter(|n| af_decl::schema::is_name(n))
        .collect();
    af_core::sort::ord(&mut names);
    for name in names {
        let reason = match view.classify(&name) {
            Class::Placement => continue,
            Class::Managed(_) => {
                managed += 1;
                continue;
            }
            Class::Unlisted(_) => "untrusted_signer",
            Class::TreeMismatch => "tree_mismatch",
            Class::RecordUnreadable => "record_unreadable",
        };
        excluded.push(json!({"name": name, "reason": reason}));
    }
    let removing: Vec<Value> = view
        .removing()
        .into_iter()
        .map(|name| json!({"name": name, "state": REMOVING}))
        .collect();
    json!({"available": true, "managed": managed, "excluded": excluded, "removing": removing})
}

/// Every registered skill directory and declaration name (for `list`):
/// `(name, tier, path|None)` — placement, `skills.local.yaml`, staged
/// `add`s and the team's declarations.
pub fn registered(
    leader: &Path,
    decls: &Decls,
    staging: &[Value],
) -> Vec<(String, String, Option<String>)> {
    let mut out: Vec<(String, String, Option<String>)> = Vec::new();
    let mut push = |name: String, tier: &str, path: Option<String>| {
        if !out.iter().any(|(n, _, _)| *n == name) {
            out.push((name, tier.to_owned(), path));
        }
    };
    for s in team_skills(decls) {
        if let Some(name) = s["name"].as_str() {
            let tier = match s["source"].as_str() {
                Some("kit") => "kit",
                Some("repo") => "project",
                _ => "team",
            };
            let path = if tier == "team" {
                Some(format!("{}/{name}", af_install::skill_source::MATERIAL_DIR))
            } else {
                s["path"].as_str().map(str::to_owned)
            };
            push(name.to_owned(), tier, path);
        }
    }
    if let Some(l) = &decls.skills_local {
        for s in l["skills"].as_array().into_iter().flatten() {
            if let Some(name) = s["name"].as_str() {
                push(
                    name.to_owned(),
                    "local",
                    s["path"].as_str().map(str::to_owned),
                );
            }
        }
    }
    for e in staging.iter().filter(|e| e["op"] == "add") {
        if let (Some(name), Some(path)) = (e["name"].as_str(), e["path"].as_str()) {
            push(name.to_owned(), "local", Some(path.to_owned()));
        }
    }
    let user = decls.user_root.as_ref().map(|u| u.join(USER_DIR));
    let dirs = [
        ("local", leader.join(LOCAL_DIR), LOCAL_DIR),
        ("project", leader.join(PROJECT_DIR), PROJECT_DIR),
    ];
    for (tier, path, dir) in dirs.into_iter().chain(user.map(|u| ("user", u, USER_DIR))) {
        let Ok(entries) = std::fs::read_dir(&path) else {
            continue;
        };
        let mut names: Vec<String> = entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| e.file_name().to_str().map(str::to_owned))
            .filter(|n| af_decl::schema::is_name(n))
            .collect();
        af_core::sort::ord(&mut names);
        for name in names {
            let rel = format!("{dir}/{name}");
            push(name, tier, Some(rel));
        }
    }
    out
}

pub(crate) enum ReleaseProblem {
    Format(String),
    Budget(String),
}

pub(crate) fn release_problem(
    name: &str,
    tree: &af_install::skill_source::Tree,
) -> Result<(), ReleaseProblem> {
    let (body, _, inject, _, _) =
        injected_tree(name, None, tree, true).map_err(|f| ReleaseProblem::Format(f.message))?;
    let text = std::str::from_utf8(&body).map_err(|e| ReleaseProblem::Format(e.to_string()))?;
    if let Some(front) = af_install::frontmatter::parse_frontmatter(text)
        .map_err(|e| ReleaseProblem::Format(format!("SKILL.md frontmatter does not read ({e})")))?
        && let Some(declared) = front.get("name")
        && declared != name
    {
        return Err(ReleaseProblem::Format(format!(
            "SKILL.md frontmatter name {declared:?} is not {name:?}"
        )));
    }
    let injected = body.len() + inject.iter().map(|(_, b)| b.len()).sum::<usize>();
    if injected as u64 > PER_SKILL_DEFAULT {
        return Err(ReleaseProblem::Budget(format!(
            "V24: the injected bytes ({injected}) are over the {PER_SKILL_DEFAULT}-byte per-skill budget"
        )));
    }
    let mut count = 0usize;
    let mut total = 0usize;
    for (path, bytes) in tree {
        if path == "SKILL.md" || path == "manifest.yaml" || inject.iter().any(|(p, _)| p == path) {
            continue;
        }
        if let Some((_, why)) = companion_problem(bytes, count, total) {
            return Err(ReleaseProblem::Budget(format!(
                "companion file {path} {why} — `start` would skip it"
            )));
        }
        count += 1;
        total += bytes.len();
    }
    Ok(())
}

/// Companion-file limits of an index-form skill (§32.x `feat/1b-skill-index`).
pub const COMPANION_MAX_FILE: usize = 256 * 1024;
pub const COMPANION_MAX_COUNT: usize = 64;
pub const COMPANION_MAX_TOTAL: usize = 1024 * 1024;

/// The companion files of `skill` — every regular file of its directory
/// beyond SKILL.md, `manifest.yaml` and the inject files, sorted by path —
/// and the ones left out with their reason (§32.x `feat/1b-skill-index`).
/// Symlinks and `.git` are never followed; each file is read through
/// [`read_under`]. Embedded `kit` skills enumerate `references/**`,
/// `scripts/**`, and `assets/**` from `af_install::asset_paths()` under the
/// exact same size and plain-text guards.
pub type Companions = (Vec<(String, Vec<u8>)>, Vec<(String, String)>);

fn companion_problem(
    bytes: &[u8],
    kept_count: usize,
    total: usize,
) -> Option<(&'static str, &'static str)> {
    if bytes.len() > COMPANION_MAX_FILE {
        Some(("too_large", "is over the 256 KiB companion file limit"))
    } else if text_problem(bytes).is_some() {
        Some(("not_text", "is not plain UTF-8 text"))
    } else if kept_count >= COMPANION_MAX_COUNT {
        Some(("too_many", "is past the 64 companion file limit"))
    } else if total + bytes.len() > COMPANION_MAX_TOTAL {
        Some(("total_too_large", "is past the 1 MiB companion total limit"))
    } else {
        None
    }
}

fn collect_companion(
    path: String,
    bytes: Option<Vec<u8>>,
    total: &mut usize,
    kept: &mut Vec<(String, Vec<u8>)>,
    skipped: &mut Vec<(String, String)>,
) {
    match bytes {
        Some(bytes) => match companion_problem(&bytes, kept.len(), *total) {
            Some((reason, _)) => skipped.push((path, reason.to_owned())),
            None => {
                *total += bytes.len();
                kept.push((path, bytes));
            }
        },
        None => skipped.push((path, "unreadable".to_owned())),
    }
}

fn is_kit_companion_path(path: &str) -> bool {
    ["references/", "scripts/", "assets/"]
        .iter()
        .any(|prefix| path.len() > prefix.len() && path.starts_with(prefix))
}

fn kit_companions(skill: &Skill) -> Companions {
    let mut kept = Vec::new();
    let mut skipped = Vec::new();
    let mut total = 0usize;
    let prefix = format!("skills/{}/", skill.name);
    for asset in af_install::asset_paths() {
        let Some(path) = asset.strip_prefix(&prefix) else {
            continue;
        };
        if path == "SKILL.md"
            || path == "manifest.yaml"
            || !is_kit_companion_path(path)
            || skill.inject.iter().any(|(p, _)| p == path)
        {
            continue;
        }
        let bytes = af_install::asset_bytes(&asset).map(<[u8]>::to_vec);
        collect_companion(path.to_owned(), bytes, &mut total, &mut kept, &mut skipped);
    }
    (kept, skipped)
}

pub fn companions_with_root(leader: &Path, user_root: Option<&Path>, skill: &Skill) -> Companions {
    if skill.tier == "kit" {
        return kit_companions(skill);
    }
    let mut kept = Vec::new();
    let mut skipped = Vec::new();
    let Some(rel) = skill.path.as_deref() else {
        return (kept, skipped);
    };
    let root = if skill.tier == "user" {
        let Some(user) = user_root else {
            return (kept, skipped);
        };
        user
    } else {
        leader
    };
    let mut found = Vec::new();
    let mut stack = vec![String::new()];
    while let Some(sub) = stack.pop() {
        let dir = if sub.is_empty() {
            root.join(rel)
        } else {
            root.join(rel).join(&sub)
        };
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let path = if sub.is_empty() {
                name.clone()
            } else {
                format!("{sub}/{name}")
            };
            let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                skipped.push((path, "symlink".to_owned()));
            } else if meta.is_dir() {
                if name != ".git" {
                    stack.push(path);
                }
            } else if meta.is_file() {
                found.push(path);
            }
        }
    }
    af_core::sort::ord(&mut found);
    af_core::sort::ord(&mut skipped);
    let mut total = 0usize;
    for path in found {
        if path == "SKILL.md"
            || path == "manifest.yaml"
            || skill.inject.iter().any(|(p, _)| *p == path)
        {
            continue;
        }
        let bytes = read_under(root, &format!("{rel}/{path}")).ok().flatten();
        collect_companion(path, bytes, &mut total, &mut kept, &mut skipped);
    }
    (kept, skipped)
}

#[cfg(test)]
mod s3_skip_when_tests {
    use super::*;

    fn write_skill(root: &Path, name: &str, body: &str, manifest: Option<&str>) {
        let dir = root.join(PROJECT_DIR).join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), body).unwrap();
        if let Some(m) = manifest {
            std::fs::write(dir.join("manifest.yaml"), m).unwrap();
        }
    }

    fn decls_with_team(root: &Path, team_yaml: &str) -> Decls {
        let dir = root.join(".agent-flow");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("team.yaml"), team_yaml).unwrap();
        let common = root.join(".git");
        std::fs::create_dir_all(&common).unwrap();
        crate::start::declarations_at(root, &common).unwrap()
    }

    #[test]
    fn skip_when_filters_architecture_and_doc_and_general_modes_deterministically() {
        let tmp = std::env::temp_dir().join(format!(
            "af-s3-skip-when-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        write_skill(
            &tmp,
            "clean-architecture-core",
            "# Clean Arch\n",
            Some(
                "name: clean-architecture-core\nskip_when:\n  mode: [doc, general]\n  architecture: [none, custom, compiler]\n",
            ),
        );
        write_skill(
            &tmp,
            "ddd-architecture",
            "# DDD\n",
            Some(
                "name: ddd-architecture\nskip_when:\n  mode: [doc, general]\n  architecture: [none, custom, compiler]\n",
            ),
        );
        write_skill(
            &tmp,
            "app-shell-error-contract",
            "# AppShell\n",
            Some(
                "name: app-shell-error-contract\nskip_when:\n  mode: [doc, general]\n  architecture: [none, compiler, cli, library]\n",
            ),
        );
        write_skill(
            &tmp,
            "ideation-partner",
            "# Ideation Partner\n",
            Some("name: ideation-partner\n"),
        );
        write_skill(
            &tmp,
            "domain-modeling",
            "# Domain Modeling\n",
            Some("name: domain-modeling\n"),
        );

        let team_yaml = "\
schema: 1
architecture: compiler
skills:
  - {name: clean-architecture-core, source: repo, path: .agent-flow/project-skills/clean-architecture-core}
  - {name: ddd-architecture, source: repo, path: .agent-flow/project-skills/ddd-architecture}
  - {name: app-shell-error-contract, source: repo, path: .agent-flow/project-skills/app-shell-error-contract}
  - {name: ideation-partner, source: repo, path: .agent-flow/project-skills/ideation-partner}
  - {name: domain-modeling, source: repo, path: .agent-flow/project-skills/domain-modeling}
attach:
  core-stage1@1:
    work: [clean-architecture-core, ddd-architecture, app-shell-error-contract, ideation-partner, domain-modeling]
";
        let decls = decls_with_team(&tmp, team_yaml);

        // 1. Compiler architecture skips all 3 app/clean/ddd skills in code mode.
        let compiler_ctx = SkipContext {
            mode: "code".to_owned(),
            architecture: Some("compiler".to_owned()),
            stacks: vec!["rust".to_owned()],
        };
        let set_compiler =
            overlay_with_context(&tmp, &decls, &[], "core-stage1@1", Some(&compiler_ctx));
        assert!(set_compiler.errors.is_empty(), "{:?}", set_compiler.errors);
        let active_names: Vec<&str> = set_compiler.nodes["work"]
            .iter()
            .map(|(n, _)| n.as_str())
            .collect();
        assert_eq!(active_names, vec!["ideation-partner", "domain-modeling"]);
        assert_eq!(
            set_compiler.skipped["work"],
            vec![
                (
                    "clean-architecture-core".to_owned(),
                    "architecture:compiler".to_owned()
                ),
                (
                    "ddd-architecture".to_owned(),
                    "architecture:compiler".to_owned()
                ),
                (
                    "app-shell-error-contract".to_owned(),
                    "architecture:compiler".to_owned()
                ),
            ]
        );

        // 2. Doc & general modes deterministically skip coding/arch skills while keeping ideation-partner & domain-modeling.
        for mode in ["doc", "general"] {
            let ctx = SkipContext {
                mode: mode.to_owned(),
                architecture: Some("clean".to_owned()),
                stacks: Vec::new(),
            };
            let set_m = overlay_with_context(&tmp, &decls, &[], "core-stage1@1", Some(&ctx));
            assert!(set_m.errors.is_empty(), "{:?}", set_m.errors);
            let names: Vec<&str> = set_m.nodes["work"]
                .iter()
                .map(|(n, _)| n.as_str())
                .collect();
            assert_eq!(
                names,
                vec!["ideation-partner", "domain-modeling"],
                "mode={mode}"
            );
            assert_eq!(
                set_m.skipped["work"],
                vec![
                    ("clean-architecture-core".to_owned(), format!("mode:{mode}")),
                    ("ddd-architecture".to_owned(), format!("mode:{mode}")),
                    (
                        "app-shell-error-contract".to_owned(),
                        format!("mode:{mode}")
                    ),
                ],
                "mode={mode}"
            );
        }

        // 3. Clean architecture + code mode keeps all 5 skills with zero skipped.
        let clean_ctx = SkipContext {
            mode: "code".to_owned(),
            architecture: Some("clean".to_owned()),
            stacks: vec!["android".to_owned()],
        };
        let set_clean = overlay_with_context(&tmp, &decls, &[], "core-stage1@1", Some(&clean_ctx));
        assert!(set_clean.errors.is_empty(), "{:?}", set_clean.errors);
        assert_eq!(set_clean.nodes["work"].len(), 5);
        assert!(set_clean.skipped.is_empty());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn real_embedded_core_kit_skills_skip_on_doc_general_and_compiler_architecture() {
        let tmp = std::env::temp_dir().join(format!(
            "af-s3-real-kit-skip-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let team_yaml = "\
schema: 1
architecture: compiler
skills:
  - {name: clean-architecture-core, source: kit}
  - {name: ddd-architecture, source: kit}
  - {name: app-shell-error-contract, source: kit}
  - {name: code-generation-discipline, source: kit}
  - {name: ideation-partner, source: kit}
  - {name: domain-modeling, source: kit}
attach:
  core-stage1@1:
    work: [clean-architecture-core, ddd-architecture, app-shell-error-contract, code-generation-discipline, ideation-partner, domain-modeling]
";
        let decls = decls_with_team(&tmp, team_yaml);

        for mode in ["doc", "general"] {
            let ctx = SkipContext {
                mode: mode.to_owned(),
                architecture: Some("clean".to_owned()),
                stacks: Vec::new(),
            };
            let set = overlay_with_context(&tmp, &decls, &[], "core-stage1@1", Some(&ctx));
            assert!(set.errors.is_empty(), "mode={mode}: {:?}", set.errors);
            let kept: Vec<&str> = set.nodes["work"].iter().map(|(n, _)| n.as_str()).collect();
            assert_eq!(
                kept,
                vec!["ideation-partner", "domain-modeling"],
                "mode={mode}"
            );
            assert_eq!(
                set.skipped["work"],
                vec![
                    ("clean-architecture-core".to_owned(), format!("mode:{mode}")),
                    ("ddd-architecture".to_owned(), format!("mode:{mode}")),
                    (
                        "app-shell-error-contract".to_owned(),
                        format!("mode:{mode}")
                    ),
                    (
                        "code-generation-discipline".to_owned(),
                        format!("mode:{mode}")
                    ),
                ],
                "mode={mode}"
            );
        }

        let compiler_ctx = SkipContext {
            mode: "code".to_owned(),
            architecture: Some("compiler".to_owned()),
            stacks: Vec::new(),
        };
        let set_c = overlay_with_context(&tmp, &decls, &[], "core-stage1@1", Some(&compiler_ctx));
        assert!(set_c.errors.is_empty(), "{:?}", set_c.errors);
        let kept_c: Vec<&str> = set_c.nodes["work"]
            .iter()
            .map(|(n, _)| n.as_str())
            .collect();
        assert_eq!(
            kept_c,
            vec![
                "code-generation-discipline",
                "ideation-partner",
                "domain-modeling"
            ]
        );
        assert_eq!(
            set_c.skipped["work"],
            vec![
                (
                    "clean-architecture-core".to_owned(),
                    "architecture:compiler".to_owned()
                ),
                (
                    "ddd-architecture".to_owned(),
                    "architecture:compiler".to_owned()
                ),
                (
                    "app-shell-error-contract".to_owned(),
                    "architecture:compiler".to_owned()
                ),
            ]
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
