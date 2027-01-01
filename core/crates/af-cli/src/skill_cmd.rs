//! `af skill attach|detach|add|list|show|check` (design §6 `skill`, §11 R14;
//! skill-sources r1 §3.1·§5·§8; §20.2 PR 16).
//!
//! * `attach <name> --node <path> [--composition <id@ver>] [--local]
//!   [--dry-run]`, `detach …` and `add <path> [<path> …] [--node <path>]
//!   [--dry-run]` are the staging layer: one `SkillChange` (ops, warnings,
//!   errors, the resolved node sets, budget and treatment before/after, a one-line
//!   preview) computed on the declaration digest it previews; without
//!   `--dry-run` its entries are appended to
//!   `<common>/agent-flow/skills-staging.json` in one CAS. Nothing else is
//!   written — not the leader, not the installation, not a run — and nothing
//!   is fetched. A change that adds an error the next `start` would refuse
//!   with (V22–V26) is refused here, rc 2, nothing written. Several paths
//!   (skill-sources §16): every subject is checked, any error refuses the
//!   whole command, and the entries go in one CAS in argument order.
//! * `list [--node <path>] [--composition <id@ver>] [--run <id>] [--json]`,
//!   `show <name>`, `check [--composition <id@ver>]` read the declarations
//!   with the resolver `start` runs (`crate::skillset`); `list --run` reads
//!   that run's pin and `render.emitted` only (never re-resolved). They write
//!   nothing. `list --all` adds the host observation (§32.x
//!   `feat/1b-skill-apply`).
//! * `apply [--drop <seq>]` and `remove <name> [--detach]` are the
//!   application layer (install grade): `crate::skill_apply`.
//!
//! The status card line (`card`) is a function of a run's pin and ledger
//! facts only (plus the pending staging count the caller passes).

use std::path::{Path, PathBuf};

use af_core::ledger::Record;
use af_core::record::{BundlePinned, Payload};
use af_decl::DeclError;
use af_decl::staging::{self, AppendError, Kind};
use serde_json::{Map, Value, json};

use crate::skillset::{self, Finding, Set};
use crate::start::{self, Decls};
use crate::store::RunDir;
use crate::{principal, runsel};

pub const USAGE: &str = "usage: af skill attach|detach <name> --node <path> [--composition <id@ver>] \
                         [--local] [--dry-run] | af skill add <path> [<path> …] [--node <path>] [--dry-run] \
                         | af skill add <name>@<source> [<name>@<source> …] [--path <dir> (one subject)] [--node <path>] [--dry-run] \
                         | af skill import --from-host <name> [--user] [--dry-run] \
                         | af skill source add <id> --kind git|tarball|path --url <url> [--ref <ref>] [--sha256 <hex>] [--dry-run] \
                         | af skill source remove <id> [--dry-run] | af skill source list [--json] \
                         | af skill sync [--refresh] [--dry-run] | af skill update <name>|--all [--to <ref>] [--dry-run] \
                         | af skill search <term> [--json] | af skill search --names [<prefix>]|--nodes \
                         | af skill completion bash|zsh | af skill (TTY picker) \
                         | af skill apply [--composition <id@ver>] [--drop <seq>] [--dry-run] \
                         | af skill remove <name> [--detach] [--dry-run] \
                         | af skill user put <name> --from <dir> --signature <file> | af skill user remove <name> \
                         | af skill user trust-key add <file> | remove <key id> | list [--json] \
                         | af skill list [--node <path>] [--composition <id@ver>] [--run <uuidv7>] [--all] [--json] \
                         | af skill show <name> | af skill check [--composition <id@ver>] \
                         | af skill mcp (--run <uuidv7> | --worktree <int-<run>|path> | --pin-manifest <path>)";

type Outcome = Result<(String, u8), (String, u8)>;

pub(crate) fn line(v: &Value) -> String {
    let mut s = serde_json::to_string(v).expect("serialises");
    s.push('\n');
    s
}

fn usage(why: impl std::fmt::Display) -> (String, u8) {
    (format!("skill: {why}\n{USAGE}"), 2)
}

// --- arguments ------------------------------------------------------------------------------

#[derive(Debug, PartialEq, Eq)]
pub enum Verb {
    Attach {
        name: String,
        node: String,
        composition: Option<String>,
        local: bool,
        dry_run: bool,
        detach: bool,
    },
    /// `add <path> [<path> …]`: the subjects in argument order, one skill
    /// name (a path's last component) once (skill-sources §16.3).
    Add {
        paths: Vec<String>,
        node: Option<String>,
        dry_run: bool,
    },
    /// Copy-promote a user-global host skill (`~/.agents/skills/<name>` or
    /// `~/.claude/skills/<name>`) through `safe_tree` into local or user tier.
    Import {
        from_host: String,
        user: bool,
        dry_run: bool,
    },
    List {
        node: Option<String>,
        composition: Option<String>,
        run: Option<String>,
        all: bool,
        json: bool,
    },
    /// The application layer (`apply`, `remove`; §32.x 1b-skill-apply).
    Apply(crate::skill_apply::Verb),
    Show {
        name: String,
    },
    Check {
        composition: Option<String>,
    },
    /// Team sources, sync/update, search, completion, the picker (§32.x
    /// `feat/1b-skill-sources`).
    Source(crate::skill_source::Verb),
    Preset(crate::playbook::PresetVerb),
    /// `user put|remove|trust-key …` (§32.x `feat/178-managed-user-skills`).
    User(crate::skill_user::Verb),
    Mcp(crate::skill_mcp::Opts),
    Help,
}

/// A free string the staging layer would store: never a secret-shaped one
/// (§5·§13(d)) — the error names the argument, never the text.
fn clean(what: &str, value: &str) -> Result<(), String> {
    match af_core::secret::secret_shaped(value) {
        Some(_) => Err(format!(
            "{what} is secret-shaped (value not shown); nothing was staged"
        )),
        None => Ok(()),
    }
}

fn name_arg(value: &str) -> Result<String, String> {
    clean("the skill name", value)?;
    if af_decl::schema::is_name(value) {
        Ok(value.to_owned())
    } else {
        Err(format!(
            "a skill name must match [a-z0-9-]{{1,64}}, got {value:?}"
        ))
    }
}

fn node_arg(value: &str) -> Result<String, String> {
    clean("--node", value)?;
    if af_decl::skills::is_node_path(value) {
        Ok(value.to_owned())
    } else {
        Err(format!("--node takes a node path, got {value:?}"))
    }
}

fn composition_arg(value: &str) -> Result<String, String> {
    clean("--composition", value)?;
    let ok = value.split_once('@').is_some_and(|(id, v)| {
        af_decl::schema::is_name(id)
            && !v.is_empty()
            && !v.starts_with('0')
            && v.bytes().all(|b| b.is_ascii_digit())
    });
    if ok {
        Ok(value.to_owned())
    } else {
        Err(format!("--composition takes <id>@<version>, got {value:?}"))
    }
}

/// Exact options, each at most once, no abbreviation.
const HELP_VALUE_FLAGS: &[&str] = &[
    "--node",
    "--composition",
    "--from-host",
    "--path",
    "--run",
    "--kind",
    "--url",
    "--ref",
    "--sha256",
    "--to",
    "--drop",
    "--project",
    "--worktree",
    "--pin-manifest",
];

pub fn is_help_args(args: &[String]) -> bool {
    matches!(args.first().map(String::as_str), Some("help"))
        || matches!(
            args.get(..2),
            Some([a, b]) if a == "source" && b == "help"
        )
        || crate::has_help_flag(args, HELP_VALUE_FLAGS)
}

