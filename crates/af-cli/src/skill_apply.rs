//! `af skill apply [--drop <seq>]` and `af skill remove <name> [--detach]` —
//! the skill application layer (design §32.x `feat/1b-skill-apply`, §6
//! `skill apply`; skill-sources r1 §3.1·§4·§5·§7.4).
//!
//! Install grade: the leader checkout only, never for a CI principal, under
//! the install lease, never while any run is active. `apply` moves the
//! staged entries (in `seq` order, idempotently) into `team.yaml` /
//! `skills.local.yaml` with the line-level edits of [`af_decl::edit`],
//! checks that the next `start` resolves the same node sets (the order may
//! change: `W-SKILL-ORDER`), syncs the derived host copies of every attached
//! skill ([`af_install::skill_export`]) with their ownership record and
//! exclude block, and consumes the staging — all as one
//! [`af_install::txn`] transaction (journal intent → changes → committed;
//! a failure rolls back, a death resumes on the next run). `--drop` removes
//! one staged entry; `remove` deletes a skill's declarations and the copies
//! this layer owns (byte-exact backup first). `--dry-run` computes the same
//! change, refuses the same way and writes nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use af_decl::edit;
use af_decl::staging::{self, Kind};
use af_install::fsutil::{self, Root};
use af_install::kitjson::{Installed, KitRecord, Layout};
use af_install::skill_export;
use af_install::txn::{self, Change};
use serde_json::{Map, Value, json};

use crate::principal::{self, Principal};
use crate::skill_cmd::{self, Here};
use crate::skillset::{self, Finding, Set, Skill};
use crate::start::{self, Decls, Overrides};

pub const TEAM: &str = ".agent-flow/team.yaml";
pub const LOCAL: &str = ".agent-flow/skills.local.yaml";
use af_install::skill_export::{BACKUPS, JOURNAL, RECORD as EXPORTS, dir_of, exclude_with};
const STAGING: &str = ".git/agent-flow/skills-staging.json";
const EXCLUDE: &str = ".git/info/exclude";
/// The install entry skill: linked by `af install`, never exported here.
const ENTRY: &str = "agent-flow";

type Outcome = Result<(String, u8), (String, u8)>;

#[derive(Debug, PartialEq, Eq)]
pub enum Verb {
    Apply {
        composition: Option<String>,
        drop: Option<u64>,
        dry_run: bool,
    },
    Remove {
        name: String,
        detach: bool,
        dry_run: bool,
    },
}

fn finding(code: &'static str, message: impl Into<String>) -> Finding {
    Finding {
        code,
        message: message.into(),
        refusal: None,
        reason: None,
    }
}

// --- the gates of an install-grade verb -----------------------------------------------------------

pub(crate) struct Ready {
    pub(crate) h: Here,
    pub(crate) root: Root,
    pub(crate) record: KitRecord,
    pub(crate) principal: Principal,
    _lease: Option<af_install::install::Lease>,
}

pub(crate) fn ready(dry_run: bool) -> Result<Ready, (String, u8)> {
    let h = skill_cmd::here()?;
    if h.linked || h.top != h.leader {
        return Err((
            format!(
                "skill: the application layer runs in the leader checkout {} only, not in a linked worktree (#15); nothing was written",
                h.leader.display()
            ),
            2,
        ));
    }
    let principal = principal::check_apply_principal("skill")?;
    let layout = Layout::new(&h.leader, &h.common);
    let record = match af_install::kitjson::read(&layout) {
        Installed::Present(record) => record,
        Installed::Missing => {
            return Err((
                "skill: agent-flow is not installed here — run `af install` first".to_owned(),
                2,
            ));
        }
        Installed::Damaged(why) => {
            return Err((
                format!("skill: the installation is damaged ({why}) — `af install --recover`"),
                2,
            ));
        }
    };
    let root = Root::open(&h.leader).map_err(|e| (format!("{}: {e}", h.leader.display()), 1))?;
    let lease = if dry_run {
        None
    } else {
        Some(
            af_install::install::take_lease(&root, &layout)
                .map_err(|e| (format!("skill: {e}"), 2))?,
        )
    };
    let runs = af_install::active::runs(&h.leader, &layout.runtime())
        .map_err(|e| (format!("skill: cannot judge the runs: {e}"), 1))?;
    if let Some(run) = runs.iter().find(|r| r.active()) {
        return Err((
            format!(
                "skill: run {} is active ({}) — the application layer writes nothing while any run is active; finish or `af abort` it first",
                run.run,
                run.why()
            ),
            2,
        ));
    }
    Ok(Ready {
        h,
        root,
        record,
        principal,
        _lease: lease,
    })
}

/// A declaration file as the transaction will see it: read without
/// following a symlink (a symlink or a non-regular file is refused).
pub(crate) fn read_decl(root: &Root, rel: &str) -> Result<Option<Vec<u8>>, (String, u8)> {
    root.read(Path::new(rel)).map_err(|e| {
        (
            format!("skill: {rel}: {e} — the application layer never writes through a symlink; nothing was written"),
            2,
        )
    })
}

fn text_of(bytes: &Option<Vec<u8>>, rel: &str) -> Result<Option<String>, Finding> {
    match bytes {
        None => Ok(None),
        Some(b) => String::from_utf8(b.clone())
            .map(Some)
            .map_err(|_| edit_refusal(rel, "not UTF-8")),
    }
}

pub(crate) fn edit_refusal(rel: &str, why: &str) -> Finding {
    finding(
        "declaration_edit",
        format!("cannot edit {rel} safely ({why}) — edit it by hand, then `af skill check`"),
    )
}

fn doc(text: &Option<String>) -> Value {
    text.as_deref()
        .filter(|t| !t.trim().is_empty())
        .and_then(|t| af_decl::yaml::load(t.as_bytes(), "doc", 0).ok())
        .map(|n| n.to_json())
        .unwrap_or(Value::Null)
}

fn listed(doc: &Value, section: &str, comp: &str, node: &str, name: &str) -> bool {
    doc[section][comp][node]
        .as_array()
        .is_some_and(|a| a.iter().any(|v| v == name))
}

