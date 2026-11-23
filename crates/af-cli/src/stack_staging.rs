//! `af stack list|check|confirm|set|remove` (design §6, §7.1; R15 r1 §2.3·
//! §2.6·§4.2–§4.3; §20.2 PR 17).
//!
//! * `list [--run <id>] [--json]` — the stacks the next `start` would pin
//!   (the same function `start` runs), or with `--run` (or from a run's int
//!   ws) the stacks that run pinned: read from its ledger, never rescanned
//!   (D-P9). Writes nothing.
//! * `check` — V29–V31 over team ∪ local ∪ staging + detection + catalogue:
//!   errors are what the next `start` would refuse, warnings its W-P
//!   banners. Writes nothing.
//! * `confirm --from-detect [--each-root] [--select <profile>[:<root>]]… [--dry-run]`,
//!   `set <id> --profile <p> --root <path> [--provision-root <path>]
//!   [--depends-on <id>]… [--gates-always] [--local] [--dry-run]`,
//!   `remove <id> [--dry-run]` — the staging layer: one `StackChange`
//!   (stacks before/after, gates, `skills.install`, architecture contract,
//!   treatment unchanged) computed on the declaration digest it previews,
//!   then — without `--dry-run` — one CAS append of its entries to
//!   `<common>/agent-flow/stacks-staging.json`. Nothing else is written: not
//!   the leader, not the installation, not a run. A change the next `start`
//!   would refuse (V29 declaration rules, run-section conflicts, the team's
//!   `require_gates: refuse`, no stack at all) is refused here, rc 2, nothing
//!   written; `remove` refuses only the last stack and warns otherwise. A
//!   staged declaration this selection does not use (env, a team pin that
//!   does not allow staging) still passes V29, and every free string passes
//!   `secret_shaped()` before it is staged (v2.10.12 §32.12).
//!
//! An ambiguous `confirm --from-detect` without `--select` asks on a
//! terminal (`crate::picker`; the chosen rows become `--select` words and
//! take the typed command's path) and refuses everywhere else. `check` also
//! previews `start`'s build-tool rule on HEAD's tree. `apply [--drop <seq>]`
//! is the install-grade application layer, `crate::stack_apply` (§32.x
//! feat/1b-stack-apply).
//!
//! The status card line (`card`) is a function of a run's pin and ledger
//! facts only.

use std::path::{Path, PathBuf};

use af_core::ledger::Record;
use af_core::record::{Payload, ProfilePin, StackPin};
use af_core::stacks::affected;
use af_decl::profile::required_gate_count;
use af_decl::staging::{self, AppendError, Kind};
use af_decl::{DeclError, stacks};
use serde_json::{Map, Value, json};

use crate::start::{self, Decls, Refusal, StackPins};
use crate::store::RunDir;
use crate::{principal, runsel, stack};

pub const USAGE: &str = "usage: af stack detect [--json] [--max-depth N] \
                         | af stack list [--run <uuidv7>] [--json] | af stack check \
                         | af stack confirm --from-detect [--each-root] [--select <profile>[:<root>]]… [--dry-run] \
                         | af stack set <id> --profile <p> --root <path> [--provision-root <path>] \
                         [--depends-on <id>]… [--gates-always] [--local] [--dry-run] \
                         | af stack remove <id> [--dry-run] \
                         | af stack apply [--drop <seq>] [--dry-run]";

type Outcome = Result<(String, u8), (String, u8)>;

fn line(v: &Value) -> String {
    let mut s = serde_json::to_string(v).expect("serialises");
    s.push('\n');
    s
}

fn usage(why: impl std::fmt::Display) -> (String, u8) {
    (format!("stack: {why}\n{USAGE}"), 2)
}

// --- arguments ------------------------------------------------------------------------------

#[derive(Debug, PartialEq, Eq)]
pub enum Verb {
    List {
        run: Option<String>,
        json: bool,
    },
    Check,
    Confirm {
        select: Vec<String>,
        dry_run: bool,
        /// Every detected root (confirmed or ambiguous, damaged ones aside)
        /// must be selected exactly once (proposal auto-assemble §3.7).
        each_root: bool,
    },
    Set {
        stack: Value,
        local: bool,
        dry_run: bool,
    },
    Remove {
        id: String,
        dry_run: bool,
    },
    /// The application layer (install grade, `crate::stack_apply`).
    Apply {
        drop: Option<u64>,
        dry_run: bool,
    },
    Help,
}

fn path_arg(flag: &str, value: &str) -> Result<String, String> {
    if af_decl::schema::is_rel_path(value) {
        Ok(value.to_owned())
    } else {
        Err(format!(
            "{flag} takes a normalized checkout-relative path (no `..`, no absolute path, no `.` component), got {value:?}"
        ))
    }
}

fn id_arg(what: &str, value: &str) -> Result<String, String> {
    if af_decl::schema::is_name(value) {
        Ok(value.to_owned())
    } else {
        Err(format!(
            "{what} must match [a-z0-9-]{{1,64}}, got {value:?}"
        ))
    }
}

/// A free string the staging layer would store: never a secret-shaped one
/// (§5·§13(d), v2.10.12) — the error names the argument, never the text.
fn clean(what: &str, value: &str) -> Result<(), String> {
    match af_core::secret::secret_shaped(value) {
        Some(_) => Err(format!(
            "{what} is secret-shaped (value not shown); nothing was staged"
        )),
        None => Ok(()),
    }
}

/// Exact options, each at most once (`--depends-on`/`--select` repeat), no
/// abbreviation.
const HELP_VALUE_FLAGS: &[&str] = &[
    "--run",
    "--max-depth",
    "--select",
    "--profile",
    "--root",
    "--provision-root",
    "--depends-on",
    "--drop",
    "--project",
];

pub fn is_help_args(args: &[String]) -> bool {
    matches!(args.first().map(String::as_str), Some("help"))
        || crate::has_help_flag(args, HELP_VALUE_FLAGS)
}