pub fn parse(args: &[String]) -> Result<Verb, String> {
    if is_help_args(args) {
        return Ok(Verb::Help);
    }
    let Some((verb, rest)) = args.split_first() else {
        // `af skill` alone: the TTY picker (refuses without a terminal).
        return Ok(Verb::Source(crate::skill_source::Verb::Pick));
    };
    if matches!(
        verb.as_str(),
        "source" | "sync" | "update" | "search" | "completion"
    ) {
        return crate::skill_source::parse(verb, rest).map(Verb::Source);
    }
    if verb == "user" {
        return crate::skill_user::parse(rest).map(Verb::User);
    }
    if verb == "mcp" {
        return crate::skill_mcp::parse(rest).map(Verb::Mcp);
    }
    if verb == "add" {
        // Subjects first, then options (skill-sources §16.3); the first
        // subject decides the form and a subject of the other form is usage.
        let count = rest.iter().take_while(|a| !a.starts_with('-')).count();
        let (subjects, options) = rest.split_at(count);
        return match subjects.first() {
            Some(first) if crate::skill_source::split_from(first).is_some() => {
                crate::skill_source::parse_add_from(subjects, options).map(Verb::Source)
            }
            _ => add_paths(subjects, options),
        };
    }
    let mut it = rest.iter();
    let value = |it: &mut std::slice::Iter<'_, String>, flag: &str| -> Result<String, String> {
        it.next()
            .cloned()
            .ok_or_else(|| format!("{flag} needs a value"))
    };
    match verb.as_str() {
        "attach" | "detach" => {
            let name = match it.next() {
                Some(n) if !n.starts_with('-') => name_arg(n)?,
                _ => return Err(format!("{verb} needs a skill name")),
            };
            let (mut node, mut composition, mut local, mut dry_run) = (None, None, false, false);
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--node" if node.is_none() => node = Some(node_arg(&value(&mut it, a)?)?),
                    "--composition" if composition.is_none() => {
                        composition = Some(composition_arg(&value(&mut it, a)?)?);
                    }
                    "--local" if !local => local = true,
                    "--dry-run" if !dry_run => dry_run = true,
                    other => return Err(format!("unexpected argument {other:?}")),
                }
            }
            Ok(Verb::Attach {
                name,
                node: node.ok_or_else(|| format!("{verb} needs --node <path>"))?,
                composition,
                local,
                dry_run,
                detach: verb == "detach",
            })
        }
        "apply" => {
            let (mut composition, mut drop, mut dry_run) = (None, None, false);
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--composition" if composition.is_none() => {
                        composition = Some(composition_arg(&value(&mut it, a)?)?);
                    }
                    "--drop" if drop.is_none() => {
                        let seq = value(&mut it, a)?;
                        drop = Some(
                            seq.parse::<u64>()
                                .ok()
                                .filter(|n| *n >= 1 && !seq.starts_with('0'))
                                .ok_or_else(|| {
                                    format!("--drop takes a staged seq (1, 2, …), got {seq:?}")
                                })?,
                        );
                    }
                    "--dry-run" if !dry_run => dry_run = true,
                    other => return Err(format!("unexpected argument {other:?}")),
                }
            }
            Ok(Verb::Apply(crate::skill_apply::Verb::Apply {
                composition,
                drop,
                dry_run,
            }))
        }
        "remove" => {
            let name = match it.next() {
                Some(n) if !n.starts_with('-') => name_arg(n)?,
                _ => return Err("remove needs a skill name".to_owned()),
            };
            let (mut detach, mut dry_run) = (false, false);
            for a in it {
                match a.as_str() {
                    "--detach" if !detach => detach = true,
                    "--dry-run" if !dry_run => dry_run = true,
                    other => return Err(format!("unexpected argument {other:?}")),
                }
            }
            Ok(Verb::Apply(crate::skill_apply::Verb::Remove {
                name,
                detach,
                dry_run,
            }))
        }
        "import" => {
            let (mut from_host, mut user, mut dry_run) = (None, false, false);
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--from-host" if from_host.is_none() => {
                        from_host = Some(name_arg(&value(&mut it, a)?)?);
                    }
                    "--user" if !user => user = true,
                    "--dry-run" if !dry_run => dry_run = true,
                    other => return Err(format!("unexpected argument {other:?}")),
                }
            }
            Ok(Verb::Import {
                from_host: from_host.ok_or_else(|| "import needs --from-host <name>".to_owned())?,
                user,
                dry_run,
            })
        }
        "list" => {
            let (mut node, mut composition, mut run, mut all, mut json) =
                (None, None, None, false, false);
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--json" if !json => json = true,
                    "--all" if !all => all = true,
                    "--node" if node.is_none() => node = Some(node_arg(&value(&mut it, a)?)?),
                    "--composition" if composition.is_none() => {
                        composition = Some(composition_arg(&value(&mut it, a)?)?);
                    }
                    "--run" if run.is_none() => {
                        let id = value(&mut it, a)?;
                        if !runsel::is_uuidv7(&id) {
                            return Err(format!("--run takes a full UUIDv7, got {id:?}"));
                        }
                        run = Some(id);
                    }
                    other => return Err(format!("unexpected argument {other:?}")),
                }
            }
            Ok(Verb::List {
                node,
                composition,
                run,
                all,
                json,
            })
        }
        "show" => match rest {
            [n] if !n.starts_with('-') => Ok(Verb::Show { name: name_arg(n)? }),
            _ => Err("show takes exactly one skill name".to_owned()),
        },
        "check" => {
            let mut composition = None;
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--composition" if composition.is_none() => {
                        composition = Some(composition_arg(&value(&mut it, a)?)?);
                    }
                    other => return Err(format!("unexpected argument {other:?}")),
                }
            }
            Ok(Verb::Check { composition })
        }
        "preset" => Ok(Verb::Preset(crate::playbook::parse_preset(rest)?)),
        other => Err(format!("unknown verb {other:?}")),
    }
}

/// The skill name a path subject stages: its last component.
fn path_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// `add <path> [<path> …] [--node <path>] [--dry-run]` (skill-sources
/// §16.3): one form — a `<name>@<source>` among the paths is usage — and
/// one skill name once.
fn add_paths(subjects: &[String], options: &[String]) -> Result<Verb, String> {
    if subjects.is_empty() {
        return Err("add needs a skill directory".to_owned());
    }
    let mut paths: Vec<String> = Vec::new();
    for p in subjects {
        clean("the skill path", p)?;
        if crate::skill_source::split_from(p).is_some() {
            return Err(format!(
                "add takes subjects of one form: {p:?} is <name>@<source> among skill directories — one `af skill add` per form"
            ));
        }
        if !af_decl::schema::is_rel_path(p) {
            return Err(format!(
                "add takes a normalized checkout-relative directory (no `..`, no absolute path; a skill outside the repository is 1b), got {p:?}"
            ));
        }
        let name = path_name(p);
        if paths.iter().any(|q| path_name(q) == name) {
            return Err(format!(
                "add names the skill {name:?} twice — each subject is a different skill"
            ));
        }
        paths.push(p.clone());
    }
    let (mut node, mut dry_run) = (None, false);
    let mut it = options.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--node" if node.is_none() => {
                let v = it.next().ok_or_else(|| format!("{a} needs a value"))?;
                node = Some(node_arg(v)?);
            }
            "--dry-run" if !dry_run => dry_run = true,
            other => return Err(format!("unexpected argument {other:?}")),
        }
    }
    Ok(Verb::Add {
        paths,
        node,
        dry_run,
    })
}

// --- where ----------------------------------------------------------------------------------