// --- the declaration model ------------------------------------------------------------------------

/// The two declaration files being edited (text, `None` = absent).
struct Files {
    team: Option<String>,
    local: Option<String>,
}

impl Files {
    fn push(&mut self, team: bool, path: &[&str], name: &str) -> Result<(), Finding> {
        let (slot, rel) = if team {
            (&mut self.team, TEAM)
        } else {
            (&mut self.local, LOCAL)
        };
        let text = slot.clone().unwrap_or_else(|| "schema: 1\n".to_owned());
        *slot = Some(edit::list_push(&text, path, name).map_err(|e| edit_refusal(rel, &e))?);
        Ok(())
    }
    fn remove(&mut self, team: bool, path: &[&str], name: &str) -> Result<(), Finding> {
        let (slot, rel) = if team {
            (&mut self.team, TEAM)
        } else {
            (&mut self.local, LOCAL)
        };
        if let Some(text) = slot.clone() {
            *slot = Some(edit::list_remove(&text, path, name).map_err(|e| edit_refusal(rel, &e))?);
        }
        Ok(())
    }
}

/// Apply one staged entry to the files (design §32.x: sequential and
/// idempotent — an entry already reflected changes nothing).
fn apply_entry(files: &mut Files, entry: &Value, default_comp: &str) -> Result<(), Finding> {
    let comp = entry["composition"].as_str().unwrap_or(default_comp);
    let name = entry["name"].as_str().unwrap_or("");
    let node = entry["node"].as_str();
    let team_scope = entry["scope"] == "team";
    let attach = |files: &mut Files, team_scope: bool, node: &str| -> Result<(), Finding> {
        let (team, local) = (doc(&files.team), doc(&files.local));
        if listed(&local, "detach", comp, node, name) {
            files.remove(false, &["detach", comp, node], name)
        } else if listed(&team, "attach", comp, node, name)
            || listed(&local, "attach", comp, node, name)
        {
            Ok(())
        } else {
            files.push(team_scope, &["attach", comp, node], name)
        }
    };
    match entry["op"].as_str() {
        Some("attach") => attach(files, team_scope, node.unwrap_or("")),
        Some("detach") => {
            let node = node.unwrap_or("");
            let (team, local) = (doc(&files.team), doc(&files.local));
            if listed(&local, "attach", comp, node, name) {
                files.remove(false, &["attach", comp, node], name)
            } else if listed(&team, "attach", comp, node, name) {
                if team_scope {
                    files.remove(true, &["attach", comp, node], name)
                } else if listed(&local, "detach", comp, node, name) {
                    Ok(())
                } else {
                    files.push(false, &["detach", comp, node], name)
                }
            } else {
                Ok(())
            }
        }
        Some("add") => {
            let path = entry["path"].as_str().unwrap_or("");
            let (team, local) = (doc(&files.team), doc(&files.local));
            let declared = |d: &Value| {
                d["skills"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|s| s["name"] == name)
                    .cloned()
            };
            // A host-root path is copy-promoted into the placement directory
            // (registration by placement; §32.x 1b-skill-sources).
            let placed = path == format!("{}/{name}", skillset::LOCAL_DIR)
                || path == format!("{}/{name}", skillset::PROJECT_DIR)
                || skillset::under_host_root(path);
            let same = declared(&local).is_some_and(|s| s["path"] == path)
                || declared(&team).is_some_and(|s| s["path"] == path);
            if !same && !placed {
                let text = files
                    .local
                    .clone()
                    .unwrap_or_else(|| "schema: 1\n".to_owned());
                let text = if declared(&local).is_some() {
                    edit::seq_remove(&text, "skills", name).map_err(|e| edit_refusal(LOCAL, &e))?
                } else {
                    text
                };
                files.local = Some(
                    edit::seq_push(
                        &text,
                        "skills",
                        &[("name", name), ("source", "path"), ("path", path)],
                    )
                    .map_err(|e| edit_refusal(LOCAL, &e))?,
                );
            }
            match node {
                Some(node) => attach(files, false, node),
                None => Ok(()),
            }
        }
        _ => Ok(()),
    }
}

// --- host exports -----------------------------------------------------------------------------------

/// One file of an export plan.
struct Planned {
    path: String,
    name: String,
    hosts: Vec<String>,
    stripped: Vec<String>,
    bytes: Vec<u8>,
}

/// A file of skill `s`'s directory (`rel` inside it).
fn skill_file(h: &Here, decls: &Decls, s: &Skill, rel: &str) -> Result<Option<Vec<u8>>, String> {
    match (s.tier, &s.path) {
        ("kit", _) => {
            Ok(af_install::asset_bytes(&format!("skills/{}/{rel}", s.name)).map(<[u8]>::to_vec))
        }
        ("user", Some(path)) => match &decls.user_root {
            Some(user) => skillset::read_under(user, &format!("{path}/{rel}")),
            None => Ok(None),
        },
        (_, Some(path)) => skillset::read_under(&h.leader, &format!("{path}/{rel}")),
        _ => Ok(None),
    }
}

/// The manifest's `host_delivery` (`explicit` when absent).
fn host_delivery(h: &Here, decls: &Decls, s: &Skill) -> String {
    skill_file(h, decls, s, "manifest.yaml")
        .ok()
        .flatten()
        .and_then(|b| af_decl::yaml::load(&b, "manifest.yaml", 0).ok())
        .and_then(|n| {
            n.get("host_delivery")
                .and_then(|v| v.as_str().map(str::to_owned))
        })
        .unwrap_or_else(|| "explicit".to_owned())
}