pub fn parse(args: &[String]) -> Result<Verb, String> {
    if is_help_args(args) {
        return Ok(Verb::Help);
    }
    let (verb, rest) = args.split_first().ok_or("missing verb")?;
    let mut it = rest.iter();
    let value = |it: &mut std::slice::Iter<'_, String>, flag: &str| -> Result<String, String> {
        let v = it
            .next()
            .cloned()
            .ok_or_else(|| format!("{flag} needs a value"))?;
        clean(flag, &v)?;
        Ok(v)
    };
    let positional = |id: &str| -> Result<String, String> {
        clean("the stack id", id)?;
        id_arg("the stack id", id)
    };
    match verb.as_str() {
        "list" => {
            let (mut run, mut json) = (None, false);
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--json" if !json => json = true,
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
            Ok(Verb::List { run, json })
        }
        "check" => match rest {
            [] => Ok(Verb::Check),
            [other, ..] => Err(format!("unexpected argument {other:?}")),
        },
        "confirm" => {
            let (mut from, mut dry_run, mut select) = (false, false, Vec::<String>::new());
            let mut each_root = false;
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--from-detect" if !from => from = true,
                    "--each-root" if !each_root => each_root = true,
                    "--dry-run" if !dry_run => dry_run = true,
                    "--select" => {
                        let s = value(&mut it, a)?;
                        if select.contains(&s) {
                            return Err(format!("--select {s:?} given twice"));
                        }
                        select.push(s);
                    }
                    other => return Err(format!("unexpected argument {other:?}")),
                }
            }
            if !from {
                return Err("confirm needs --from-detect".to_owned());
            }
            Ok(Verb::Confirm {
                select,
                dry_run,
                each_root,
            })
        }
        "set" => {
            let id = match it.next() {
                Some(id) if !id.starts_with('-') => positional(id)?,
                _ => return Err("set needs a stack id".to_owned()),
            };
            let (mut profile, mut root, mut provision) = (None, None, None);
            let (mut deps, mut gates_always, mut local, mut dry_run) =
                (Vec::<String>::new(), false, false, false);
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--profile" if profile.is_none() => {
                        profile = Some(id_arg("--profile", &value(&mut it, a)?)?);
                    }
                    "--root" if root.is_none() => root = Some(path_arg(a, &value(&mut it, a)?)?),
                    "--provision-root" if provision.is_none() => {
                        provision = Some(path_arg(a, &value(&mut it, a)?)?);
                    }
                    "--depends-on" => {
                        let dep = id_arg("--depends-on", &value(&mut it, a)?)?;
                        if deps.contains(&dep) {
                            return Err(format!("--depends-on {dep:?} given twice"));
                        }
                        deps.push(dep);
                    }
                    "--gates-always" if !gates_always => gates_always = true,
                    "--local" if !local => local = true,
                    "--dry-run" if !dry_run => dry_run = true,
                    other => return Err(format!("unexpected argument {other:?}")),
                }
            }
            let profile = profile.ok_or("set needs --profile <id>")?;
            let root = root.ok_or("set needs --root <path>")?;
            let mut stack = json!({"id": id, "profile": profile, "root": root});
            if let Some(p) = provision.filter(|p| *p != root) {
                stack["provision_root"] = json!(p);
            }
            if !deps.is_empty() {
                stack["depends_on"] = json!(deps);
            }
            if gates_always {
                stack["gates_always"] = json!(true);
            }
            Ok(Verb::Set {
                stack,
                local,
                dry_run,
            })
        }
        "remove" => {
            let id = match it.next() {
                Some(id) if !id.starts_with('-') => positional(id)?,
                _ => return Err("remove needs a stack id".to_owned()),
            };
            let mut dry_run = false;
            for a in it {
                match a.as_str() {
                    "--dry-run" if !dry_run => dry_run = true,
                    other => return Err(format!("unexpected argument {other:?}")),
                }
            }
            Ok(Verb::Remove { id, dry_run })
        }
        "apply" => {
            let (mut drop, mut dry_run) = (None, false);
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--dry-run" if !dry_run => dry_run = true,
                    "--drop" if drop.is_none() => {
                        let v = value(&mut it, a)?;
                        let seq = v
                            .parse::<u64>()
                            .ok()
                            .filter(|n| *n >= 1 && v.bytes().all(|b| b.is_ascii_digit()))
                            .ok_or_else(|| {
                                format!("--drop takes a staged seq (1, 2, …), got {v:?}")
                            })?;
                        drop = Some(seq);
                    }
                    other => return Err(format!("unexpected argument {other:?}")),
                }
            }
            Ok(Verb::Apply { drop, dry_run })
        }
        other => Err(format!("unknown verb {other:?}")),
    }
}

/// A `--select` word: `<profile>` or `<profile>:<root>`.
fn selector(word: &str) -> Option<(&str, Option<&str>)> {
    let (profile, root) = match word.split_once(':') {
        Some((p, r)) => (p, Some(r)),
        None => (word, None),
    };
    let root_ok = root.is_none_or(af_decl::schema::is_rel_path);
    (af_decl::schema::is_name(profile) && root_ok).then_some((profile, root))
}