pub(crate) struct Here {
    pub(crate) top: PathBuf,
    pub(crate) linked: bool,
    pub(crate) leader: PathBuf,
    pub(crate) common: PathBuf,
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub(crate) fn here() -> Result<Here, (String, u8)> {
    let cwd = std::env::current_dir().map_err(|e| (format!("working directory: {e}"), 2))?;
    let location = af_git::locate(&cwd).map_err(|e| (format!("{e}"), 2))?;
    let leader = af_install::target::leader_of(&location.common).ok_or_else(|| {
        (
            format!("{}: no leader checkout", location.common.display()),
            2,
        )
    })?;
    Ok(Here {
        top: canonical(&location.top),
        linked: location.linked,
        leader: canonical(&leader),
        common: location.common,
    })
}

pub(crate) fn declarations(h: &Here) -> Result<Decls, (String, u8)> {
    let lock = start::lock_user_skills().map_err(|message| (message, 2))?;
    let mut decls = start::declarations_at(&h.leader, &h.common).map_err(|e| (e.to_string(), 2))?;
    decls.user_lock = lock;
    Ok(decls)
}

/// The default target when the kit ships several compositions.
const BASE_COMPOSITION: &str = "core-stage1";

/// The composition the change targets: `--composition`, else the team's
/// pin, else the kit's only composition (several: `core-stage1`).
pub(crate) struct Target {
    pub(crate) key: String,
    loaded: crate::compose::Loaded,
    digest_source: String,
    limits: af_core::policy::Limits,
}

pub(crate) fn target(decls: &Decls, wanted: Option<&str>) -> Result<Target, (String, u8)> {
    let opts = match wanted {
        Some(c) => start::parse(&["--composition".to_owned(), c.to_owned()]).map_err(usage)?,
        None => start::Options::default(),
    };
    let comp = match start::composition(&opts, decls) {
        Ok(c) => c,
        Err(r) if r.code == "composition_required" => {
            let kit = start::kit_compositions();
            // The kit's only composition; with several, the stage-1 base graph
            // (bugfix@1 shares its node names but needs `--composition`).
            let only = match kit.keys().collect::<Vec<_>>().as_slice() {
                [one] => (*one).clone(),
                _ if kit.contains_key(BASE_COMPOSITION) => BASE_COMPOSITION.to_owned(),
                _ => return Err((format!("{}; name one with --composition", r.message), 2)),
            };
            let opts = start::parse(&["--composition".to_owned(), only]).map_err(usage)?;
            start::composition(&opts, decls).map_err(|r| (r.message, 2))?
        }
        Err(r) => return Err((r.message, 2)),
    };
    let limits: af_core::policy::Limits =
        start::policy_pinned(decls)
            .map_err(|r| (r.message, 2))
            .and_then(|v| serde_json::from_value(v).map_err(|e| (format!("policy: {e}"), 1)))?;
    let loaded =
        crate::compose::load(&comp.id, comp.version, &comp.bytes, &limits).map_err(|e| (e, 2))?;
    Ok(Target {
        key: format!("{}@{}", comp.id, comp.version),
        digest_source: af_core::ledger::sha256_hex(&comp.bytes),
        loaded,
        limits,
    })
}

/// The nodes a skill may attach to (agent_step, plan, review), in graph order.
pub(crate) fn attachable_nodes(t: &Target) -> Vec<String> {
    t.loaded
        .expanded
        .graph
        .nodes
        .iter()
        .filter(|n| {
            matches!(
                n.kind,
                af_core::graph::Kind::AgentStep
                    | af_core::graph::Kind::Plan
                    | af_core::graph::Kind::Review
            )
        })
        .map(|n| n.name.clone())
        .collect()
}

fn node_finding(t: &Target, node: &str) -> Option<Finding> {
    let mut map = Map::new();
    map.insert(node.to_owned(), json!([]));
    // The same angle set `start` checks against (1a: the kit generalist, PR 12).
    let angles = [crate::review::GENERALIST.to_owned()];
    crate::compose::check_attach(&t.loaded.expanded, &map, &angles)
        .err()
        .map(|f| Finding {
            refusal: None,
            reason: None,
            code: if f.code == "V26" { "V26" } else { "V25" },
            message: f.message,
        })
}

pub(crate) fn treatment(t: &Target, decls: &Decls, set: &Set) -> String {
    let prompts: Map<String, Value> = t
        .loaded
        .prompts
        .iter()
        .map(|(r, b)| (r.clone(), json!(af_core::ledger::sha256_hex(b))))
        .collect();
    let steps: Vec<&str> = t
        .loaded
        .expanded
        .graph
        .nodes
        .iter()
        .filter(|n| {
            matches!(
                n.kind,
                af_core::graph::Kind::AgentStep | af_core::graph::Kind::Plan
            )
        })
        .map(|n| n.name.as_str())
        .collect();
    let forms = set.forms(|node| steps.contains(&node));
    let index = set.index_inputs(&forms);
    start::treatment_digest(
        &t.digest_source,
        &prompts,
        &set.placements(),
        decls,
        index.as_ref(),
        None,
    )
}

fn hook_estimate_basis() -> Value {
    json!({"kind": "lower_bound", "spec": "not_supplied", "variable_suffix": "excluded", "full_delivery_guaranteed": false})
}

/// Display-only lower bound: the next run's UUID has a fixed width; SPEC
/// content and growing invocation suffixes are not supplied to this command.
fn render_preview(
    t: &Target,
    set: &Set,
    common: &std::path::Path,
) -> (Map<String, Value>, Vec<Finding>) {
    use af_core::graph::Kind;
    let steps: Vec<&str> = t
        .loaded
        .expanded
        .graph
        .nodes
        .iter()
        .filter(|n| matches!(n.kind, Kind::AgentStep | Kind::Plan))
        .map(|n| n.name.as_str())
        .collect();
    let forms = set.forms(|node| steps.contains(&node));
    let pins: Map<String, Value> = set
        .indexed(&forms)
        .iter()
        .map(|s| {
            let files = set.companions_in(s).0;
            (
                s.name.clone(),
                json!({"files": skillset::companion_pin(&files)}),
            )
        })
        .collect();
    let copy_dir = format!(
        "{}/agent-flow/runs/00000000-0000-7000-8000-000000000000/render",
        common.to_string_lossy()
    );
    let mut rows = Map::new();
    let mut warnings = Vec::new();
    for node in &t.loaded.expanded.graph.nodes {
        if !matches!(node.kind, Kind::AgentStep | Kind::Plan | Kind::Review) {
            continue;
        }
        let floor = (node.kind != Kind::Review)
            .then(|| {
                start::node_render_floor(
                    &t.loaded,
                    node,
                    set,
                    &forms,
                    &pins,
                    &[],
                    None,
                    &copy_dir,
                    t.limits.subagents.unwrap_or_default(),
                    2,
                )
            })
            .flatten();
        if let Some((floor, skill_bytes)) = &floor
            && let Some(warning) = start::hook_warning(&node.name, floor, *skill_bytes)
        {
            warnings.push(warning);
        }
        rows.insert(
            node.name.clone(),
            json!({
                "form": forms.get(&node.name).cloned().unwrap_or(json!("inline")),
                "hook_estimate_bytes": floor.map(|(floor, _)| floor.bytes()),
            }),
        );
    }
    (rows, warnings)
}

/// The skills declaration digest of `decls` with `staging` (the CAS input).
fn declaration_digest(decls: &Decls, staging: &[Value]) -> String {
    af_decl::skills::declaration_digest(
        decls.team.as_ref().map(|t| &t.skills),
        decls.skills_local.as_ref(),
        staging,
    )
}

/// The overlay plus the node-path findings of every attached node.
pub(crate) fn full(h: &Here, decls: &Decls, t: &Target, staging: &[Value]) -> Set {
    let mut set = skillset::overlay(&h.leader, decls, staging, &t.key);
    for node in set.nodes.keys().cloned().collect::<Vec<_>>() {
        if let Some(f) = node_finding(t, &node) {
            set.errors.push(f);
        }
    }
    set
}

pub(crate) fn values(items: &[Finding]) -> Vec<Value> {
    items.iter().map(Finding::value).collect()
}

// --- staging verbs --------------------------------------------------------------------------

fn entry(op: &str, scope: &str, name: &str, node: Option<&str>) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("op".into(), json!(op));
    m.insert("scope".into(), json!(scope));
    m.insert("name".into(), json!(name));
    m.insert("node".into(), json!(node));
    m.insert("content_digest".into(), Value::Null);
    m.insert("by".into(), json!(principal::derive().kind()));
    m.insert("ts".into(), json!(crate::now_rfc3339()));
    m
}