/// The export roots of the registered hosts: `root → hosts`.
fn export_roots(record: &KitRecord) -> Vec<(&'static str, Vec<String>)> {
    let mut out: Vec<(&'static str, Vec<String>)> = Vec::new();
    for host in record.value["hooks"]["hosts"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if let Some(host) = host.as_str()
            && let Some(root) = skill_export::root_of(host)
        {
            if let Some((_, hosts)) = out.iter_mut().find(|(k, _)| *k == root) {
                hosts.push(host.to_owned());
            } else {
                out.push((root, vec![host.to_owned()]));
            }
        }
    }
    af_core::sort::by(&mut out, &mut |a, b| a.0.cmp(b.0));
    for (_, hosts) in &mut out {
        af_core::sort::ord(hosts);
    }
    out
}

fn desired_exports(
    h: &Here,
    decls: &Decls,
    record: &KitRecord,
    set: &Set,
    warnings: &mut Vec<Finding>,
) -> Vec<Planned> {
    let roots = export_roots(record);
    let mut out = Vec::new();
    if roots.is_empty() {
        return out;
    }
    let mut names: Vec<&String> = set.nodes.values().flatten().map(|(n, _)| n).collect();
    af_core::sort::ord(&mut names);
    names.dedup();
    for name in names {
        let Some(s) = set.skills.get(name) else {
            continue;
        };
        if name == ENTRY {
            continue;
        }
        match host_delivery(h, decls, s).as_str() {
            "none" => continue,
            "implicit" => {
                warnings.push(finding(
                    "W-S4",
                    format!("skill {name:?}: manifest host_delivery is implicit — no agent-flow host copy (the render still injects it)"),
                ));
                continue;
            }
            _ => {}
        }
        for (root, hosts) in &roots {
            let omp = *root == ".omp/skills";
            let derived = match skill_export::derive(name, &s.bytes, omp) {
                Ok(d) => d,
                Err(why) => {
                    warnings.push(finding(
                        "W-S6",
                        format!("skill {name:?}: no host copy — {why}; the execution semantics cannot be removed (the render still injects it)"),
                    ));
                    break;
                }
            };
            let mut files = vec![Planned {
                path: format!("{root}/{name}/SKILL.md"),
                name: name.clone(),
                hosts: hosts.clone(),
                stripped: derived.stripped,
                bytes: derived.bytes,
            }];
            if *root == ".agents/skills" {
                let own = skill_file(h, decls, s, skill_export::POLICY_FILE);
                let policy = match own {
                    Ok(own) => skill_export::codex_policy(own.as_deref()),
                    Err(e) => Err(format!("{}: {e}", skill_export::POLICY_FILE)),
                };
                match policy {
                    Ok(bytes) => files.push(Planned {
                        path: format!("{root}/{name}/{}", skill_export::POLICY_FILE),
                        name: name.clone(),
                        hosts: hosts.clone(),
                        stripped: Vec::new(),
                        bytes,
                    }),
                    Err(why) => {
                        warnings.push(finding("W-S4", format!("skill {name:?}: {why}")));
                        continue;
                    }
                }
            }
            out.extend(files);
        }
    }
    out
}

/// The ownership record `skill-exports.json`: `path → {sha256, name, hosts, stripped}`.
/// The record's bytes (`None` = absent), its `files` map, and whether it
/// did not read (then it is kept aside and nothing is owned: every copy it
/// named is kept as not agent-flow's — never deleted; INV-9: no hand edit).
type Owned = (Option<Vec<u8>>, Map<String, Value>, bool);

fn read_owned(root: &Root) -> Result<Owned, (String, u8)> {
    let (bytes, files) =
        skill_export::read_record(root).map_err(|e| (format!("skill: {EXPORTS}: {e}"), 1))?;
    Ok(match files {
        Some(files) => (bytes, files, false),
        None => (bytes, Map::new(), true),
    })
}

struct ExportPlan {
    changes: Vec<Change>,
    rows: Vec<Value>,
    record: Map<String, Value>,
    prune: Vec<String>,
}

fn plan_exports(
    root: &Root,
    journal: &txn::Journal,
    owned: &Map<String, Value>,
    desired: Vec<Planned>,
    warnings: &mut Vec<Finding>,
) -> ExportPlan {
    let mut plan = ExportPlan {
        changes: Vec::new(),
        rows: Vec::new(),
        record: Map::new(),
        prune: Vec::new(),
    };
    let ours = |path: &str, digest: &str| {
        owned.get(path).and_then(|r| r["sha256"].as_str()) == Some(digest)
            || journal.accepted(path).iter().any(|d| d == digest)
    };
    let owned_dirs: BTreeSet<String> = af_core::sort::btree_set(owned.keys().map(|p| dir_of(p)));
    // Desired files, by directory (one skill × one root is one unit).
    let mut units: Vec<(String, Vec<Planned>)> = Vec::new();
    for p in desired {
        let dir = dir_of(&p.path);
        if let Some((_, list)) = units.iter_mut().find(|(k, _)| *k == dir) {
            list.push(p);
        } else {
            units.push((dir, vec![p]));
        }
    }
    af_core::sort::by(&mut units, &mut |a, b| a.0.cmp(&b.0));
    let mut kept: BTreeSet<String> = BTreeSet::new();
    for (dir, files) in units {
        let mut skip: Option<String> = None;
        let present = std::fs::symlink_metadata(root.path().join(&dir)).is_ok();
        if present
            && !owned_dirs.contains(&dir)
            && !files.iter().any(|f| !journal.accepted(&f.path).is_empty())
        {
            skip = Some(format!("{dir} exists and is not agent-flow's"));
        }
        let mut current: Vec<Option<Vec<u8>>> = Vec::new();
        if skip.is_none() {
            for f in &files {
                match root.read(Path::new(&f.path)) {
                    Ok(c) => current.push(c),
                    Err(e) => {
                        skip = Some(format!("{}: {e}", f.path));
                        break;
                    }
                }
            }
        }
        if skip.is_none() {
            for (f, c) in files.iter().zip(&current) {
                if let Some(bytes) = c
                    && !ours(&f.path, &fsutil::sha256_hex(bytes))
                {
                    skip = Some(format!("{} holds bytes agent-flow did not write", f.path));
                    break;
                }
            }
        }
        if let Some(why) = skip {
            warnings.push(finding(
                "W-S3",
                format!("host copy {dir}: {why} — kept, not overwritten (#4)"),
            ));
            for f in &files {
                plan.rows.push(
                    json!({"path": f.path, "name": f.name, "hosts": f.hosts, "status": "skipped",
                                      "stripped": f.stripped, "reason": why}),
                );
                kept.insert(f.path.clone());
            }
            continue;
        }
        for (f, c) in files.into_iter().zip(current) {
            let status = if c.as_deref() == Some(f.bytes.as_slice()) {
                "same"
            } else {
                plan.changes.push(Change {
                    path: f.path.clone(),
                    before: c,
                    after: Some(f.bytes.clone()),
                    mode: 0o644,
                    backup: false,
                });
                "written"
            };
            plan.record.insert(
                f.path.clone(),
                json!({"sha256": fsutil::sha256_hex(&f.bytes), "name": f.name, "hosts": f.hosts, "stripped": f.stripped}),
            );
            plan.rows.push(
                json!({"path": f.path, "name": f.name, "hosts": f.hosts, "status": status,
                                  "stripped": f.stripped, "reason": null}),
            );
            kept.insert(f.path);
        }
    }
    // Owned files no longer wanted: removed while they hold the recorded
    // bytes (backup first); an edited one is kept and released (#157).
    for (path, rec) in owned {
        if !kept.contains(path) {
            retire(root, journal, path, rec, &mut plan, warnings);
        }
    }
    af_core::sort::ord(&mut plan.prune);
    plan.prune.dedup();
    // Deeper directories first.
    af_core::sort::by_depth_desc(&mut plan.prune);
    plan
}

/// Retire the owned copy `path`: removed (backup first) while it holds the
/// recorded bytes, kept and released when edited (#157), forgotten when gone.
fn retire(
    root: &Root,
    journal: &txn::Journal,
    path: &str,
    rec: &Value,
    plan: &mut ExportPlan,
    warnings: &mut Vec<Finding>,
) {
    let digest = rec["sha256"].as_str().unwrap_or("");
    match root.read(Path::new(path)) {
        Ok(None) => {}
        Ok(Some(bytes))
            if fsutil::sha256_hex(&bytes) == digest
                || journal.accepted(path).contains(&fsutil::sha256_hex(&bytes)) =>
        {
            plan.changes.push(Change {
                path: path.to_owned(),
                before: Some(bytes),
                after: None,
                mode: 0o644,
                backup: true,
            });
            plan.rows.push(json!({"path": path, "name": rec["name"], "hosts": rec["hosts"],
                                  "status": "removed", "stripped": rec["stripped"], "reason": null}));
            let dir = dir_of(path);
            plan.prune.push(format!("{dir}/agents"));
            plan.prune.push(dir);
        }
        Ok(Some(_)) | Err(_) => {
            warnings.push(finding(
                "W-S3",
                format!("host copy {path} was edited — kept and no longer agent-flow's (#157)"),
            ));
            plan.rows.push(json!({"path": path, "name": rec["name"], "hosts": rec["hosts"],
                                  "status": "skipped", "stripped": rec["stripped"], "reason": "edited"}));
        }
    }
}

/// `remove`: retire every owned copy of `name`; the others stay as recorded.
fn plan_removal(
    root: &Root,
    journal: &txn::Journal,
    owned: &Map<String, Value>,
    name: &str,
    warnings: &mut Vec<Finding>,
) -> ExportPlan {
    let mut plan = ExportPlan {
        changes: Vec::new(),
        rows: Vec::new(),
        record: af_core::sort::json_map(
            owned
                .iter()
                .filter(|(_, rec)| rec["name"] != name)
                .map(|(k, v)| (k.clone(), v.clone())),
        ),
        prune: Vec::new(),
    };
    for (path, rec) in owned.iter().filter(|(_, rec)| rec["name"] == name) {
        retire(root, journal, path, rec, &mut plan, warnings);
    }
    af_core::sort::ord(&mut plan.prune);
    plan.prune.dedup();
    af_core::sort::by_depth_desc(&mut plan.prune);
    plan
}

// --- the verbs -------------------------------------------------------------------------------------

fn rows_multiset(set: &Set) -> BTreeMap<String, Vec<(String, String)>> {
    af_core::sort::btree_map(set.nodes.iter().map(|(node, list)| {
        let mut v: Vec<(String, String)> = list
            .iter()
            .map(|(n, _)| {
                (
                    n.clone(),
                    set.skills
                        .get(n)
                        .map(|s| s.sha256.clone())
                        .unwrap_or_default(),
                )
            })
            .collect();
        af_core::sort::ord(&mut v);
        (node.clone(), v)
    }))
}

fn order(set: &Set) -> BTreeMap<String, Vec<String>> {
    af_core::sort::btree_map(
        set.nodes
            .iter()
            .map(|(node, list)| (node.clone(), list.iter().map(|(n, _)| n.clone()).collect())),
    )
}

pub(crate) fn new_errors(before: &Set, after: &Set) -> Vec<Finding> {
    after
        .errors
        .iter()
        .filter(|f| !before.errors.contains(f))
        .cloned()
        .collect()
}

fn decls_with(h: &Here, files: &Files, staging: &[Value]) -> Result<Decls, Finding> {
    let over = Overrides {
        team: files.team.as_ref().map(|t| t.clone().into_bytes()),
        skills_local: files.local.as_ref().map(|t| t.clone().into_bytes()),
        skills_staging: staging.to_vec(),
        team_trees: BTreeMap::new(),
        stacks: None,
    };
    start::declarations_with(&h.leader, &h.common, Some(&over)).map_err(|e| {
        finding(
            "declaration",
            format!("the edited declarations do not read: {e}"),
        )
    })
}

/// `af skill apply …` / `af skill remove …`.
pub fn run(verb: &Verb) -> Outcome {
    let dry_run = match verb {
        Verb::Apply { dry_run, .. } | Verb::Remove { dry_run, .. } => *dry_run,
    };
    let r = ready(dry_run)?;
    let h = &r.h;
    // The staging lock is held from the plan to the end of the transaction:
    // an `attach` meanwhile waits, then its CAS sees the new digest.
    let (_stag_timed, locked) = if dry_run {
        (None, None)
    } else {
        let dl = std::time::Instant::now()
            + crate::seams::lock_deadline(std::time::Duration::from_secs(60));
        let tl = crate::control::TimedLock::acquire_until(
            &staging::lock_path(&h.common, Kind::Skills),
            "skill-staging",
            dl,
            crate::control::HolderKillPolicy::AfterOwnerAge,
        )
        .map_err(|e| match e {
            crate::control::LockError::Busy(m) => (format!("busy: skill: staging lock: {m}"), 3),
            crate::control::LockError::Io(ioe) => (format!("skill: staging lock: {ioe}"), 1),
        })?;
        tl.verify_lock_inode()
            .map_err(|e| (format!("skill: staging lock: {e}"), 1))?;
        let lk = staging::lock_prelocked_in(tl.dir_fd(), &h.common, Kind::Skills)
            .map_err(|e| (format!("skill: staging lock: {e}"), 1))?;
        (Some(tl), Some(lk))
    };
    let (staging_bytes, staged) = match &locked {
        Some(l) => l.read().map_err(|e| (format!("skill: {e}"), 2))?,
        None => {
            let bytes = r
                .root
                .read(Path::new(STAGING))
                .map_err(|e| (format!("skill: {STAGING}: {e}"), 2))?;
            let s =
                staging::read(&h.common, Kind::Skills).map_err(|e| (format!("skill: {e}"), 2))?;
            (bytes, s)
        }
    };
    let staged = staged.entries;
    let team_bytes = read_decl(&r.root, TEAM)?;
    let local_bytes = read_decl(&r.root, LOCAL)?;
    let journal = txn::journal(&r.root, JOURNAL).map_err(|e| (format!("skill: {e}"), 1))?;
    let (owned_bytes, owned, owned_corrupt) = read_owned(&r.root)?;
    let over = Overrides {
        team: team_bytes.clone(),
        skills_local: local_bytes.clone(),
        skills_staging: staged.clone(),
        team_trees: BTreeMap::new(),
        stacks: None,
    };
    let mut decls = start::declarations_with(&h.leader, &h.common, Some(&over))
        .map_err(|e| (e.to_string(), 2))?;
    decls.user_lock = start::lock_user_skills().map_err(|message| (message, 2))?;
    let composition = match verb {
        Verb::Apply { composition, .. } => composition.as_deref(),
        Verb::Remove { .. } => None,
    };
    let t = skill_cmd::target(&decls, composition)?;
    let before = start::settle_user_skills(&mut decls, |d| skill_cmd::full(h, d, &t, &staged))
        .map_err(|message| (message, 2))?;

    let mut errors: Vec<Finding> = Vec::new();
    let mut warnings: Vec<Finding> = Vec::new();
    let mut ops: Vec<Value> = Vec::new();
    let mut consumed: Vec<u64> = Vec::new();
    let mut files = Files {
        team: None,
        local: None,
    };
    match text_of(&team_bytes, TEAM).and_then(|t| text_of(&local_bytes, LOCAL).map(|l| (t, l))) {
        Ok((team, local)) => {
            files.team = team;
            files.local = local;
        }
        Err(f) => errors.push(f),
    }
    let mut remaining: Vec<Value> = staged.clone();
    let mut remove_name: Option<&str> = None;
    let verb_name = match verb {
        Verb::Apply {
            drop: Some(seq), ..
        } => {
            match staged.iter().position(|e| e["seq"].as_u64() == Some(*seq)) {
                Some(i) => {
                    ops.push(json!({"op": "drop", "seq": seq, "entry": staged[i]}));
                    remaining.remove(i);
                }
                None => errors.push(finding(
                    "V25",
                    format!("no staged entry with seq {seq} (pending: {})", staged.len()),
                )),
            }
            "drop"
        }
        Verb::Apply { drop: None, .. } => {
            if errors.is_empty() {
                for e in &staged {
                    if let Err(f) = apply_entry(&mut files, e, &t.key) {
                        errors.push(f);
                        break;
                    }
                    let mut op = json!({"op": e["op"], "name": e["name"], "node": e["node"], "scope": e["scope"],
                                        "composition": e["composition"].as_str().unwrap_or(&t.key), "seq": e["seq"]});
                    if e["op"] == "add" {
                        op["path"] = e["path"].clone();
                    }
                    ops.push(op);
                    consumed.push(e["seq"].as_u64().unwrap_or(0));
                }
            }
            remaining.clear();
            "apply"
        }
        Verb::Remove { name, detach, .. } => {
            remove_name = Some(name);
            let pending: Vec<u64> = staged
                .iter()
                .filter(|e| e["name"] == name.as_str())
                .filter_map(|e| e["seq"].as_u64())
                .collect();
            if !pending.is_empty() {
                errors.push(finding(
                    "V25",
                    format!("skill {name:?} has pending staged entries (seq {pending:?}) — `af skill apply` or `af skill apply --drop <seq>` first"),
                ));
            }
            if errors.is_empty() {
                let mut attached: Vec<(bool, String, String, String)> = Vec::new();
                for (team, d) in [(true, doc(&files.team)), (false, doc(&files.local))] {
                    for section in ["attach", "detach"] {
                        for (comp, nodes) in d[section].as_object().into_iter().flatten() {
                            for (node, names) in nodes.as_object().into_iter().flatten() {
                                if names
                                    .as_array()
                                    .is_some_and(|a| a.iter().any(|v| v == name.as_str()))
                                {
                                    attached.push((
                                        team,
                                        section.to_owned(),
                                        comp.clone(),
                                        node.clone(),
                                    ));
                                }
                            }
                        }
                    }
                }
                let direct: Vec<String> = attached
                    .iter()
                    .filter(|a| a.1 == "attach")
                    .map(|(team, _, comp, node)| {
                        format!("{}: attach.{comp}.{node}", if *team { TEAM } else { LOCAL })
                    })
                    .collect();
                if !direct.is_empty() && !detach {
                    errors.push(finding(
                        "V25",
                        format!("skill {name:?} is still attached ({}) — `--detach` removes those attach entries too", direct.join(", ")),
                    ));
                } else {
                    for (team, section, comp, node) in &attached {
                        if section == "attach" || *detach {
                            if let Err(f) = files.remove(*team, &[section, comp, node], name) {
                                errors.push(f);
                            }
                            ops.push(json!({"op": format!("remove_{section}"), "name": name, "composition": comp, "node": node,
                                            "file": if *team { TEAM } else { LOCAL }}));
                        }
                    }
                    for (team, rel) in [(true, TEAM), (false, LOCAL)] {
                        let slot = if team {
                            &mut files.team
                        } else {
                            &mut files.local
                        };
                        if let Some(text) = slot.clone() {
                            match edit::seq_remove(&text, "skills", name) {
                                Ok(new) if new != text => {
                                    ops.push(json!({"op": "remove_declaration", "name": name, "file": rel}));
                                    *slot = Some(new);
                                }
                                Ok(_) => {}
                                Err(e) => errors.push(edit_refusal(rel, &e)),
                            }
                        }
                    }
                }
            }
            "remove"
        }
    };

    // Copy promotion (§32.x 1b-skill-sources): a staged `add` below a host
    // skill root becomes `.agent-flow/local-skills/<name>/` (the safe set's
    // files, 0644); the original stays where it is (W-S4′).
    let mut copies: Vec<Change> = Vec::new();
    let mut promoted: Vec<Value> = Vec::new();
    if errors.is_empty() && verb_name == "apply" {
        for e in staged.iter().filter(|e| {
            e["op"] == "add" && e["path"].as_str().is_some_and(skillset::under_host_root)
        }) {
            let (name, path) = (
                e["name"].as_str().unwrap_or(""),
                e["path"].as_str().unwrap_or(""),
            );
            let dest = format!("{}/{name}", skillset::LOCAL_DIR);
            let source = af_install::skill_source::dir_entries(&h.leader, path)
                .and_then(|x| x.ok_or_else(|| format!("{path} does not exist any more")))
                .and_then(af_install::skill_source::safe_tree);
            let existing = af_install::skill_source::dir_entries(&h.leader, &dest);
            match (source, existing) {
                (Err(why), _) => errors.push(finding(
                    "V23",
                    format!("the copy of {path} is refused: {why}"),
                )),
                (_, Err(why)) => errors.push(finding("V23", format!("{dest}: {why}"))),
                (Ok(tree), Ok(Some(entries))) if !entries.is_empty() => {
                    if af_install::skill_source::safe_tree(entries).ok().as_ref() != Some(&tree) {
                        errors.push(finding(
                            "V23",
                            format!("{dest} already exists with other files — the copy of {path} would replace yours; move it away or `af skill apply --drop {}`", e["seq"]),
                        ));
                    }
                }
                (Ok(tree), _) => {
                    for (p, bytes) in &tree {
                        copies.push(Change {
                            path: format!("{dest}/{p}"),
                            before: None,
                            after: Some(bytes.clone()),
                            mode: 0o644,
                            backup: false,
                        });
                    }
                    ops.push(json!({"op": "copy", "name": name, "from": path, "to": dest}));
                }
            }
            if errors.is_empty() {
                warnings.push(finding(
                    "W-S4",
                    format!("skill {name:?}: the original {path} stays below a host skill root — the host may load it implicitly beside the render; remove it yourself if you do not want that"),
                ));
                // The self-check resolves the promoted copy from its original
                // (the same bytes) until the copy is on disk.
                promoted.push(json!({"seq": e["seq"], "op": "add", "scope": "local", "name": name, "node": null,
                                     "path": path, "content_digest": e["content_digest"],
                                     "expected_declaration_digest": e["expected_declaration_digest"],
                                     "by": e["by"], "ts": e["ts"]}));
            }
        }
    }
    let check_staging: Vec<Value> = remaining.iter().cloned().chain(promoted).collect();

    // The declarations after the change, and the self-check.
    let mut after = Set::default();
    let mut new_decls = None;
    if errors.is_empty() {
        match decls_with(h, &files, &check_staging) {
            Ok(d) => {
                after = skill_cmd::full(h, &d, &t, &check_staging);
                new_decls = Some(d);
            }
            Err(f) => errors.push(f),
        }
    }
    if errors.is_empty() {
        match verb_name {
            "apply" => {
                errors.extend(after.errors.iter().cloned());
                // Entries naming another composition: its overlay must read too.
                let others: BTreeSet<&str> = af_core::sort::btree_set(
                    staged
                        .iter()
                        .filter_map(|e| e["composition"].as_str())
                        .filter(|c| *c != t.key),
                );
                if let Some(d) = &new_decls {
                    for comp in others {
                        match skill_cmd::target(d, Some(comp)) {
                            Ok(other) => errors.extend(skill_cmd::full(h, d, &other, &[]).errors),
                            Err((why, _)) => errors.push(finding(
                                "V25",
                                format!("staged entries name composition {comp}: {why}"),
                            )),
                        }
                    }
                }
                if errors.is_empty() && rows_multiset(&before) != rows_multiset(&after) {
                    errors.push(finding(
                        "apply_mismatch",
                        "applying the staged entries would change what the next `start` pins (an internal disagreement); nothing was written",
                    ));
                }
                if errors.is_empty() && order(&before) != order(&after) {
                    warnings.push(finding(
                        "W-SKILL-ORDER",
                        "the injection order changes: a staged team attach goes into team.yaml, ahead of the personal attaches of its node — the next run's treatment is `treatment.after`",
                    ));
                }
                // W-S1: what this apply registers and nothing attaches.
                let attached: BTreeSet<&String> =
                    af_core::sort::btree_set(after.nodes.values().flatten().map(|(n, _)| n));
                for e in staged
                    .iter()
                    .filter(|e| e["op"] == "add" && e["node"].is_null())
                {
                    if let Some(name) = e["name"].as_str()
                        && !attached.iter().any(|a| a.as_str() == name)
                    {
                        warnings.push(finding(
                            "W-S1",
                            format!("skill {name:?} is registered but attached to no node — `af skill attach {name} --node <path>`"),
                        ));
                    }
                }
            }
            _ => errors.extend(new_errors(&before, &after)),
        }
    }
    // Host exports: apply syncs every attached skill; remove drops the name.
    let mut exports = ExportPlan {
        changes: Vec::new(),
        rows: Vec::new(),
        record: owned.clone(),
        prune: Vec::new(),
    };
    if errors.is_empty() {
        let d = new_decls.as_ref().expect("decls");
        match verb_name {
            "apply" => {
                let (mut desired, mut export_warnings) = {
                    let mut w = Vec::new();
                    let d_exp = desired_exports(h, d, &r.record, &after, &mut w);
                    (d_exp, w)
                };
                if decls.user_lock.is_none()
                    && let Some(lock) =
                        start::lock_user_skills().map_err(|message| (message, 2))?
                {
                    decls.user_lock = Some(lock);
                    let reloaded = decls_with(h, &files, &check_staging);
                    if let Ok(mut d2) = reloaded {
                        d2.user_view = d2
                            .user_root
                            .as_deref()
                            .map(af_install::user_skills::View::load);
                        let after2 = skill_cmd::full(h, &d2, &t, &check_staging);
                        let mut w = Vec::new();
                        desired = desired_exports(h, &d2, &r.record, &after2, &mut w);
                        export_warnings = w;
                    }
                }
                warnings.extend(export_warnings);
                exports = plan_exports(&r.root, &journal, &owned, desired, &mut warnings);
            }
            "remove" => {
                let name = remove_name.unwrap_or("");
                exports = plan_removal(&r.root, &journal, &owned, name, &mut warnings);
                // A team-source skill's materialized copy goes with its
                // declaration (byte-exact backup first, §32.x 1b-skill-sources).
                match crate::skill_source::removal(&r.root, &h.leader, name) {
                    Ok((copy, prune)) => {
                        if !copy.is_empty() {
                            ops.push(json!({"op": "remove_copy", "name": name,
                                            "path": format!("{}/{name}", af_install::skill_source::MATERIAL_DIR)}));
                        }
                        exports.changes.extend(copy);
                        exports.prune.extend(prune);
                    }
                    Err(why) => errors.push(finding("materialize", why)),
                }
                if ops.is_empty()
                    && exports.changes.is_empty()
                    && !owned.values().any(|rec| rec["name"] == name)
                {
                    errors.push(finding(
                        "V22",
                        format!("skill {name:?} is declared nowhere and has no agent-flow host copy — nothing to remove"),
                    ));
                }
                let placed = [skillset::LOCAL_DIR, skillset::PROJECT_DIR]
                    .iter()
                    .map(|dir| format!("{dir}/{name}"))
                    .find(|p| h.leader.join(p).join("SKILL.md").is_file());
                if let Some(p) = placed {
                    warnings.push(finding(
                        "W-S1",
                        format!("skill {name:?} is still registered by placement {p} (yours; not deleted)"),
                    ));
                }
            }
            _ => {}
        }
    }

    // The changes, in transaction order.
    let mut changes: Vec<Change> = Vec::new();
    let mut file_rows: Vec<Value> = Vec::new();
    if errors.is_empty() {
        for (rel, old, new) in [
            (
                TEAM,
                &team_bytes,
                files.team.as_ref().map(|t| t.as_bytes().to_vec()),
            ),
            (
                LOCAL,
                &local_bytes,
                files.local.as_ref().map(|t| t.as_bytes().to_vec()),
            ),
        ] {
            if *old != new {
                file_rows.push(
                    json!({"path": rel, "before": old.as_deref().map(fsutil::sha256_hex),
                                      "after": new.as_deref().map(fsutil::sha256_hex)}),
                );
                changes.push(Change {
                    path: rel.to_owned(),
                    before: old.clone(),
                    after: new,
                    mode: 0o644,
                    backup: false,
                });
            }
        }
        changes.extend(copies);
        changes.extend(exports.changes.iter().cloned());
        if owned_corrupt {
            let mut k = 1;
            while r
                .root
                .read(Path::new(&format!("{EXPORTS}.corrupt-{k}")))
                .ok()
                .flatten()
                .is_some()
            {
                k += 1;
            }
            warnings.push(finding(
                "W-S3",
                format!("{EXPORTS} did not read: kept as {EXPORTS}.corrupt-{k}; the copies it named are kept as not agent-flow's"),
            ));
            changes.push(Change {
                path: format!("{EXPORTS}.corrupt-{k}"),
                before: None,
                after: owned_bytes.clone(),
                mode: 0o600,
                backup: false,
            });
        }
        if exports.record != owned || owned_corrupt {
            let bytes = if exports.record.is_empty() && (owned_bytes.is_none() || owned_corrupt) {
                None
            } else {
                Some(fsutil::json_bytes(
                    &json!({"schema": 1, "files": exports.record}),
                ))
            };
            if bytes != owned_bytes {
                changes.push(Change {
                    path: EXPORTS.to_owned(),
                    before: owned_bytes.clone(),
                    after: bytes,
                    mode: 0o600,
                    backup: false,
                });
            }
        }
        let dirs: BTreeSet<String> =
            af_core::sort::btree_set(exports.record.keys().map(|p| dir_of(p)));
        match r.root.read(Path::new(EXCLUDE)) {
            Ok(current) => match exclude_with(current.as_deref().unwrap_or_default(), &dirs) {
                Ok(Some(bytes)) => changes.push(Change {
                    path: EXCLUDE.to_owned(),
                    before: current,
                    after: Some(bytes),
                    mode: 0o644,
                    backup: false,
                }),
                Ok(None) => {}
                Err(e) => errors.push(finding("declaration_edit", e)),
            },
            Err(e) => errors.push(finding("declaration_edit", format!("{EXCLUDE}: {e}"))),
        }
        if remaining != staged {
            let after = if remaining.is_empty() {
                None
            } else {
                match staging::render(Kind::Skills, &remaining) {
                    Ok(b) => Some(b),
                    Err(e) => {
                        errors.push(finding("V28", e.to_string()));
                        None
                    }
                }
            };
            changes.push(Change {
                path: STAGING.to_owned(),
                before: staging_bytes.clone(),
                after,
                mode: 0o600,
                backup: false,
            });
        }
    }
    let treatment_before = skill_cmd::treatment(&t, &decls, &before);
    let treatment_after = match &new_decls {
        Some(d) if errors.is_empty() => skill_cmd::treatment(&t, d, &after),
        _ => treatment_before.clone(),
    };
    let preview = if !errors.is_empty() {
        format!("거부: {}", errors[0].message)
    } else if changes.is_empty() {
        "변경 없음".to_owned()
    } else {
        format!(
            "{verb_name}: {} op · 파일 {} · host 사본 {} — {}",
            ops.len(),
            file_rows.len(),
            exports
                .rows
                .iter()
                .filter(|r| r["status"] != "same")
                .count(),
            if dry_run {
                "preview"
            } else {
                "applied (team.yaml 변경은 commit·PR로 공유)"
            }
        )
    };
    let mut out = json!({
        "change": "skill",
        "verb": verb_name,
        "dry_run": dry_run,
        "applies": if dry_run { "preview" } else { "now" },
        "composition": t.key,
        "ops": ops,
        "consumed": if errors.is_empty() { json!(consumed) } else { json!([]) },
        "resolved": {"before": before.rows(), "after": after.rows()},
        "treatment": {"before": treatment_before, "after": treatment_after},
        "warnings": skill_cmd::values(&warnings),
        "errors": skill_cmd::values(&errors),
        "files": file_rows,
        "exports": exports.rows,
        "journal": {"txn": null, "resumed": journal.open},
        "note": "설치 등급 — 활성 run 0일 때만; 다음 `af start`부터 이 선언이 pin된다",
        "preview": preview,
    });
    if journal.corrupt.is_some() {
        out["journal"]["corrupt"] = json!(journal.corrupt);
    }
    if !errors.is_empty() {
        return Ok((skill_cmd::line(&out), 2));
    }
    // Nothing to change: done — unless a dead run left its intent open,
    // which an empty transaction closes (`resumes` names it).
    if dry_run || (changes.is_empty() && journal.open.is_none()) {
        return Ok((skill_cmd::line(&out), 0));
    }
    let mut fields = Map::new();
    fields.insert("consumed".into(), json!(consumed));
    fields.insert(
        "warnings".into(),
        json!(af_core::sort::btree_set(warnings.iter().map(|w| w.code))),
    );
    let by =
        json!({"principal": r.principal.kind(), "channel": "cli", "run": null, "session_id": null});
    match txn::commit(
        &r.root,
        JOURNAL,
        &journal,
        BACKUPS,
        verb_name,
        by,
        fields,
        &changes,
        &exports.prune,
    ) {
        Ok(done) => {
            out["journal"] = json!({"txn": done.txn, "resumed": done.resumed});
            drop(locked);
            Ok((skill_cmd::line(&out), 0))
        }
        Err(e) => Err((
            format!(
                "skill: {e} — the previous declarations, copies and staging are in place (nothing applied)"
            ),
            1,
        )),
    }
}

// --- host observation (`af skill list --all`) ------------------------------------------------------

/// The host skill roots' entries agent-flow did not make (r1 §2.1 `host`
/// tier, B M-10): best effort, read only, regular files only; HOME that
/// cannot be determined or read is `unavailable` and never stops the list.
pub fn observe(h: &Here, owned: &BTreeSet<String>) -> (Vec<Value>, Option<String>) {
    let mut rows = Vec::new();
    let scan = |scope: &str,
                base: &Path,
                label: &str,
                root: &str,
                rows: &mut Vec<Value>|
     -> Result<(), String> {
        let dir = base.join(root);
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("{label}/{root}: {e}")),
        };
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|e| e.file_name().to_str().map(str::to_owned))
            .filter(|n| !n.starts_with('.'))
            .collect();
        af_core::sort::ord(&mut names);
        for name in names {
            let rel = format!("{root}/{name}");
            let shown = if scope == "repo" {
                rel.clone()
            } else {
                format!("~/{rel}")
            };
            if scope == "repo" && (owned.contains(&rel) || rel == ".claude/skills/agent-flow") {
                continue;
            }
            let meta = std::fs::symlink_metadata(dir.join(&name));
            let (sha, reason) = match meta {
                Ok(m) if m.file_type().is_symlink() => (None, Some("symlink".to_owned())),
                Ok(m) if !m.is_dir() => (None, Some("not a directory".to_owned())),
                Ok(_) => match skillset::read_under(base, &format!("{rel}/SKILL.md")) {
                    Ok(Some(b)) => (Some(fsutil::sha256_hex(&b)), None),
                    Ok(None) => (None, Some("no SKILL.md".to_owned())),
                    Err(e) => (None, Some(e)),
                },
                Err(e) => (None, Some(e.to_string())),
            };
            rows.push(json!({"scope": scope, "root": root, "name": name, "path": shown, "sha256": sha, "reason": reason}));
        }
        Ok(())
    };
    for root in skillset::HOST_ROOTS {
        if let Err(e) = scan("repo", &h.leader, ".", root, &mut rows) {
            rows.push(json!({"scope": "repo", "root": root, "name": null, "path": root, "sha256": null, "reason": e}));
        }
    }
    let home = match af_install::state_root::home(&af_install::state_root::Env::from_process()) {
        Ok(home) => home,
        Err(e) => return (rows, Some(e)),
    };
    let mut home_error = None;
    for root in [".claude/skills", ".agents/skills", ".codex/skills"] {
        if let Err(e) = scan("home", &home, "~", root, &mut rows) {
            home_error.get_or_insert(e);
        }
    }
    (rows, home_error)
}

/// The owned export directories (`<root>/<name>`) and the per-skill rows of
/// the ownership record (for `list`/`show`).
pub fn owned_exports(common: &Path) -> BTreeMap<String, Vec<Value>> {
    let mut out: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let Ok(bytes) = std::fs::read(common.join("agent-flow").join("skill-exports.json")) else {
        return out;
    };
    let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
        return out;
    };
    for (path, rec) in v["files"].as_object().into_iter().flatten() {
        if let Some(name) = rec["name"].as_str() {
            out.entry(name.to_owned())
                .or_default()
                .push(json!({"path": path, "hosts": rec["hosts"], "stripped": rec["stripped"]}));
        }
    }
    out
}

pub fn owned_dirs(common: &Path) -> BTreeSet<String> {
    af_core::sort::btree_set(
        owned_exports(common)
            .values()
            .flatten()
            .filter_map(|r| r["path"].as_str().map(dir_of)),
    )
}