/// The id a confirmed candidate gets: `default` for a single stack (the id
/// `auto` pins, so confirming changes provenance, not the declaration);
/// otherwise derived from its root.
pub(crate) fn candidate_id(root: &str, single: bool, taken: &[String]) -> String {
    if single {
        return "default".to_owned();
    }
    let base: String = if root == "." {
        "root".to_owned()
    } else {
        root.chars()
            .map(|c| {
                let c = c.to_ascii_lowercase();
                if c.is_ascii_lowercase() || c.is_ascii_digit() {
                    c
                } else {
                    '-'
                }
            })
            .collect::<String>()
            .trim_matches('-')
            .chars()
            .take(56)
            .collect()
    };
    let base = if base.is_empty() {
        "stack".to_owned()
    } else {
        base
    };
    let mut id = base.clone();
    let mut n = 2;
    while taken.contains(&id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// A stack declaration with every default spelled out (for comparison).
pub(crate) fn normalized(stack: &Value) -> Value {
    let root = stack["root"].as_str().unwrap_or(".");
    json!({
        "id": stack["id"],
        "profile": stack["profile"],
        "root": root,
        "provision_root": stack["provision_root"].as_str().unwrap_or(root),
        "depends_on": stack.get("depends_on").cloned().unwrap_or_else(|| json!([])),
        "gates_always": stack["gates_always"].as_bool().unwrap_or(false),
    })
}

// --- where ----------------------------------------------------------------------------------

pub(crate) struct Here {
    pub(crate) top: PathBuf,
    pub(crate) linked: bool,
    pub(crate) leader: PathBuf,
    pub(crate) common: PathBuf,
    pub(crate) tool: PathBuf,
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
    let record = match af_install::self_installation() {
        Some(af_install::kitjson::Installed::Present(record)) => record,
        _ => {
            return Err((
                "stack runs from the installed kit binary; run `af install` first".to_owned(),
                2,
            ));
        }
    };
    let tool = record.toolchain_path("git").ok_or_else(|| {
        (
            "git is not pinned in kit.json (toolchain.git); rerun `af install` with git on PATH"
                .to_owned(),
            2,
        )
    })?;
    Ok(Here {
        top: canonical(&location.top),
        linked: location.linked,
        leader: canonical(&leader),
        common: location.common,
        tool,
    })
}

fn declarations(h: &Here) -> Result<Decls, (String, u8)> {
    start::declarations_at(&h.leader, &h.common).map_err(|e| (e.to_string(), 2))
}

/// What the next `start` would pin from `decls` (it runs from the leader).
pub(crate) fn preview(
    h: &Here,
    decls: &Decls,
    views: &[runsel::RunView],
) -> Result<StackPins, Refusal> {
    let previous = start::previous_stack_pin(views);
    start::pin_stacks(
        &h.leader,
        &h.leader,
        &h.tool,
        None,
        decls,
        previous.as_ref(),
    )
}

pub(crate) fn refusal_value(r: &Refusal) -> Value {
    // A refusal that carries project strings (root names, a pin) never echoes
    // a secret-shaped one: the details go, the way out stays (no value).
    let mut r = Refusal {
        rc: r.rc,
        code: r.code,
        message: r.message.clone(),
        extra: r.extra.clone(),
    };
    start::scrub_report_for(&mut r, "confirm");
    let mut v = json!({"code": r.code, "message": r.message});
    for (k, item) in &r.extra {
        v[k] = item.clone();
    }
    v
}

// --- rows -----------------------------------------------------------------------------------

fn gates(profile: &Value) -> Value {
    let total = profile["gates"].as_array().map_or(0, Vec::len);
    let required = required_gate_count(profile);
    json!({"required": required, "optional": total - required})
}

fn rows(pins: &StackPins) -> Vec<Value> {
    pins.stack_pins
        .iter()
        .zip(&pins.pinned)
        .map(|(pin, p)| {
            let mut row = pin.clone();
            row["gates"] = gates(p.profile());
            row["skills_install"] = p.profile()["skills"]["install"]
                .as_array()
                .cloned()
                .map_or_else(|| json!([]), Value::Array);
            row["architecture_contract"] = p.profile()["architecture"]["contract"].clone();
            row
        })
        .collect()
}

pub(crate) fn short_rows(pins: &StackPins) -> Vec<Value> {
    pins.stack_pins
        .iter()
        .map(|s| {
            json!({"id": s["id"], "profile": s["profile"], "root": s["root"],
                   "provision_root": s["provision_root"], "selected_by": s["selected_by"]})
        })
        .collect()
}

fn gate_total(pins: &StackPins) -> Value {
    let (mut r, mut o) = (0, 0);
    for p in &pins.pinned {
        let g = gates(p.profile());
        r += g["required"].as_u64().unwrap_or(0);
        o += g["optional"].as_u64().unwrap_or(0);
    }
    json!({"required": r, "optional": o})
}

fn skills_install(pins: &StackPins) -> Value {
    let mut out: Vec<Value> = Vec::new();
    for p in &pins.pinned {
        for s in p.profile()["skills"]["install"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if !out.contains(s) {
                out.push(s.clone());
            }
        }
    }
    Value::Array(out)
}

fn contracts(pins: &StackPins) -> Value {
    Value::Array(
        pins.pinned
            .iter()
            .map(|p| p.profile()["architecture"]["contract"].clone())
            .collect(),
    )
}

// --- run pins and the status card -----------------------------------------------------------

fn bundle_profile(records: &[Record]) -> Option<&ProfilePin> {
    records.iter().find_map(|r| match &r.payload {
        Payload::BundlePinned(b) => Some(&b.profile),
        _ => None,
    })
}

/// The stacks the latest controller-computed tree evidence affects (the
/// same function `next()` runs), or `None` before any such evidence.
fn affected_of(profile: &ProfilePin, records: &[Record]) -> Option<Vec<String>> {
    let tree = records.iter().rev().find_map(|r| match &r.payload {
        Payload::EvidenceTree(t) if t.sha == t.diff.target_oid => Some(t),
        _ => None,
    })?;
    Some(affected(
        &profile.stacks,
        &tree.changed_paths,
        tree.changed_paths_truncated,
        profile.policy.verify.stacks,
    ))
}

fn selected_by(s: &StackPin) -> String {
    serde_json::to_value(s.selected_by)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// The `status` card line of a run's pinned stacks (R15 §2.6): pin and
/// ledger facts only — no detection, no declaration read.
pub fn card(records: &[Record]) -> Option<String> {
    let profile = bundle_profile(records)?;
    let names: Vec<String> = profile
        .stacks
        .iter()
        .map(|s| format!("{}({}) {}", s.id, s.profile, selected_by(s)))
        .collect();
    let mut parts = vec![format!("stacks: {}", names.join(" "))];
    let unconfirmed = profile
        .stacks
        .iter()
        .filter(|s| selected_by(s) == "auto")
        .count();
    if unconfirmed > 0 {
        parts.push(format!("unconfirmed {unconfirmed}"));
    }
    if profile.stacks.iter().any(|s| s.disagreement.is_some()) {
        parts.push("disagreement".to_owned());
    }
    let mut ignored: Vec<&str> = profile
        .stacks
        .iter()
        .flat_map(|s| s.ignored_overrides.iter().map(String::as_str))
        .collect();
    ignored.sort_unstable();
    ignored.dedup();
    if !ignored.is_empty() {
        parts.push(format!("ignored {}", ignored.join(",")));
    }
    if let Some(reason) = &profile.policy.require_gates_reason {
        parts.push(format!("required gates 0 ({reason})"));
    }
    if let Some(ids) = affected_of(profile, records) {
        parts.push(format!("affected: {}", ids.join(",")));
    }
    Some(parts.join(" · "))
}

fn run_rows(h: &Here, profile: &ProfilePin, records: &[Record]) -> Vec<Value> {
    let affected = affected_of(profile, records);
    profile
        .stacks
        .iter()
        .map(|s| {
            let mut row = serde_json::to_value(s).expect("serialises");
            // Gate counts come from the profile only while it still resolves
            // to the pinned digest (the pin holds no gate list).
            row["gates"] = crate::decl::resolve_profile(&h.leader, &s.profile, Some(&s.id))
                .ok()
                .filter(|r| r.digest == s.digest)
                .map_or(Value::Null, |r| gates(&r.profile));
            row["affected"] = affected
                .as_ref()
                .map_or(Value::Null, |ids| json!(ids.contains(&s.id)));
            row
        })
        .collect()
}

/// The run `list` shows: `--run`, else the run whose live int ws is this
/// checkout. Inside a linked checkout only its own run may be named — a
/// checkout that is no run's int ws names none (§6 v2.10.10, #370).
fn listed_run(
    top: &Path,
    linked: bool,
    views: &[runsel::RunView],
    run: Option<&str>,
) -> Result<Option<String>, (String, u8)> {
    let owner = linked.then(|| runsel::by_checkout(views, top)).flatten();
    match (run, owner) {
        (Some(run), Some(owner)) if owner.run != run => Err((
            format!(
                "run {run} is not the run of this checkout ({}); name it from the leader checkout",
                top.display()
            ),
            2,
        )),
        (Some(run), None) if linked => Err((
            format!(
                "run {run} is not the run of this checkout ({} is no run's integration workspace); name it from the leader checkout",
                top.display()
            ),
            2,
        )),
        (Some(run), _) => Ok(Some(run.to_owned())),
        (None, Some(owner)) => Ok(Some(owner.run.clone())),
        (None, None) => Ok(None),
    }
}

pub(crate) fn listed_run_uses_gate_mode(
    location: &af_git::Location,
    leader: &Path,
    run: Option<&str>,
) -> Option<bool> {
    if !location.linked && run.is_none() {
        return None;
    }
    let views = runsel::all_quiet(leader, &location.common);
    let run = match listed_run(&canonical(&location.top), location.linked, &views, run) {
        Ok(Some(run)) => run,
        Ok(None) => return None,
        Err(_) => return Some(false),
    };
    let uses_mode = views
        .iter()
        .find(|view| view.run == run)
        .and_then(|view| view.records.as_deref())
        .is_some_and(|records| {
            crate::verify::bundle_uses_gate_mode(&location.common, &run, records)
                || bundle_profile(records).is_some_and(|profile| {
                    profile.stacks.iter().any(|s| {
                        crate::decl::resolve_profile(leader, &s.profile, Some(&s.id))
                            .is_ok_and(|resolved| resolved.uses_gate_mode)
                    })
                })
        });
    Some(uses_mode)
}

fn text_rows(rows: &[Value]) -> String {
    let mut out = String::new();
    for r in rows {
        let digest = r["digest"].as_str().unwrap_or("");
        out.push_str(&format!(
            "  {}  {}@{}  root {}  provision {}  {}",
            r["id"].as_str().unwrap_or(""),
            r["profile"].as_str().unwrap_or(""),
            &digest[..digest.len().min(12)],
            r["root"].as_str().unwrap_or(""),
            r["provision_root"].as_str().unwrap_or(""),
            r["selected_by"].as_str().unwrap_or(""),
        ));
        if let Some(g) = r["gates"].as_object() {
            out.push_str(&format!(
                "  gates {}/{}",
                g["required"].as_u64().unwrap_or(0),
                g["optional"].as_u64().unwrap_or(0)
            ));
        }
        if r["affected"] == json!(true) {
            out.push_str("  affected");
        }
        if !r["disagreement"].is_null() {
            out.push_str("  disagreement");
        }
        out.push('\n');
    }
    out
}

fn list(run: Option<&str>, as_json: bool) -> Outcome {
    let h = here()?;
    let views = runsel::all(&h.leader, &h.common);
    if let Some(run) = listed_run(&h.top, h.linked, &views, run)? {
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
        let profile =
            bundle_profile(&records).ok_or_else(|| (format!("run {run} pinned no stacks"), 2))?;
        let rows = run_rows(&h, profile, &records);
        let out = json!({
            "source": "run", "run": run, "stacks": rows,
            "policy": profile.policy,
            "effective_digest": profile.effective_digest,
            "detect_rules_digest": profile.detect_rules_digest,
            "stacks_declaration_digest": profile.stacks_declaration_digest,
            "card": card(&records),
        });
        if as_json {
            return Ok((line(&out), 0));
        }
        let mut text = format!("stacks of run {run}:\n");
        text.push_str(&text_rows(&rows));
        if let Some(c) = card(&records) {
            text.push_str(&format!("{c}\n"));
        }
        return Ok((text, 0));
    }
    let decls = declarations(&h)?;
    let pending = decls.staging.len();
    let out = match preview(&h, &decls, &views) {
        Ok(pins) => json!({
            "source": "next_start", "run": null, "stacks": rows(&pins), "policy": pins.policy,
            "effective_digest": pins.effective_digest,
            "detect_rules_digest": pins.report.detect_rules_digest,
            "stacks_declaration_digest": pins.declaration_digest,
            "banners": pins.banners, "pending": pending, "error": null,
        }),
        Err(r) if r.code == "declaration" => return Err((r.message, 2)),
        Err(r) => json!({
            "source": "next_start", "run": null, "stacks": [], "policy": null,
            "banners": [], "pending": pending, "error": refusal_value(&r),
        }),
    };
    if as_json {
        return Ok((line(&out), 0));
    }
    let mut text = "stacks the next `af start` pins:\n".to_owned();
    text.push_str(&text_rows(out["stacks"].as_array().map_or(&[][..], |v| v)));
    for b in out["banners"].as_array().into_iter().flatten() {
        text.push_str(&format!(
            "  {} {}\n",
            b["code"].as_str().unwrap_or(""),
            b["text"].as_str().unwrap_or("")
        ));
    }
    if pending > 0 {
        text.push_str(&format!("  staging: {pending} pending entries\n"));
    }
    if let Some(e) = out["error"].as_object() {
        text.push_str(&format!(
            "  start would refuse ({}): {}\n",
            e["code"].as_str().unwrap_or(""),
            e["message"].as_str().unwrap_or("")
        ));
    }
    Ok((text, 0))
}

fn check() -> Outcome {
    let h = here()?;
    let (out, _) = check_report(&h)?;
    let code = if out["ok"] == json!(true) { 0 } else { 2 };
    Ok((line(&out), code))
}

/// `af stack check` of `leader` with the git pin `tool`, and the pins of
/// the next `start` when it would succeed — `doctor` (which runs from the
/// origin) reads the same report through the same resolver.
pub(crate) fn check_at(
    leader: &Path,
    common: &Path,
    tool: &Path,
) -> Result<(Value, Option<StackPins>), (String, u8)> {
    let h = Here {
        top: canonical(leader),
        linked: false,
        leader: canonical(leader),
        common: common.to_path_buf(),
        tool: tool.to_path_buf(),
    };
    check_report(&h)
}

fn check_report(h: &Here) -> Result<(Value, Option<StackPins>), (String, u8)> {
    let views = runsel::all(&h.leader, &h.common);
    let decls = declarations(h)?;
    Ok(check_with(h, &decls, &views))
}

fn ctl_for(h: &Here) -> crate::gitctl::Ctl {
    crate::gitctl::Ctl {
        path: h.tool.clone(),
        gitconfig: h.common.join("agent-flow").join("gitconfig"),
    }
}

/// Whether `rel` is in the tree of the leader's `HEAD` (the `af stack check`
/// preview of `start`'s base-tree build-tool rule, §32.x feat/1b-stack-apply);
/// no `HEAD` or a git that does not answer is "absent".
fn in_head(h: &Here, rel: &str) -> bool {
    ctl_for(h)
        .run(
            &h.leader,
            crate::gitctl::Mode::Observe,
            &["cat-file", "-e", &format!("HEAD:{rel}")],
        )
        .is_ok_and(|(code, _, _)| code == 0)
}

fn check_judge_preview(h: &Here, pinned: &[start::Pinned], out: &mut Value) {
    let ctl = ctl_for(h);
    let judge_inputs = crate::judge_rules::from_pinned(pinned);
    let head_tree = match ctl.commit_of(&h.leader, "HEAD") {
        Ok(Some(oid)) => match crate::judge_rules::read_tree(&ctl, &h.leader, &oid) {
            Ok(tree) => tree,
            Err(why) => {
                out["errors"]
                    .as_array_mut()
                    .expect("errors is an array")
                    .push(json!({"code": "git", "message": why}));
                return;
            }
        },
        Ok(None) => Vec::new(),
        Err(why) => {
            out["errors"]
                .as_array_mut()
                .expect("errors is an array")
                .push(json!({"code": "git", "message": why.to_string()}));
            return;
        }
    };
    let mut read_blob = |oid: &str| {
        ctl.observe(&h.leader, &["cat-file", "blob", oid])
            .map_err(|e| e.to_string())
    };
    match crate::judge_rules::check_declared(&judge_inputs, &head_tree, &mut read_blob) {
        Ok(findings) => {
            let errors = out["errors"].as_array_mut().expect("errors is an array");
            for f in findings {
                errors.push(json!({"code": f.code, "message": f.message}));
            }
        }
        Err(why) => {
            out["errors"]
                .as_array_mut()
                .expect("errors is an array")
                .push(json!({"code": "git", "message": why}));
        }
    }
    let link_count = crate::judge_rules::out_of_root_link_count(&judge_inputs, &head_tree);
    if link_count > 0 {
        out["warnings"]
            .as_array_mut()
            .expect("warnings is an array")
            .push(json!({
                "code": "W-LINKS",
                "text": crate::judge_rules::link_banner_text(link_count),
            }));
    }
    match crate::judge_rules::dirty_declaration_paths(&ctl, &h.leader) {
        Ok(dirty) if !dirty.is_empty() => {
            out["warnings"]
                .as_array_mut()
                .expect("warnings is an array")
                .push(json!({
                    "code": "W-DECL-DIRTY",
                    "text": crate::judge_rules::decl_dirty_banner_text(&dirty),
                }));
        }
        Ok(_) => {}
        Err(why) => {
            out["errors"]
                .as_array_mut()
                .expect("errors is an array")
                .push(json!({"code": "git", "message": why}));
        }
    }
}

/// The `af stack check` report of `decls` (and the pins of the next `start`
/// when it would pin): `af stack apply` checks the declarations it is about
/// to write with it.
pub(crate) fn check_with(
    h: &Here,
    decls: &Decls,
    views: &[runsel::RunView],
) -> (Value, Option<StackPins>) {
    let digest = declaration_digest(decls);
    let (mut out, pins) = match preview(h, decls, views) {
        Ok(pins) => (
            json!({
                "ok": true, "errors": [], "warnings": pins.banners, "stacks": rows(&pins),
                "policy": pins.policy, "declaration_digest": digest, "pending": decls.staging.len(),
            }),
            Some(pins),
        ),
        Err(r) => (
            json!({
                "ok": false, "errors": [refusal_value(&r)], "warnings": [], "stacks": [],
                "policy": null, "declaration_digest": digest, "pending": decls.staging.len(),
            }),
            None,
        ),
    };
    // The build-tool and judge-declared rules `start` judges on its base tree, previewed on HEAD's.
    if let Some(p) = &pins {
        if let Err(r) = start::build_tool_conflict(&p.pinned, &mut |rel| in_head(h, rel)) {
            out["errors"]
                .as_array_mut()
                .expect("errors is an array")
                .push(refusal_value(&r));
        }
        check_judge_preview(h, &p.pinned, &mut out);
    }
    // Staged declarations this selection does not use still pass V29.
    for message in start::staged_violations(&h.leader, &h.leader, decls) {
        let errors = out["errors"].as_array_mut().expect("errors is an array");
        if !errors.iter().any(|e| e["message"] == json!(message)) {
            errors.push(json!({"code": "declaration", "message": message}));
        }
    }
    let ok = out["errors"].as_array().is_some_and(Vec::is_empty);
    out["ok"] = json!(ok);
    (out, pins)
}

// --- staging verbs --------------------------------------------------------------------------

/// `stacks_declaration_digest` of `decls` (the staging CAS input, §5).
fn declaration_digest(decls: &Decls) -> String {
    let team = decls.team.as_ref().and_then(|t| t.stacks.as_deref());
    let allow: Vec<String> = decls
        .team
        .as_ref()
        .map(|t| t.envelope.allow_override.clone())
        .unwrap_or_default();
    stacks::declaration_digest(
        team.map(|s| (s, allow.as_slice())),
        decls.local.as_ref(),
        &decls.staging,
    )
}

/// The declared stacks staging applies over: the team's (if any, scope
/// `team`), then the staged entries in order — by id, normalized, with the
/// scope of the entry that declared it last.
fn staged_view(decls: &Decls) -> Vec<(Value, String)> {
    let mut out: Vec<(Value, String)> = decls
        .team
        .as_ref()
        .and_then(|t| t.stacks.as_ref())
        .map(|s| {
            s.iter()
                .map(|s| (normalized(&s.to_json()), "team".to_owned()))
                .collect()
        })
        .unwrap_or_default();
    for e in &decls.staging {
        let id = &e["id"];
        let scope = e["scope"].as_str().unwrap_or("team").to_owned();
        match e["op"].as_str() {
            Some("set") => {
                let n = (normalized(&e["stack"]), scope);
                match out.iter_mut().find(|(s, _)| s["id"] == *id) {
                    Some(slot) => *slot = n,
                    None => out.push(n),
                }
            }
            Some("remove") => out.retain(|(s, _)| s["id"] != *id),
            _ => {}
        }
    }
    out
}

fn team_declared(decls: &Decls) -> bool {
    decls
        .team
        .as_ref()
        .and_then(|t| t.stacks.as_ref())
        .is_some()
}

struct Op {
    op: &'static str,
    id: String,
    stack: Value,
}

fn op_value(o: &Op, scope: &str) -> Value {
    json!({"op": o.op, "id": o.id, "scope": scope, "stack": o.stack})
}

/// `confirm --from-detect`: the ops that make the staged stacks exactly the
/// selected candidates (of the detection of this checkout).
fn confirm_ops(
    h: &Here,
    decls: &Decls,
    select: &[String],
    each_root: bool,
    picked: Option<&mut Vec<String>>,
) -> Result<Vec<Op>, (Value, Option<Value>)> {
    let depth = decls
        .team
        .as_ref()
        .and_then(|t| t.envelope.json.get("detect"))
        .and_then(|d| d.get("max_depth"))
        .and_then(Value::as_u64)
        .map_or(af_core::detect::DEFAULT_MAX_DEPTH, |d| d as u32);
    let report = stack::detect_at(&h.leader, &h.leader, &h.tool, depth).map_err(|e| {
        (
            json!({"code": "detection", "message": format!("stack detection: {e}")}),
            None,
        )
    })?;
    let candidates = serde_json::to_value(&report.candidates).expect("serialises");
    let fail = |code: &str, message: String| {
        (
            json!({"code": code, "message": message}),
            Some(candidates.clone()),
        )
    };
    let usable: Vec<&af_core::detect::Candidate> = report
        .candidates
        .iter()
        .filter(|c| c.confidence != af_core::detect::Confidence::Error && c.profile.is_some())
        .collect();
    // An ambiguous detection without `--select`: on a terminal the picker
    // asks, and the chosen rows become the `--select` words (§32.x
    // feat/1b-stack-apply); elsewhere the refusal below, unchanged.
    let ambiguous = report
        .candidates
        .iter()
        .any(|c| c.confidence != af_core::detect::Confidence::Exact);
    let mut select = select.to_vec();
    if let Some(picked) = picked
        && select.is_empty()
        && ambiguous
        && !usable.is_empty()
        && crate::picker::available()
    {
        let rows: Vec<String> = usable
            .iter()
            .map(|c| {
                let confidence = serde_json::to_value(c.confidence)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default();
                let signals: Vec<String> = c.signals.iter().map(|s| s.path.clone()).collect();
                format!(
                    "{}  {}  ({confidence}; signals: {})",
                    c.profile.as_deref().unwrap_or(""),
                    c.root,
                    signals.join(", ")
                )
            })
            .collect();
        match crate::picker::choose(
            "stack detection is ambiguous — choose the stacks to confirm:",
            &rows,
        ) {
            Ok(chosen) => {
                select = chosen
                    .iter()
                    .map(|&i| {
                        format!(
                            "{}:{}",
                            usable[i].profile.as_deref().unwrap_or(""),
                            usable[i].root
                        )
                    })
                    .collect();
                picked.clone_from(&select);
            }
            Err(why) => {
                return Err(fail(
                    "cancelled",
                    format!("the picker chose nothing ({why}); nothing was staged"),
                ));
            }
        }
    }
    let select = select.as_slice();
    let chosen: Vec<&af_core::detect::Candidate> = if select.is_empty() {
        if report.candidates.is_empty() {
            return Err(fail(
                "no_candidates",
                "detection found no stack signals; declare one with `af stack set <id> --profile <p> --root <path>`".to_owned(),
            ));
        }
        if report
            .candidates
            .iter()
            .any(|c| c.confidence != af_core::detect::Confidence::Exact)
        {
            return Err(fail(
                "ambiguous_stacks",
                "detection is ambiguous or has damaged signal files; choose with \
                 `af stack confirm --from-detect --select <profile>[:<root>]`"
                    .to_owned(),
            ));
        }
        usable.clone()
    } else {
        let mut out: Vec<&af_core::detect::Candidate> = Vec::new();
        for word in select {
            let Some((profile, root)) = selector(word) else {
                return Err(fail(
                    "selector",
                    format!("--select takes <profile>[:<root>], got {word:?}"),
                ));
            };
            let hits: Vec<&&af_core::detect::Candidate> = usable
                .iter()
                .filter(|c| {
                    c.profile.as_deref() == Some(profile) && root.is_none_or(|r| c.root == r)
                })
                .collect();
            match hits.as_slice() {
                [one] => {
                    if out.iter().any(|c| std::ptr::eq(*c, **one)) {
                        return Err(fail(
                            "selector",
                            format!("--select {word:?} names a candidate twice"),
                        ));
                    }
                    out.push(one);
                }
                [] => {
                    return Err(fail(
                        "selector",
                        format!("--select {word:?} names no detected candidate"),
                    ));
                }
                _ => {
                    return Err(fail(
                        "selector",
                        format!(
                            "--select {word:?} names several candidates; add the root (<profile>:<root>)"
                        ),
                    ));
                }
            }
        }
        out
    };
    // `--each-root`: `confirm` replaces the staged selection with the set it
    // is given, so a set that leaves a detected root out (or takes one twice)
    // would drop a stack the agent never meant to drop.
    if each_root {
        let mut roots: Vec<&str> = Vec::new();
        for c in &usable {
            if !roots.contains(&c.root.as_str()) {
                roots.push(&c.root);
            }
        }
        for root in roots {
            match chosen.iter().filter(|c| c.root == root).count() {
                1 => {}
                0 => {
                    return Err(fail(
                        "selector",
                        format!("--each-root: the detected root {root:?} is not selected"),
                    ));
                }
                _ => {
                    return Err(fail(
                        "selector",
                        format!("--each-root: the detected root {root:?} is selected twice"),
                    ));
                }
            }
        }
    }
    let single = chosen.len() == 1;
    let current = staged_view(decls);
    // A candidate already declared with the same (profile, root) keeps its
    // id and needs no op: confirming what the team pins changes nothing
    // (same effective digest on every clone, v2.10.12 §32.12).
    let declared = |c: &af_core::detect::Candidate| {
        current
            .iter()
            .find(|(s, scope)| {
                scope == "team"
                    && s["root"].as_str() == Some(c.root.as_str())
                    && s["profile"].as_str() == c.profile.as_deref()
            })
            .and_then(|(s, _)| s["id"].as_str().map(str::to_owned))
    };
    let mut ids: Vec<String> = chosen.iter().filter_map(|c| declared(c)).collect();
    let mut targets: Vec<Value> = Vec::new();
    for c in &chosen {
        if declared(c).is_some() {
            continue;
        }
        let id = candidate_id(&c.root, single, &ids);
        ids.push(id.clone());
        targets.push(json!({"id": id, "profile": c.profile, "root": c.root}));
    }
    let mut ops = Vec::new();
    for (s, _) in &current {
        let id = s["id"].as_str().unwrap_or("");
        if !ids.iter().any(|i| i == id) {
            ops.push(Op {
                op: "remove",
                id: id.to_owned(),
                stack: Value::Null,
            });
        }
    }
    for t in targets {
        let id = t["id"].as_str().unwrap_or("").to_owned();
        let same = current
            .iter()
            .any(|(s, scope)| scope == "team" && s["id"] == t["id"] && *s == normalized(&t));
        if !same {
            ops.push(Op {
                op: "set",
                id,
                stack: t,
            });
        }
    }
    Ok(ops)
}

pub(crate) fn confirm_uses_gate_mode(
    h: &Here,
    decls: &Decls,
    select: &[String],
    each_root: bool,
) -> bool {
    confirm_ops(h, decls, select, each_root, None).is_ok_and(|ops| {
        ops.iter()
            .filter(|op| op.op == "set" && secret_op(op).is_none())
            .any(|op| {
                op.stack["profile"].as_str().is_some_and(|profile| {
                    crate::decl::resolve_profile(&h.leader, profile, Some(&op.id))
                        .is_ok_and(|resolved| resolved.uses_gate_mode)
                })
            })
    })
}

/// The first secret-shaped string of an op (`None` = clean): its id and
/// every string of its stack.
fn secret_op(o: &Op) -> Option<&'static str> {
    let shaped = |v: &str| af_core::secret::secret_shaped(v).is_some();
    if shaped(&o.id) {
        return Some("stack id");
    }
    for key in ["id", "profile", "root", "provision_root"] {
        if o.stack[key].as_str().is_some_and(shaped) {
            return Some("stack field");
        }
    }
    o.stack["depends_on"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(shaped)
        .then_some("stack dependency")
}

fn now_entry(o: &Op, scope: &str) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("op".into(), json!(o.op));
    m.insert("scope".into(), json!(scope));
    m.insert("id".into(), json!(o.id));
    m.insert("stack".into(), o.stack.clone());
    m.insert("by".into(), json!(principal::derive().kind()));
    m.insert("ts".into(), json!(crate::now_rfc3339()));
    m
}

fn staging_verb(verb: &Verb) -> Outcome {
    let h = here()?;
    let views = runsel::all(&h.leader, &h.common);
    let mut decls = declarations(&h)?;
    let expected = declaration_digest(&decls);
    let (name, dry_run, scope) = match verb {
        Verb::Confirm { dry_run, .. } => ("confirm", *dry_run, "team"),
        Verb::Set { local, dry_run, .. } => {
            ("set", *dry_run, if *local { "local" } else { "team" })
        }
        Verb::Remove { dry_run, .. } => ("remove", *dry_run, "team"),
        _ => unreachable!("not a staging verb"),
    };
    let mut errors: Vec<Value> = Vec::new();
    let mut candidates: Option<Value> = None;
    let mut picked: Vec<String> = Vec::new();
    let ops: Vec<Op> = match verb {
        Verb::Confirm {
            select, each_root, ..
        } => match confirm_ops(&h, &decls, select, *each_root, Some(&mut picked)) {
            Ok(ops) => ops,
            Err((e, c)) => {
                errors.push(e);
                candidates = c;
                Vec::new()
            }
        },
        Verb::Set { stack, .. } => {
            let id = stack["id"].as_str().unwrap_or("").to_owned();
            let current = staged_view(&decls);
            let same = current
                .iter()
                .any(|(s, sc)| *s == normalized(stack) && sc == scope);
            if same {
                Vec::new()
            } else {
                vec![Op {
                    op: "set",
                    id,
                    stack: stack.clone(),
                }]
            }
        }
        Verb::Remove { id, .. } => {
            if staged_view(&decls)
                .iter()
                .any(|(s, _)| s["id"] == json!(id))
            {
                vec![Op {
                    op: "remove",
                    id: id.clone(),
                    stack: Value::Null,
                }]
            } else {
                errors.push(json!({
                    "code": "unknown_stack",
                    "message": format!("stack {id:?} is declared neither by the team nor in staging; nothing to remove"),
                }));
                Vec::new()
            }
        }
        _ => unreachable!(),
    };
    // Every op the verb made — not only its arguments: `confirm` derives
    // remove ids from existing declarations (re-review Codex 1).
    if let Some(field) = ops.iter().find_map(secret_op) {
        let out = json!({
            "change": "stack", "verb": name, "dry_run": dry_run, "ops": [],
            "errors": [{"code": "secret_shaped", "message": format!(
                "a {field} of this change is secret-shaped (value not shown); nothing was staged")}],
            "warnings": [],
        });
        return Ok((line(&out), 2));
    }
    let before = preview(&h, &decls, &views);
    let mut warnings: Vec<Value> = Vec::new();
    let mut after_pins: Option<StackPins> = None;
    let mut after_error: Option<Value> = None;
    if errors.is_empty() {
        let violations_before = start::staged_violations(&h.leader, &h.leader, &decls);
        let base = decls.staging.len() as u64;
        for (i, o) in ops.iter().enumerate() {
            let mut entry = now_entry(o, scope);
            entry.insert("seq".into(), json!(base + i as u64 + 1));
            entry.insert("expected_declaration_digest".into(), json!(expected));
            decls.staging.push(Value::Object(entry));
        }
        // Zero stacks once the team allows staging (or now): refused even
        // while the team ignores staging, so the state never arises.
        if team_declared(&decls) && staged_view(&decls).is_empty() {
            errors.push(refusal_value(&start::no_stacks()));
        }
        match preview(&h, &decls, &views) {
            Ok(pins) => {
                warnings.extend(pins.banners.iter().cloned());
                after_pins = Some(pins);
                // V29 over staged declarations this selection does not use.
                for message in start::staged_violations(&h.leader, &h.leader, &decls) {
                    if violations_before.contains(&message) {
                        continue;
                    }
                    let v = json!({"code": "declaration", "message": message});
                    if name == "remove" {
                        warnings.push(v);
                    } else {
                        errors.push(v);
                    }
                }
            }
            Err(r) => {
                let v = refusal_value(&r);
                if name == "remove" && r.code != "no_stacks" {
                    // Withdrawing a declaration never blocks — except the last
                    // stack; the next start decides again.
                    warnings.push(v.clone());
                } else if !errors.contains(&v) {
                    errors.push(v.clone());
                }
                after_error = Some(v);
            }
        }
        if decls
            .team
            .as_ref()
            .and_then(|t| t.stacks.as_ref())
            .is_none()
            && std::env::var("AGENT_FLOW_PROFILE").is_ok_and(|v| !v.is_empty())
        {
            warnings.push(json!({
                "code": "W-ENV",
                "text": "AGENT_FLOW_PROFILE is set: without a team declaration the next start pins it before staging",
            }));
        }
    }
    let side = |pins: Option<&StackPins>, error: Option<Value>| -> Value {
        match pins {
            Some(p) => json!({"stacks": short_rows(p), "error": null}),
            None => json!({"stacks": [], "error": error}),
        }
    };
    let before_value = match &before {
        Ok(p) => side(Some(p), None),
        Err(r) => side(None, Some(refusal_value(r))),
    };
    let mut out = json!({
        "change": "stack",
        "verb": name,
        "dry_run": dry_run,
        "applies": if dry_run { "preview" } else { "staged" },
        "ops": ops.iter().map(|o| op_value(o, scope)).collect::<Vec<_>>(),
        "before": before_value,
        "after": side(after_pins.as_ref(), after_error),
        "gates": {
            "before": before.as_ref().ok().map(gate_total),
            "after": after_pins.as_ref().map(gate_total),
        },
        "skills_install": {
            "before": before.as_ref().ok().map(skills_install),
            "after": after_pins.as_ref().map(skills_install),
        },
        "architecture_contract": {
            "before": before.as_ref().ok().map(contracts),
            "after": after_pins.as_ref().map(contracts),
        },
        "treatment": "unchanged",
        "active_runs": views.iter().filter(|v| v.active).map(|v| v.run.clone()).collect::<Vec<_>>(),
        "note": "진행 중 run의 pin은 불변 — 다음 `af start`부터(staged)",
        "warnings": warnings,
        "errors": errors,
        "expected_declaration_digest": expected,
    });
    if let Some(c) = candidates {
        out["candidates"] = c;
    }
    if name == "confirm" {
        out["source_checkout"] = json!(h.leader);
    }
    if !picked.is_empty() {
        out["picked"] = json!(picked);
    }
    if !out["errors"].as_array().is_some_and(Vec::is_empty) {
        if name == "confirm" && start::any_secret(&out) {
            // The detection (root names), a selector or any preview detail may
            // hold a secret-shaped string: report the first code, nothing else.
            let code = out["errors"][0]["code"].clone();
            out = json!({
                "change": "stack", "verb": name, "dry_run": dry_run, "ops": [],
                "errors": [{"code": code, "message": start::withheld_message(
                    "the stack confirmation was refused", "confirm")}],
                "warnings": [],
            });
        }
        return Ok((line(&out), 2));
    }
    if dry_run {
        return Ok((line(&out), 0));
    }
    let entries: Vec<Map<String, Value>> = ops.iter().map(|o| now_entry(o, scope)).collect();
    let (leader, common) = (h.leader.clone(), h.common.clone());
    let current = move |locked: &staging::Staging| -> Result<String, DeclError> {
        let mut now = start::declarations_at(&leader, &common)?;
        now.staging = locked.entries.clone();
        Ok(declaration_digest(&now))
    };
    let timeout = crate::seams::lock_deadline(std::time::Duration::from_secs(60));
    let stag_timed = crate::control::TimedLock::acquire_until(
        &staging::lock_path(&h.common, Kind::Stacks),
        "stack-staging",
        std::time::Instant::now() + timeout,
        crate::control::HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|e| match e {
        crate::control::LockError::Busy(m) => (
            format!(
                "busy: {}: {m}",
                staging::path(&h.common, Kind::Stacks).display()
            ),
            3,
        ),
        crate::control::LockError::Io(ioe) => (
            format!(
                "{}: {ioe}",
                staging::path(&h.common, Kind::Stacks).display()
            ),
            1,
        ),
    })?;
    stag_timed.verify_lock_inode().map_err(|ioe| {
        (
            format!(
                "{}: {ioe}",
                staging::path(&h.common, Kind::Stacks).display()
            ),
            1,
        )
    })?;
    match staging::append_all_prelocked_in(
        stag_timed.dir_fd(),
        &h.common,
        Kind::Stacks,
        entries,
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
                    "the stack declaration changed since preview (expected {expected}, now {current}); preview again — nothing was written"
                ),
            }]);
            Ok((line(&out), 2))
        }
        Err(AppendError::Invalid(e)) => Err((e.to_string(), 2)),
        Err(AppendError::Io(e)) if e.kind() == std::io::ErrorKind::TimedOut => Err((
            format!(
                "busy: {}: {e}",
                staging::path(&h.common, Kind::Stacks).display()
            ),
            3,
        )),
        Err(AppendError::Io(e)) => Err((
            format!("{}: {e}", staging::path(&h.common, Kind::Stacks).display()),
            1,
        )),
    }
}