use crate::skillset::under_host_root;

pub(crate) fn short(sha: &str) -> &str {
    &sha[..sha.len().min(8)]
}

pub(crate) fn staging_verb(verb: &Verb) -> Outcome {
    let h = here()?;
    let views = runsel::all(&h.leader, &h.common);
    let decls = declarations(&h)?;
    let (composition, dry_run) = match verb {
        Verb::Attach {
            composition,
            dry_run,
            ..
        } => (composition.as_deref(), *dry_run),
        Verb::Add { dry_run, .. } => (None, *dry_run),
        _ => unreachable!("not a staging verb"),
    };
    let t = target(&decls, composition)?;
    let staging_now = decls.skills_staging.clone();
    let expected = declaration_digest(&decls, &staging_now);
    let before = full(&h, &decls, &t, &staging_now);
    let mut errors: Vec<Finding> = Vec::new();
    let mut ops: Vec<Map<String, Value>> = Vec::new();
    let (verb_name, scope, node) = match verb {
        Verb::Attach {
            node,
            local,
            detach,
            ..
        } => (
            if *detach { "detach" } else { "attach" },
            if *local { "local" } else { "team" },
            Some(node.clone()),
        ),
        Verb::Add { node, .. } => ("add", "local", node.clone()),
        _ => unreachable!(),
    };
    if let Some(node) = &node
        && let Some(f) = node_finding(&t, node)
    {
        errors.push(f);
    }
    // The cause by which `name` is on `node` in `set`, if it is there.
    let effective = |set: &Set, node: &str, name: &str| -> Option<String> {
        set.nodes.get(node).and_then(|l| {
            l.iter()
                .find(|(n, _)| n.as_str() == name)
                .map(|(_, c)| c.clone())
        })
    };
    if errors.is_empty() {
        match verb {
            Verb::Attach {
                name: subject,
                detach: false,
                ..
            } => {
                let node = node.as_deref().unwrap_or("");
                match effective(&before, node, subject.as_str()) {
                    Some(cause) => errors.push(Finding {
                        refusal: None,
                        reason: None,
                        code: "V25",
                        message: format!("{subject:?} is already attached to {node:?} ({cause})"),
                    }),
                    None => ops.push(entry("attach", scope, subject, Some(node))),
                }
            }
            Verb::Attach {
                name: subject,
                detach: true,
                ..
            } => {
                let node = node.as_deref().unwrap_or("");
                match effective(&before, node, subject.as_str()) {
                    None => errors.push(Finding {
                        refusal: None,
                        reason: None,
                        code: "V25",
                        message: format!(
                            "{subject:?} is not attached to {node:?}; nothing to detach"
                        ),
                    }),
                    Some(cause) if cause.starts_with("dependency_of:") => {
                        let requirer = cause.trim_start_matches("dependency_of:");
                        let locked = before.skills.get(subject).is_some_and(|s| s.locked);
                        errors.push(Finding {
                            refusal: None,
                            reason: None,
                            code: "V25",
                            message: if locked {
                                format!("{subject:?} is locked by the team (a dependency of a locked skill) and cannot be detached from {node:?}")
                            } else {
                                format!("{subject:?} is a dependency of {requirer:?} on {node:?} — detach {requirer:?} too or change its requires_skills")
                            },
                        });
                    }
                    Some(_) => ops.push(entry("detach", scope, subject, Some(node))),
                }
            }
            Verb::Add { paths, .. } => {
                // Every subject is checked and each error kept (skill-sources
                // §16.3); any error refuses the whole command below.
                for path in paths {
                    let subject = path_name(path);
                    // Below a host skill root: never registered in place — `af
                    // skill apply` copies it into `.agent-flow/local-skills/<name>/`
                    // (copy promotion, r1 §3.1 B H-5) through the materialization
                    // safe set, so the safe set decides here already.
                    let promotion = if under_host_root(path) {
                        match af_install::skill_source::dir_entries(&h.leader, path)
                            .and_then(|e| e.ok_or_else(|| format!("{path} does not exist")))
                            .and_then(af_install::skill_source::safe_tree)
                        {
                            Ok(_) => None,
                            Err(why) => Some(Finding {
                                refusal: None,
                                reason: None,
                                code: "V23",
                                message: format!(
                                    "{path} is under a host skill root and is copied, never registered in place; the copy is refused: {why}"
                                ),
                            }),
                        }
                    } else {
                        None
                    };
                    if let Some(f) = promotion {
                        errors.push(f);
                    } else if !af_decl::schema::is_name(subject) {
                        errors.push(Finding {
                            refusal: None,
                            reason: None,
                            code: "V28",
                            message: format!(
                                "the directory name {subject:?} is not a skill name ([a-z0-9-]{{1,64}})"
                            ),
                        });
                    } else {
                        // Every component read through dir fds with O_NOFOLLOW:
                        // a symlinked parent (out of the checkout or into a host
                        // skill root) is refused (PR 16 review).
                        match crate::skillset::injected(&h.leader, subject, path) {
                            Ok((bytes, _, _, _, _)) => {
                                if let Some(node) = node.as_deref()
                                    && let Some(cause) = effective(&before, node, subject)
                                {
                                    errors.push(Finding {
                                        refusal: None,
                                        reason: None,
                                        code: "V25",
                                        message: format!(
                                            "{subject:?} is already attached to {node:?} ({cause})"
                                        ),
                                    });
                                }
                                let mut e = entry("add", scope, subject, node.as_deref());
                                e.insert(
                                    "content_digest".into(),
                                    json!(af_core::ledger::sha256_hex(&bytes)),
                                );
                                e.insert("path".into(), json!(path));
                                ops.push(e);
                            }
                            Err(f) => errors.push(f),
                        }
                    }
                }
            }
            _ => unreachable!(),
        }
    }
    for op in &mut ops {
        op.insert("composition".into(), json!(t.key));
    }
    let mut staged_after = staging_now.clone();
    let base = staged_after.len() as u64;
    for (i, op) in ops.iter().enumerate() {
        let mut e = op.clone();
        e.insert("seq".into(), json!(base + i as u64 + 1));
        e.insert("expected_declaration_digest".into(), json!(expected));
        staged_after.push(Value::Object(e));
    }
    let after = full(&h, &decls, &t, &staged_after);
    // The end set of the subjects that did resolve is judged even when
    // another subject has its own error: every error is reported (§16.3).
    for f in &after.errors {
        if !before.errors.contains(f) && !errors.contains(f) {
            errors.push(f.clone());
        }
    }
    let (render_before, hook_before) = render_preview(&t, &before, &h.common);
    let (render_after, hook_after) = render_preview(&t, &after, &h.common);
    // A refused command writes nothing, so it says nothing of the state it
    // would have made: no after-minus-before warnings, no W-S8 (errors stay).
    let mut warnings: Vec<Finding> = Vec::new();
    if errors.is_empty() {
        warnings = after
            .warnings
            .iter()
            .filter(|w| !before.warnings.contains(w))
            .cloned()
            .collect();
        // W-S8 (skill-sources §16.3): each subject this command attaches, on
        // the final set — a name another subject of the same command
        // attaches is there.
        if verb_name != "detach" {
            for op in &ops {
                if let (Some(name), Some(node)) = (op["name"].as_str(), op["node"].as_str())
                    && let Some(w) = skillset::frontmatter_requires(&after, name, node)
                {
                    warnings.push(w);
                }
            }
        }
        warnings.extend(hook_after.into_iter().filter(|w| !hook_before.contains(w)));
    }
    if !errors.is_empty() {
        ops.clear();
    }
    // One clause per subject in argument order (one subject: the words as
    // before).
    let preview = if ops.is_empty() {
        if errors.is_empty() {
            "변경 없음".to_owned()
        } else {
            format!("거부: {}", errors[0].message)
        }
    } else {
        let clauses: Vec<String> = ops
            .iter()
            .map(|op| {
                let name = op["name"].as_str().unwrap_or("");
                let target_node = op["node"].as_str().unwrap_or("-");
                let s = after.skills.get(name).or_else(|| before.skills.get(name));
                let what = s.map_or_else(String::new, |s| {
                    format!("@{}({}, {} B)", short(&s.sha256), s.tier, s.bytes.len())
                });
                let action = match verb_name {
                    "detach" => "제거",
                    "add" if op["node"].is_null() => "등록",
                    _ => "추가",
                };
                format!("{target_node}에 {name}{what} {action}")
            })
            .collect();
        let mut text = format!(
            "{} — 다음 run부터; {}",
            clauses.join(", "),
            if dry_run { "preview" } else { "staged" }
        );
        for w in &warnings {
            text.push_str(&format!(" · {} {}", w.code, w.message));
        }
        text
    };
    let mut out = json!({
        "change": "skill",
        "verb": verb_name,
        "dry_run": dry_run,
        "applies": if dry_run { "preview" } else { "staged" },
        "composition": t.key,
        "ops": ops.iter().map(|o| Value::Object(o.clone())).collect::<Vec<_>>(),
        "resolved": {"before": before.rows(), "after": after.rows()},
        "render_preview": {"before": render_before, "after": render_after},
        "hook_estimate_basis": hook_estimate_basis(),
        "budget": {"before": before.budget(), "after": after.budget(),
                   "per_skill": after.per_skill, "per_node": after.per_node},
        "treatment": {"before": treatment(&t, &decls, &before), "after": treatment(&t, &decls, &after)},
        "warnings": values(&warnings),
        "errors": values(&errors),
        "expected_declaration_digest": expected,
        "active_runs": views.iter().filter(|v| v.active).map(|v| v.run.clone()).collect::<Vec<_>>(),
        "note": "진행 중 run의 pin은 불변 — 다음 `af start`부터(staged)",
        "preview": preview,
    });
    if !errors.is_empty() {
        return Ok((line(&out), 2));
    }
    if dry_run {
        return Ok((line(&out), 0));
    }
    let (leader, common) = (h.leader.clone(), h.common.clone());
    let current = move |locked: &staging::Staging| -> Result<String, DeclError> {
        let now = start::declarations_at(&leader, &common)?;
        Ok(declaration_digest(&now, &locked.entries))
    };
    let timeout = crate::seams::lock_deadline(std::time::Duration::from_secs(60));
    let stag_timed = crate::control::TimedLock::acquire_until(
        &staging::lock_path(&h.common, Kind::Skills),
        "skill-staging",
        std::time::Instant::now() + timeout,
        crate::control::HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|e| match e {
        crate::control::LockError::Busy(m) => (
            format!(
                "busy: {}: {m}",
                staging::path(&h.common, Kind::Skills).display()
            ),
            3,
        ),
        crate::control::LockError::Io(ioe) => (
            format!(
                "{}: {ioe}",
                staging::path(&h.common, Kind::Skills).display()
            ),
            1,
        ),
    })?;
    stag_timed.verify_lock_inode().map_err(|ioe| {
        (
            format!(
                "{}: {ioe}",
                staging::path(&h.common, Kind::Skills).display()
            ),
            1,
        )
    })?;
    match staging::append_all_prelocked_in(
        stag_timed.dir_fd(),
        &h.common,
        Kind::Skills,
        ops,
        &expected,
        current,
    ) {
        Ok(seqs) => {
            out["staged"] = json!(seqs);
            Ok((line(&out), 0))
        }
        Err(AppendError::Conflict { current }) => {
            out["errors"] = json!([{
                "code": "changed_since_preview",
                "message": format!(
                    "the skill declaration changed since preview (expected {expected}, now {current}); preview again — nothing was written"
                ),
            }]);
            Ok((line(&out), 2))
        }
        Err(AppendError::Invalid(e)) => Err((e.to_string(), 2)),
        Err(AppendError::Io(e)) if e.kind() == std::io::ErrorKind::TimedOut => Err((
            format!(
                "busy: {}: {e}",
                staging::path(&h.common, Kind::Skills).display()
            ),
            3,
        )),
        Err(AppendError::Io(e)) => Err((
            format!("{}: {e}", staging::path(&h.common, Kind::Skills).display()),
            1,
        )),
    }
}

// --- read verbs -----------------------------------------------------------------------------

fn check(composition: Option<&str>) -> Outcome {
    let (out, _) = check_report(composition)?;
    let code = if out["ok"] == json!(true) { 0 } else { 2 };
    Ok((line(&out), code))
}

/// `af skill check` and the node placements the next `start` would pin for
/// its composition — `doctor` reads both through the same overlay.
pub(crate) fn check_report(
    composition: Option<&str>,
) -> Result<(Value, Map<String, Value>), (String, u8)> {
    let h = here()?;
    let mut decls = declarations(&h)?;
    let t = target(&decls, composition)?;
    let set = start::settle_user_skills(&mut decls, |d| full(&h, d, &t, &d.skills_staging))
        .map_err(|m| (m, 2))?;
    let ok = set.errors.is_empty();
    let (render, mut hook_warnings) = render_preview(&t, &set, &h.common);
    let mut warnings = set.warnings.clone();
    warnings.append(&mut hook_warnings);
    let out = json!({
        "ok": ok,
        "composition": t.key,
        "errors": values(&set.errors),
        "warnings": values(&warnings),
        "nodes": set.rows(),
        "render_preview": render,
        "hook_estimate_basis": hook_estimate_basis(),
        "budget": set.budget(),
        "per_skill": set.per_skill,
        "per_node": set.per_node,
        "declaration_digest": declaration_digest(&decls, &decls.skills_staging),
        "pending": decls.skills_staging.len(),
        "unattached": unattached_count(&h, &decls, &set),
    });
    Ok((out, set.placements()))
}

/// Registered skills (kit excluded) no node of `set` attaches (W-S1 is a
/// number in `check`, §8.1).
fn unattached_count(h: &Here, decls: &Decls, set: &Set) -> usize {
    let attached: Vec<&String> = set.nodes.values().flatten().map(|(n, _)| n).collect();
    skillset::registered(&h.leader, decls, &decls.skills_staging)
        .into_iter()
        .filter(|(name, tier, _)| tier != "kit" && !attached.contains(&name))
        .count()
}