/// `af stack <verb> …` other than `detect`.
pub fn run(args: &[String]) -> Outcome {
    let outcome = run_verb(args);
    // `confirm` reads project text (root names, declaration keys) and echoes
    // parts of it; whatever path it returns by — a refusal report, a schema
    // error, a usage error — passes this one boundary before it is printed.
    if args.first().is_some_and(|verb| verb == "confirm") {
        return scrub_confirm(outcome);
    }
    outcome
}

fn run_verb(args: &[String]) -> Outcome {
    let verb = parse(args).map_err(usage)?;
    match &verb {
        Verb::List { run, json } => list(run.as_deref(), *json),
        Verb::Check => check(),
        Verb::Apply { drop, dry_run } => crate::stack_apply::run(*drop, *dry_run),
        Verb::Help => Ok((format!("{USAGE}\n"), 0)),
        _ => staging_verb(&verb),
    }
}

/// Whether any text of a confirm output is secret-shaped: the raw text, and
/// every string of each JSON line (a key counts too).
fn output_has_secret(text: &str) -> bool {
    af_core::secret::secret_shaped(text).is_some()
        || text
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .any(|v| start::any_secret(&v))
}

/// The single exit of `af stack confirm`: an output with a secret-shaped
/// string is replaced by the code and a value-free message (a clean output
/// passes byte for byte).
fn scrub_confirm(outcome: Outcome) -> Outcome {
    let message = start::withheld_message("the stack confirmation was refused", "confirm");
    match outcome {
        // A success (rc 0) was applied or previewed: say that, without the
        // values — never "refused".
        Ok((text, 0)) if output_has_secret(&text) => {
            let first = text
                .lines()
                .find_map(|l| serde_json::from_str::<Value>(l).ok())
                .unwrap_or(Value::Null);
            let dry_run = first["dry_run"].as_bool();
            let applied = if dry_run == Some(true) {
                "previewed"
            } else {
                "applied"
            };
            let out = json!({
                "change": "stack", "verb": "confirm", "dry_run": dry_run,
                "staged": dry_run == Some(false) && first.get("staged").is_some(),
                "ops_count": first["ops"].as_array().map(Vec::len),
                "details_withheld": true,
                "message": format!(
                    "the confirmation was {applied}; a value in the report is secret-shaped, so its details are withheld — run `af stack list` to review"
                ),
            });
            Ok((line(&out), 0))
        }
        Ok((text, rc)) if output_has_secret(&text) => {
            let code = text
                .lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .find_map(|v| v["errors"][0]["code"].as_str().map(str::to_owned))
                .unwrap_or_else(|| "secret_shaped".to_owned());
            let out = json!({
                "change": "stack", "verb": "confirm", "ops": [],
                "errors": [{"code": code, "message": message}], "warnings": [],
            });
            Ok((line(&out), rc))
        }
        Err((text, rc)) if output_has_secret(&text) => Err((format!("stack: {message}"), rc)),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    const ID: &str = "0192f3a4-5b6c-7000-8000-000000000001";

    #[test]
    fn the_confirm_boundary_withholds_a_secret_and_passes_a_clean_output_unchanged() {
        let secret = format!("ghp_{}", "a1B2c3D4e5".repeat(4));
        let clean = Ok((line(&json!({"errors": [{"code": "x", "message": "m"}]})), 2));
        assert_eq!(scrub_confirm(clean.clone()), clean);
        let clean_err: Outcome = Err(("stack: unknown keys: a, b".to_owned(), 2));
        assert_eq!(scrub_confirm(clean_err.clone()), clean_err);
        // A usage/schema error text, a refusal report, even a success line.
        let Err((text, rc)) = scrub_confirm(Err((format!("x.yaml:2: unknown keys: {secret}"), 2)))
        else {
            panic!("an error stays an error");
        };
        assert!(
            !text.contains("ghp_") && text.contains("withheld") && rc == 2,
            "{text}"
        );
        let report = line(
            &json!({"errors": [{"code": "selector", "message": "m"}], "candidates": [{"root": secret}]}),
        );
        let Ok((text, rc)) = scrub_confirm(Ok((report, 2))) else {
            panic!("a report stays a report");
        };
        assert!(
            !text.contains("ghp_") && text.contains("\"selector\"") && rc == 2,
            "{text}"
        );
        // A success stays a success (rc 0): staged or previewed, never "refused", no value.
        let applied = line(
            &json!({"dry_run": false, "staged": [1], "ops": [{"op": "set"}, {"op": "remove"}], "source_checkout": secret}),
        );
        let Ok((text, rc)) = scrub_confirm(Ok((applied, 0))) else {
            panic!("a report stays a report");
        };
        let body: Value = serde_json::from_str(text.trim()).unwrap();
        assert!(
            !text.contains("ghp_") && !text.contains("refused") && rc == 0,
            "{text}"
        );
        assert_eq!(body["details_withheld"], json!(true));
        assert_eq!(
            (body["staged"].clone(), body["ops_count"].clone()),
            (json!(true), json!(2))
        );
        assert!(body["message"].as_str().unwrap().contains("applied"));
        let preview =
            line(&json!({"dry_run": true, "ops": [{"op": "set"}], "source_checkout": secret}));
        let Ok((text, rc)) = scrub_confirm(Ok((preview, 0))) else {
            panic!("a report stays a report");
        };
        let body: Value = serde_json::from_str(text.trim()).unwrap();
        assert!(
            !text.contains("ghp_") && rc == 0 && body["staged"] == json!(false),
            "{text}"
        );
        assert!(body["message"].as_str().unwrap().contains("previewed"));
        // An unparseable success still reports truthfully.
        let Ok((text, rc)) = scrub_confirm(Ok((format!("done {secret}\n"), 0))) else {
            panic!("a report stays a report");
        };
        assert!(
            !text.contains("ghp_") && rc == 0 && text.contains("details_withheld"),
            "{text}"
        );
    }

    #[test]
    fn options_are_exact_and_paths_are_checkout_relative() {
        assert_eq!(
            parse(&words(&["list", "--json", "--run", ID])),
            Ok(Verb::List {
                run: Some(ID.to_owned()),
                json: true
            })
        );
        assert_eq!(parse(&words(&["check"])), Ok(Verb::Check));
        assert_eq!(
            parse(&words(&["apply", "--dry-run", "--drop", "2"])),
            Ok(Verb::Apply {
                drop: Some(2),
                dry_run: true
            })
        );
        assert_eq!(
            parse(&words(&[
                "confirm",
                "--select",
                "python:.",
                "--from-detect",
                "--dry-run"
            ])),
            Ok(Verb::Confirm {
                select: vec!["python:.".to_owned()],
                dry_run: true,
                each_root: false
            })
        );
        assert_eq!(
            parse(&words(&[
                "confirm",
                "--from-detect",
                "--each-root",
                "--select",
                "python:."
            ])),
            Ok(Verb::Confirm {
                select: vec!["python:.".to_owned()],
                dry_run: false,
                each_root: true
            })
        );
        assert!(
            parse(&words(&[
                "confirm",
                "--from-detect",
                "--each-root",
                "--each-root"
            ]))
            .is_err()
        );
        let Ok(Verb::Set { stack, local, .. }) = parse(&words(&[
            "set",
            "api",
            "--root",
            "services/api",
            "--profile",
            "python",
            "--provision-root",
            ".",
            "--depends-on",
            "web",
            "--local",
        ])) else {
            panic!("set parses");
        };
        assert!(local);
        assert_eq!(
            stack,
            json!({"id": "api", "profile": "python", "root": "services/api",
                   "provision_root": ".", "depends_on": ["web"]})
        );
        for bad in [
            &["list", "--run", "x"][..],
            &["list", "--json", "--json"],
            &["check", "--json"],
            &["confirm"],
            &["confirm", "--from-detect", "--select", "a", "--select", "a"],
            &["set", "Api", "--profile", "p", "--root", "."],
            &["set", "api", "--profile", "p"],
            &["set", "api", "--root", "."],
            &["set", "api", "--profile", "p", "--root", "../x"],
            &["set", "api", "--profile", "p", "--root", "/abs"],
            &["set", "api", "--profile", "p", "--root", "a/./b"],
            &["set", "api", "--profile", "p", "--root", "a", "--root", "b"],
            &["set", "api", "--profile", "p", "--root", ".", "--force"],
            &["set", "--profile", "p", "--root", "."],
            &["remove"],
            &["remove", "a", "--local"],
            &["apply", "--drop"],
            &["apply", "--drop", "0"],
            &["apply", "--drop", "+1"],
            &["apply", "--drop", "1", "--drop", "2"],
            &["apply", "--dry-run", "--dry-run"],
            &["apply", "--local"],
            &[],
        ] {
            assert!(parse(&words(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn secret_shaped_arguments_are_refused_without_echoing_them() {
        let secret = "sk-ant-api03abcdefghijkl";
        for args in [
            &["set", secret, "--profile", "p", "--root", "."][..],
            &["set", "a", "--profile", secret, "--root", "."],
            &["set", "a", "--profile", "p", "--root", secret],
            &[
                "set",
                "a",
                "--profile",
                "p",
                "--root",
                ".",
                "--provision-root",
                secret,
            ],
            &[
                "set",
                "a",
                "--profile",
                "p",
                "--root",
                ".",
                "--depends-on",
                secret,
            ],
            &["confirm", "--from-detect", "--select", secret],
            &["remove", secret],
        ] {
            let error = parse(&words(args)).expect_err("refused");
            assert!(error.contains("secret-shaped"), "{args:?}: {error}");
            assert!(!error.contains(secret), "{args:?}: {error}");
        }
    }

    #[test]
    fn selectors_name_a_profile_and_optionally_its_root() {
        assert_eq!(selector("python"), Some(("python", None)));
        assert_eq!(
            selector("nextjs:apps/web"),
            Some(("nextjs", Some("apps/web")))
        );
        assert_eq!(selector("python:."), Some(("python", Some("."))));
        assert_eq!(selector("python:../x"), None);
        assert_eq!(selector("Py"), None);
    }

    #[test]
    fn confirmed_ids_are_default_for_one_stack_and_root_derived_otherwise() {
        assert_eq!(candidate_id("services/api", true, &[]), "default");
        assert_eq!(candidate_id("services/api", false, &[]), "services-api");
        assert_eq!(candidate_id(".", false, &[]), "root");
        assert_eq!(
            candidate_id("Apps/Web", false, &["apps-web".to_owned()]),
            "apps-web-2"
        );
        assert!(af_decl::schema::is_name(&candidate_id(
            &"a".repeat(80),
            false,
            &[]
        )));
    }

    #[test]
    fn normalized_spells_out_every_default() {
        assert_eq!(
            normalized(&json!({"id": "a", "profile": "p", "root": "x"})),
            json!({"id": "a", "profile": "p", "root": "x", "provision_root": "x",
                   "depends_on": [], "gates_always": false})
        );
    }
}