fn show(name: &str) -> Outcome {
    let h = here()?;
    let mut decls = declarations(&h)?;
    let t = target(&decls, None)?;
    let (set, skill, warnings) = start::settle_user_skills(&mut decls, |d| {
        let set = full(&h, d, &t, &d.skills_staging);
        let mut warnings = Vec::new();
        let skill = match set.skills.get(name) {
            Some(s) => Ok(s.clone()),
            None => skillset::resolve(&h.leader, d, &d.skills_staging, name, false, &mut warnings)
                .map_err(|f| {
                    let removing = d
                        .user_view
                        .as_ref()
                        .is_some_and(|v| v.removing().iter().any(|n| n == name));
                    let note = if removing {
                        format!(
                            " — {}: `af skill user remove {name}` finishes it",
                            skillset::REMOVING
                        )
                    } else {
                        String::new()
                    };
                    (format!("{}: {}{note}", f.code, f.message), 2)
                }),
        };
        skill.map(|s| (set, s, warnings))
    })
    .map_err(|m| (m, 2))??;
    let attached: Vec<Value> = set
        .nodes
        .iter()
        .filter_map(|(node, list)| {
            list.iter()
                .find(|(n, _)| n == name)
                .map(|(_, cause)| json!({"composition": t.key, "node": node, "cause": cause}))
        })
        .collect();
    let out = json!({
        "name": skill.name,
        "tier": skill.tier,
        "path": skill.path,
        "sha256": skill.sha256,
        "bytes": skill.bytes.len(),
        "inject": skill.files(),
        "requires_skills": skill.requires,
        "source": skill.source,
        "attached_to": attached,
        "locked": skill.locked,
        "shadowable": skill.shadowable,
        "shadows": skill.shadows,
        "eval_status": if skill.tier == "kit" { "candidate" } else { "custom" },
        "exported": crate::skill_apply::owned_exports(&h.common).remove(name).unwrap_or_default(),
        "warnings": values(&warnings),
    });
    let mut out = out;
    skill.managed_facts(&mut out);
    if decls
        .user_view
        .as_ref()
        .is_some_and(|v| v.removing().iter().any(|n| n == name))
    {
        out["removing"] = json!(skillset::REMOVING);
    }
    Ok((line(&out), 0))
}

/// The run `list` shows: `--run`, else the run whose live int ws is this
/// checkout. Inside a linked checkout only its own run may be named.
fn listed_run(
    h: &Here,
    views: &[runsel::RunView],
    run: Option<&str>,
) -> Result<Option<String>, (String, u8)> {
    let owner = h
        .linked
        .then(|| runsel::by_checkout(views, &h.top))
        .flatten();
    match (run, owner) {
        (Some(run), Some(owner)) if owner.run != run => Err((
            format!("run {run} is not the run of this checkout; name it from the leader checkout"),
            2,
        )),
        (Some(run), None) if h.linked => Err((
            format!(
                "run {run} is not the run of this checkout (no run's integration workspace); name it from the leader checkout"
            ),
            2,
        )),
        (Some(run), _) => Ok(Some(run.to_owned())),
        (None, Some(owner)) => Ok(Some(owner.run.clone())),
        (None, None) => Ok(None),
    }
}

fn bundle(records: &[Record]) -> Option<&BundlePinned> {
    records.iter().find_map(|r| match &r.payload {
        Payload::BundlePinned(b) => Some(b),
        _ => None,
    })
}

/// The delivery grade of the latest `render.emitted` that carried `name`.
fn delivery_of(records: &[Record], name: &str) -> Value {
    records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::RenderEmitted(e) if e.skills.iter().any(|s| s.name == name) => {
                serde_json::to_value(e.delivery).ok()
            }
            _ => None,
        })
        .unwrap_or(Value::Null)
}

fn run_rows(records: &[Record], b: &BundlePinned) -> Value {
    let mut out = Map::new();
    for (node, placed) in &b.skills_placements {
        let rows: Vec<Value> = placed
            .iter()
            .map(|(name, sha, _, angle)| {
                let pin = b.skills.get(name);
                json!({
                    "name": name, "sha256": sha, "angle": angle,
                    "tier": pin.map(|p| p.tier.clone()),
                    "bytes": pin.map(|p| p.bytes),
                    "cause": pin.and_then(|p| p.attached_to.iter().find(|a| a.path == *node).map(|a| a.cause.clone())),
                    "delivery": delivery_of(records, name),
                })
            })
            .collect();
        out.insert(node.clone(), Value::Array(rows));
    }
    Value::Object(out)
}

fn text_nodes(nodes: &Value) -> String {
    let mut text = String::new();
    for (node, rows) in nodes.as_object().into_iter().flatten() {
        text.push_str(&format!("  {node}:\n"));
        for r in rows.as_array().into_iter().flatten() {
            text.push_str(&format!(
                "    {}@{}  {}  {} B  {}{}\n",
                r["name"].as_str().unwrap_or(""),
                short(r["sha256"].as_str().unwrap_or("")),
                r["tier"].as_str().unwrap_or("-"),
                r["bytes"].as_u64().unwrap_or(0),
                r["cause"].as_str().unwrap_or("-"),
                r["delivery"]
                    .as_str()
                    .map_or_else(String::new, |d| format!("  delivery: {d}")),
            ));
        }
    }
    text
}

fn filter_node(nodes: Value, node: Option<&str>) -> Value {
    match (nodes, node) {
        (Value::Object(m), Some(n)) => {
            Value::Object(m.into_iter().filter(|(k, _)| k == n).collect())
        }
        (v, _) => v,
    }
}

fn list(
    node: Option<&str>,
    composition: Option<&str>,
    run: Option<&str>,
    all: bool,
    as_json: bool,
) -> Outcome {
    let h = here()?;
    let views = runsel::all(&h.leader, &h.common);
    if let Some(run) = listed_run(&h, &views, run)? {
        let dir = match RunDir::open(&h.common, &run) {
            Ok(dir) => dir,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err((format!("no such run: {run}"), 2));
            }
            Err(e) => return Err((format!("cannot open run {run}: {e}"), 1)),
        };
        let bytes = dir
            .read_ledger()
            .map_err(|e| (format!("run {run}: cannot read the ledger: {e}"), 1))?;
        let read = af_core::read(&bytes, &run);
        if let Some(error) = &read.error {
            return Err((
                format!(
                    "run {run}: the ledger does not read ({error:?}); never shown as an empty run"
                ),
                2,
            ));
        }
        let records = read.ledger.records;
        let b = bundle(&records).ok_or_else(|| (format!("run {run} pinned no bundle"), 2))?;
        let nodes = filter_node(run_rows(&records, b), node);
        let out = json!({
            "source": "run", "run": run,
            "composition": format!("{}@{}", b.graph.id, b.graph.version),
            "nodes": nodes, "card": card(&records, None),
        });
        if as_json {
            return Ok((line(&out), 0));
        }
        let mut text = format!("skills of run {run}:\n");
        text.push_str(&text_nodes(&out["nodes"]));
        return Ok((text, 0));
    }
    let mut decls = declarations(&h)?;
    let t = target(&decls, composition)?;
    let (set, registered, user_tier) = start::settle_user_skills(&mut decls, |d| {
        let set = full(&h, d, &t, &d.skills_staging);
        let attached: Vec<&String> = set.nodes.values().flatten().map(|(n, _)| n).collect();
        let registered: Vec<Value> = skillset::registered(&h.leader, d, &d.skills_staging)
            .into_iter()
            .map(|(name, tier, path)| {
                let on = attached.contains(&&name);
                json!({"name": name, "tier": tier, "path": path, "attached": on})
            })
            .collect();
        (set, registered, skillset::user_tier_summary(d))
    })
    .map_err(|m| (m, 2))?;
    let attached: Vec<&String> = set.nodes.values().flatten().map(|(n, _)| n).collect();
    let unattached = registered
        .iter()
        .filter(|r| r["attached"] == json!(false) && r["tier"] != "kit")
        .count();
    let exported = crate::skill_apply::owned_exports(&h.common);
    let mut warnings = set.warnings.clone();
    let mut out = json!({
        "source": "next_start",
        "run": null,
        "composition": t.key,
        "nodes": filter_node(set.rows(), node),
        "registered": registered,
        "unattached": unattached,
        "pending": decls.skills_staging.len(),
        "errors": values(&set.errors),
        "warnings": values(&set.warnings),
        "index": "recomputed",
        "exported": exported,
        "user_tier": user_tier,
    });
    if all {
        // `host` tier (r1 §2.1, B M-10): observed, never attached.
        let (observed, home) =
            crate::skill_apply::observe(&h, &crate::skill_apply::owned_dirs(&h.common));
        for o in &observed {
            if let Some(name) = o["name"].as_str()
                && attached.iter().any(|a| a.as_str() == name)
            {
                warnings.push(Finding {
                    code: "W-S3",
                    message: format!(
                        "skill {name:?}: a host copy agent-flow did not make is at {} — the host may load it beside the render",
                        o["path"].as_str().unwrap_or("")
                    ),
                    refusal: None,
                    reason: None,
                });
            }
        }
        out["warnings"] = json!(values(&warnings));
        out["host_observed"] = json!(observed);
        out["host_observed_home"] = match home {
            None => json!("observed"),
            Some(why) => json!({"unavailable": why}),
        };
    }
    if as_json {
        return Ok((line(&out), 0));
    }
    let mut text = format!("skills the next `af start` pins ({}):\n", t.key);
    text.push_str(&text_nodes(&out["nodes"]));
    text.push_str(&format!(
        "  pending {} · unattached {}\n",
        decls.skills_staging.len(),
        unattached
    ));
    for f in set.errors.iter().chain(&warnings) {
        text.push_str(&format!("  {} {}\n", f.code, f.message));
    }
    for r in out["user_tier"]["removing"]
        .as_array()
        .into_iter()
        .flatten()
    {
        text.push_str(&format!(
            "  user: {} {} (`af skill user remove {}` finishes it)\n",
            r["name"].as_str().unwrap_or(""),
            skillset::REMOVING,
            r["name"].as_str().unwrap_or("")
        ));
    }
    for o in out["host_observed"].as_array().into_iter().flatten() {
        text.push_str(&format!(
            "  host: {} {}\n",
            o["path"].as_str().unwrap_or(""),
            o["reason"].as_str().unwrap_or("")
        ));
    }
    text.push_str("  변경: `af skill attach|detach <name> --node <path>`, 되돌리기: 반대 동사\n");
    Ok((text, 0))
}

// --- the status card ------------------------------------------------------------------------

fn managed_mark(b: &BundlePinned, name: &str) -> String {
    let Some(pin) = b.skills.get(name) else {
        return String::new();
    };
    if pin.source.get("origin").and_then(Value::as_str) != Some("managed") {
        return String::new();
    }
    let field = |key: &str| pin.source.get(key).and_then(Value::as_str).unwrap_or("");
    let replaces = if pin.shadows.iter().any(|s| s == "kit") {
        format!("; {}", skillset::REPLACES_KIT)
    } else {
        String::new()
    };
    format!(
        " [managed {} signer {}{replaces}]",
        field("release"),
        field("signer")
    )
}

/// The `status` card line of a run's pinned skills (r1 §3.5): pin and
/// ledger facts only; `pending` is the caller's staging count.
pub fn card(records: &[Record], pending: Option<usize>) -> Option<String> {
    let b = bundle(records)?;
    let mut parts: Vec<String> = Vec::new();
    for (node, placed) in &b.skills_placements {
        let names: Vec<String> = placed
            .iter()
            .map(|(name, sha, _, _)| format!("{name}@{}{}", short(sha), managed_mark(b, name)))
            .collect();
        parts.push(format!("{node} {}({})", placed.len(), names.join(", ")));
    }
    let mut text = if parts.is_empty() {
        "skills: none".to_owned()
    } else {
        format!("skills: {}", parts.join(" · "))
    };
    if let Some(n) = pending.filter(|n| *n > 0) {
        text.push_str(&format!(" · pending {n}"));
    }
    let delivery = records.iter().rev().find_map(|r| match &r.payload {
        Payload::RenderEmitted(e) if !e.skills.is_empty() => serde_json::to_value(e.delivery)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned)),
        _ => None,
    });
    if let Some(d) = delivery {
        text.push_str(&format!(" · delivery: {d}"));
    }
    Some(text)
}

/// The pending skill staging entries of `common` (`None` when unreadable).
pub fn pending(common: &Path) -> Option<usize> {
    staging::read(common, Kind::Skills)
        .ok()
        .map(|s| s.entries.len())
}

const GLOBAL_HOST_SKILL_ROOTS: [&str; 2] = [".agents/skills", ".claude/skills"];

fn validate_imported_tree(name: &str, tree: &af_install::skill_source::Tree) -> Result<(), String> {
    let body = tree
        .get("SKILL.md")
        .ok_or_else(|| "no SKILL.md at the skill directory's top".to_owned())?;
    if let Some(problem) = skillset::text_problem(body) {
        return Err(format!("SKILL.md {problem}"));
    }
    if let Some(manifest) = tree.get("manifest.yaml") {
        let label = format!("skill {name:?} manifest.yaml");
        let mut cx = af_decl::schema::Cx::new();
        let src = cx.add(label.clone());
        af_decl::yaml::load(manifest, &label, src)
            .and_then(|node| af_decl::skills::manifest(&cx, &node))
            .map_err(|e| format!("manifest.yaml: {e}"))?;
    }
    Ok(())
}

fn find_host_skill(
    home: &Path,
    name: &str,
) -> Result<(String, af_install::skill_source::Tree), (String, u8)> {
    use af_install::skill_source as ss;
    let mut found: Vec<(String, ss::Tree)> = Vec::new();
    for root in GLOBAL_HOST_SKILL_ROOTS {
        let rel = format!("{root}/{name}");
        let entries = match ss::dir_entries(home, &rel) {
            Ok(Some(entries)) => entries,
            Ok(None) => continue,
            Err(why) => {
                return Err((format!("skill import: ~/{rel} is refused: {why}"), 2));
            }
        };
        let tree = ss::safe_tree(entries)
            .map_err(|why| (format!("skill import: ~/{rel} is refused: {why}"), 2))?;
        validate_imported_tree(name, &tree)
            .map_err(|why| (format!("skill import: ~/{rel} is refused: {why}"), 2))?;
        found.push((format!("~/{rel}"), tree));
    }
    match found.len() {
        0 => Err((
            format!(
                "skill import: {name:?} not found under ~/.agents/skills/{name} or ~/.claude/skills/{name}"
            ),
            2,
        )),
        1 => Ok(found.remove(0)),
        _ => {
            if ss::tree_digest(&found[0].1) == ss::tree_digest(&found[1].1) {
                Ok(found.remove(0))
            } else {
                Err((
                    format!(
                        "skill import: {name:?} exists with different contents in both {} and {} — remove or reconcile one before importing",
                        found[0].0, found[1].0
                    ),
                    2,
                ))
            }
        }
    }
}

fn import_from_host(name: &str, user: bool, dry_run: bool) -> Outcome {
    use af_install::{fsutil::Root, skill_source as ss, state_root};
    let env = state_root::Env::from_process();
    let home = state_root::home(&env).map_err(|e| (format!("skill import: {e}"), 2))?;
    let (from, tree) = find_host_skill(&home, name)?;
    let (tier, dest_base, dest_rel, dest_display) = if user {
        let root = state_root::state_root(&env).map_err(|e| (format!("skill import: {e}"), 2))?;
        let rel = format!("{}/{name}", skillset::USER_DIR);
        let display = root.join(&rel).display().to_string();
        ("user", root, rel, display)
    } else {
        let h = here()?;
        let rel = format!("{}/{name}", skillset::LOCAL_DIR);
        ("local", h.leader, rel.clone(), rel)
    };
    let existing = if dest_base.exists() {
        ss::dir_entries(&dest_base, &dest_rel)
            .map_err(|why| (format!("skill import: {dest_display}: {why}"), 2))?
    } else {
        None
    };
    let (unchanged, allow_empty_existing) = match existing {
        Some(entries) if !entries.is_empty() => {
            if ss::safe_tree(entries).ok().as_ref() == Some(&tree) {
                (true, false)
            } else {
                return Err((
                    format!(
                        "skill import: {dest_display} already exists with different files — move or remove it first"
                    ),
                    2,
                ));
            }
        }
        Some(_) => (false, true),
        None => (false, false),
    };
    if !dry_run && !unchanged {
        if user {
            std::fs::create_dir_all(&dest_base)
                .map_err(|e| (format!("skill import: {}: {e}", dest_base.display()), 1))?;
        }
        let root = Root::open(&dest_base)
            .map_err(|e| (format!("skill import: {}: {e}", dest_base.display()), 1))?;
        root.write_dir_tree_atomic(Path::new(&dest_rel), &tree, 0o644, allow_empty_existing)
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    (
                        format!(
                            "skill import: {dest_display} already exists — move or remove it first"
                        ),
                        2,
                    )
                } else {
                    (format!("skill import: {dest_display}: {e}"), 1)
                }
            })?;
    }
    let out = json!({
        "ok": true,
        "op": "import",
        "name": name,
        "tier": tier,
        "from": from,
        "to": dest_display,
        "digest": ss::tree_digest(&tree),
        "files": tree.len(),
        "dry_run": dry_run,
        "unchanged": unchanged,
    });
    Ok((line(&out), 0))
}

/// `af skill <verb> …`.
pub fn run(args: &[String]) -> Outcome {
    let verb = parse(args).map_err(usage)?;
    match &verb {
        Verb::Import {
            from_host,
            user,
            dry_run,
        } => import_from_host(from_host, *user, *dry_run),
        Verb::List {
            node,
            composition,
            run,
            all,
            json,
        } => list(
            node.as_deref(),
            composition.as_deref(),
            run.as_deref(),
            *all,
            *json,
        ),
        Verb::User(v) => crate::skill_user::run(v),
        Verb::Mcp(opts) => crate::skill_mcp::run(opts),
        Verb::Apply(v) => crate::skill_apply::run(v),
        Verb::Source(v) => crate::skill_source::run(v),
        Verb::Preset(v) => crate::playbook::run_preset(match v {
            crate::playbook::PresetVerb::List { json } => {
                crate::playbook::PresetVerb::List { json: *json }
            }
            crate::playbook::PresetVerb::Show { name, dry_run } => {
                crate::playbook::PresetVerb::Show {
                    name: name.clone(),
                    dry_run: *dry_run,
                }
            }
        }),
        Verb::Show { name } => show(name),
        Verb::Check { composition } => check(composition.as_deref()),
        Verb::Help => Ok((format!("{USAGE}\n"), 0)),
        _ => staging_verb(&verb),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn options_are_exact() {
        assert_eq!(
            parse(&words(&["attach", "x", "--node", "work", "--dry-run"])),
            Ok(Verb::Attach {
                name: "x".into(),
                node: "work".into(),
                composition: None,
                local: false,
                dry_run: true,
                detach: false
            })
        );
        assert!(matches!(
            parse(&words(&["add", "a/b", "--node", "work"])),
            Ok(Verb::Add { .. })
        ));
        for bad in [
            &["attach", "x"][..],
            &["attach", "X", "--node", "work"],
            &["attach", "x", "--node", "work", "--node", "plan"],
            &["attach", "x", "--node", "work", "--composition", "core"],
            &["detach", "--node", "work"],
            &["add", "/abs"],
            &["add", "../x"],
            &["show"],
            &["show", "a", "b"],
            &["list", "--run", "x"],
            &["check", "--json"],
            &["apply", "--drop"],
            &["apply", "--drop", "0"],
            &["apply", "--dry-run", "--dry-run"],
            &["remove"],
            &["remove", "x", "--force"],
        ] {
            assert!(parse(&words(bad)).is_err(), "{bad:?}");
        }
        // `af skill` alone is the TTY picker (§32.x feat/1b-skill-sources).
        assert_eq!(
            parse(&[]),
            Ok(Verb::Source(crate::skill_source::Verb::Pick))
        );
    }

    #[test]
    fn add_takes_several_subjects_of_one_form() {
        // skill-sources §16.3: subjects first, then options; one form; one
        // skill name once; `--path` with one `<name>@<source>` only.
        assert_eq!(
            parse(&words(&["add", "a/x", "b/y", "--node", "work"])),
            Ok(Verb::Add {
                paths: vec!["a/x".into(), "b/y".into()],
                node: Some("work".into()),
                dry_run: false,
            })
        );
        assert_eq!(
            parse(&words(&[
                "add",
                "x@s",
                "y@t",
                "--node",
                "work",
                "--dry-run"
            ])),
            Ok(Verb::Source(crate::skill_source::Verb::AddFrom {
                subjects: vec![("x".into(), "s".into()), ("y".into(), "t".into())],
                path: None,
                node: Some("work".into()),
                composition: None,
                dry_run: true,
            }))
        );
        assert!(parse(&words(&["add", "x@s", "--path", "p"])).is_ok());
        for bad in [
            &["add", "a/x", "x@s"][..],
            &["add", "x@s", "a/x"],
            &["add", "a/x", "b/x"],
            &["add", "x@s", "x@t"],
            &["add", "x@s", "y@s", "--path", "p"],
            &["add", "a/x", "--node", "work", "b/y"],
        ] {
            assert!(parse(&words(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn secret_shaped_arguments_are_refused_without_echoing_them() {
        let secret = "sk-ant-api03abcdefghijkl";
        for args in [&["attach", secret, "--node", "work"][..], &["add", secret]] {
            let error = parse(&words(args)).expect_err("refused");
            assert!(error.contains("secret-shaped"), "{args:?}: {error}");
            assert!(!error.contains(secret));
        }
    }

    #[test]
    fn host_roots_are_never_registered_in_place() {
        assert!(under_host_root(".claude/skills/x"));
        assert!(under_host_root(".agents/skills"));
        assert!(!under_host_root(".agent-flow/local-skills/x"));
    }

    #[test]
    fn import_from_host_options_are_exact() {
        assert_eq!(
            parse(&words(&["import", "--from-host", "compose-perf"])),
            Ok(Verb::Import {
                from_host: "compose-perf".into(),
                user: false,
                dry_run: false,
            })
        );
        assert_eq!(
            parse(&words(&[
                "import",
                "--user",
                "--from-host",
                "compose-perf",
                "--dry-run"
            ])),
            Ok(Verb::Import {
                from_host: "compose-perf".into(),
                user: true,
                dry_run: true,
            })
        );
        for bad in [
            &["import"][..],
            &["import", "--from-host"],
            &["import", "--from-host", "../escape"],
            &["import", "--from-host", "Bad_Name"],
            &["import", "--from-host", "a/b"],
            &["import", "--from-host", "x", "--from-host", "y"],
            &["import", "--from-host", "x", "--user", "--user"],
            &["import", "--from-host", "x", "--local"],
        ] {
            assert!(parse(&words(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn preset_subcommand_parses_list_and_apply_flags() {
        assert_eq!(
            parse(&words(&["preset", "list"])),
            Ok(Verb::Preset(crate::playbook::PresetVerb::List {
                json: false
            }))
        );
        assert_eq!(
            parse(&words(&["preset", "list", "--json"])),
            Ok(Verb::Preset(crate::playbook::PresetVerb::List {
                json: true
            }))
        );
        assert_eq!(
            parse(&words(&["preset", "doc-agent", "--dry-run"])),
            Ok(Verb::Preset(crate::playbook::PresetVerb::Show {
                name: "doc-agent".into(),
                dry_run: true,
            }))
        );
        assert_eq!(
            parse(&words(&["preset", "general-assistant"])),
            Ok(Verb::Preset(crate::playbook::PresetVerb::Show {
                name: "general-assistant".into(),
                dry_run: false,
            }))
        );
        assert!(parse(&words(&["preset"])).is_err());
        assert!(parse(&words(&["preset", "doc-agent", "--unknown"])).is_err());
    }
}
