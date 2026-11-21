//! `af stack apply [--drop <seq>] [--dry-run]` — the stack application layer
//! (design §32.x `feat/1b-stack-apply`, §6 `stack apply`; R15 r1 K-P7·§2.6).
//!
//! Install grade: the leader checkout only, never for a CI principal, under
//! the install lease, never while any run is active. `apply` moves the staged
//! entries (in `seq` order, idempotently) into `team.yaml.stacks[]` /
//! `stacks.local.yaml` with the line-level edits of [`af_decl::edit`] and
//! consumes the staging, as one [`af_install::txn`] transaction (journal
//! intent → files → committed; a failure rolls back, a death resumes on the
//! next run) — the path `af skill apply` takes, with its own journal. Before
//! writing, the self-check: the next `start`'s pin of the edited files
//! (`start::pin_stacks`, the one resolver) holds the same stacks as the pin
//! of the files with the staging read as the declaration it names, and
//! `af stack check` has no error. `--drop` removes one staged entry without
//! applying it. `--dry-run` computes the same change, refuses the same way
//! and writes nothing.

use std::collections::BTreeMap;
use std::path::Path;

use af_decl::edit;
use af_decl::staging::{self, Kind};
use af_install::fsutil::{self, Root};
use af_install::kitjson::{Installed, Layout};
use af_install::txn::{self, Change};
use serde_json::{Map, Value, json};

use crate::principal::{self, Principal};
use crate::stack_staging::{self, Here, normalized};
use crate::start::{self, Decls, Overrides, StackOverrides, StackPins};
use crate::{decl, runsel};

pub const TEAM: &str = ".agent-flow/team.yaml";
pub const LOCAL: &str = ".agent-flow/stacks.local.yaml";
/// The journal of this layer — not the skill journal: an open intent and
/// the digests it may own are per journal (§32.x feat/1b-stack-apply).
pub const JOURNAL: &str = ".git/agent-flow/stacks.journal.jsonl";
const BACKUPS: &str = ".git/agent-flow/stack-backups";
const STAGING: &str = ".git/agent-flow/stacks-staging.json";

type Outcome = Result<(String, u8), (String, u8)>;

fn line(v: &Value) -> String {
    let mut s = serde_json::to_string(v).expect("serialises");
    s.push('\n');
    s
}

fn error(code: &str, message: impl Into<String>) -> Value {
    json!({"code": code, "message": message.into()})
}

fn edit_refusal(rel: &str, why: &str) -> Value {
    error(
        "declaration_edit",
        format!("cannot edit {rel} safely ({why}) — edit it by hand, then `af stack check`"),
    )
}

// --- the gates of an install-grade verb -----------------------------------------------------------

struct Ready {
    h: Here,
    root: Root,
    principal: Principal,
    _lease: Option<af_install::install::Lease>,
}

fn ready(dry_run: bool) -> Result<Ready, (String, u8)> {
    let h = stack_staging::here()?;
    if h.linked || h.top != h.leader {
        return Err((
            format!(
                "stack: the application layer runs in the leader checkout {} only, not in a linked worktree (#15); nothing was written",
                h.leader.display()
            ),
            2,
        ));
    }
    let principal = principal::derive();
    if principal == Principal::Ci {
        return Err((
            "stack: refused for a CI principal (CI is set, or neither a terminal nor a host session) — applying stack declarations is a person's step; nothing was written".to_owned(),
            2,
        ));
    }
    let layout = Layout::new(&h.leader, &h.common);
    match af_install::kitjson::read(&layout) {
        Installed::Present(_) => {}
        Installed::Missing => {
            return Err((
                "stack: agent-flow is not installed here — run `af install` first".to_owned(),
                2,
            ));
        }
        Installed::Damaged(why) => {
            return Err((
                format!("stack: the installation is damaged ({why}) — `af install --recover`"),
                2,
            ));
        }
    }
    let root = Root::open(&h.leader).map_err(|e| (format!("{}: {e}", h.leader.display()), 1))?;
    let lease = if dry_run {
        None
    } else {
        Some(
            af_install::install::take_lease(&root, &layout)
                .map_err(|e| (format!("stack: {e}"), 2))?,
        )
    };
    let runs = af_install::active::runs(&h.leader, &layout.runtime())
        .map_err(|e| (format!("stack: cannot judge the runs: {e}"), 1))?;
    if let Some(run) = runs.iter().find(|r| r.active()) {
        return Err((
            format!(
                "stack: run {} is active ({}) — the application layer writes nothing while any run is active; finish or `af abort` it first",
                run.run,
                run.why()
            ),
            2,
        ));
    }
    Ok(Ready {
        h,
        root,
        principal,
        _lease: lease,
    })
}

/// A declaration file as the transaction sees it: read without following a
/// symlink (a symlink or a non-regular file is refused).
fn read_decl(root: &Root, rel: &str) -> Result<Option<Vec<u8>>, (String, u8)> {
    root.read(Path::new(rel)).map_err(|e| {
        (
            format!("stack: {rel}: {e} — the application layer never writes through a symlink; nothing was written"),
            2,
        )
    })
}

fn text_of(bytes: &Option<Vec<u8>>, rel: &str) -> Result<Option<String>, Value> {
    match bytes {
        None => Ok(None),
        Some(b) => String::from_utf8(b.clone())
            .map(Some)
            .map_err(|_| edit_refusal(rel, "not UTF-8")),
    }
}

fn doc(text: &Option<String>) -> Value {
    text.as_deref()
        .filter(|t| !t.trim().is_empty())
        .and_then(|t| af_decl::yaml::load(t.as_bytes(), "doc", 0).ok())
        .map(|n| n.to_json())
        .unwrap_or(Value::Null)
}

// --- the declaration model ------------------------------------------------------------------------

/// The two declaration files being edited (text, `None` = absent).
struct Files {
    team: Option<String>,
    local: Option<String>,
}

/// A stack as the item `apply` writes: the keys that differ from their
/// defaults only (`provision_root` = root, `depends_on: []`,
/// `gates_always: false`).
fn item(stack: &Value) -> Vec<(&'static str, Value)> {
    let root = stack["root"].as_str().unwrap_or(".");
    let mut out = vec![
        ("id", stack["id"].clone()),
        ("profile", stack["profile"].clone()),
        ("root", json!(root)),
    ];
    if let Some(p) = stack["provision_root"].as_str()
        && p != root
    {
        out.push(("provision_root", json!(p)));
    }
    if let Some(deps) = stack["depends_on"].as_array()
        && !deps.is_empty()
    {
        out.push(("depends_on", Value::Array(deps.clone())));
    }
    if stack["gates_always"] == json!(true) {
        out.push(("gates_always", json!(true)));
    }
    out
}

/// The team's stack list and whether it is the sugar `profile: <p>`.
fn team_list(doc: &Value) -> (Vec<Value>, bool) {
    match doc["profile"].as_str() {
        Some(p) => (
            vec![json!({"id": "default", "profile": p, "root": "."})],
            true,
        ),
        None => (doc["stacks"].as_array().cloned().unwrap_or_default(), false),
    }
}

/// The team text with the sugar rewritten as its stack list (when it is).
fn unsugared(text: String, list: &[Value], sugar: bool) -> Result<String, Value> {
    if !sugar {
        return Ok(text);
    }
    edit::sugar_to_seq(&text, "profile", "stacks", &item(&list[0]))
        .map_err(|e| edit_refusal(TEAM, &e))
}

/// Apply one staged entry to the files (sequential and idempotent: an entry
/// the files already reflect changes nothing). Returns the file it lands
/// in and whether it changed it.
fn apply_entry(files: &mut Files, entry: &Value) -> Result<(Option<&'static str>, bool), Value> {
    let id = entry["id"].as_str().unwrap_or("");
    let fresh = || "schema: 1\n".to_owned();
    match entry["op"].as_str() {
        Some("set") => {
            let stack = &entry["stack"];
            let want = normalized(stack);
            if entry["scope"] == "local" {
                let d = doc(&files.local);
                let present = d["stacks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|s| normalized(s) == want);
                let removed = d["remove"]
                    .as_array()
                    .is_some_and(|r| r.iter().any(|v| v == id));
                if present && !removed {
                    return Ok((Some(LOCAL), false));
                }
                let mut text = files.local.clone().unwrap_or_else(fresh);
                if !present {
                    text = edit::seq_set(&text, "stacks", "id", id, &item(stack))
                        .map_err(|e| edit_refusal(LOCAL, &e))?;
                }
                if removed {
                    text = edit::list_remove(&text, &["remove"], id)
                        .map_err(|e| edit_refusal(LOCAL, &e))?;
                }
                files.local = Some(text);
                Ok((Some(LOCAL), true))
            } else {
                let (list, sugar) = team_list(&doc(&files.team));
                if list.iter().any(|s| normalized(s) == want) {
                    return Ok((Some(TEAM), false));
                }
                let text = unsugared(files.team.clone().unwrap_or_else(fresh), &list, sugar)?;
                files.team = Some(
                    edit::seq_set(&text, "stacks", "id", id, &item(stack))
                        .map_err(|e| edit_refusal(TEAM, &e))?,
                );
                Ok((Some(TEAM), true))
            }
        }
        Some("remove") => {
            let (list, sugar) = team_list(&doc(&files.team));
            if !list.iter().any(|s| s["id"] == id) {
                return Ok((None, false));
            }
            let text = unsugared(files.team.clone().unwrap_or_else(fresh), &list, sugar)?;
            files.team = Some(
                edit::seq_remove_by(&text, "stacks", "id", id)
                    .map_err(|e| edit_refusal(TEAM, &e))?,
            );
            Ok((Some(TEAM), true))
        }
        _ => Ok((None, false)),
    }
}

// --- the self-check -------------------------------------------------------------------------------

/// The skill declaration inputs, read as `start` reads them (they are not
/// edited here but go into the same `Decls`).
struct SkillInputs {
    local: Option<Vec<u8>>,
    staging: Vec<Value>,
}

/// The declarations with these stack inputs, env left out; `force_staging`
/// reads the staging as the declaration it names even where the team pin
/// does not list `staging` (what `apply` turns it into).
fn decls_of(
    h: &Here,
    team: &Option<Vec<u8>>,
    local: &Option<Vec<u8>>,
    staging: &[Value],
    skills: &SkillInputs,
    force_staging: bool,
) -> Result<Decls, String> {
    let over = Overrides {
        team: team.clone(),
        skills_local: skills.local.clone(),
        skills_staging: skills.staging.clone(),
        team_trees: std::collections::BTreeMap::new(),
        stacks: Some(StackOverrides {
            local: local.clone(),
            staging: staging.to_vec(),
        }),
    };
    let mut d =
        start::declarations_with(&h.leader, &h.common, Some(&over)).map_err(|e| e.to_string())?;
    d.ignore_env = true;
    if force_staging
        && let Some(team) = d.team.as_mut()
        && !team.envelope.allow_override.iter().any(|a| a == "staging")
    {
        team.envelope.allow_override.push("staging".to_owned());
    }
    Ok(d)
}

/// The declaration projection of a pin, by stack id, and its order.
fn projection(pins: &StackPins) -> (BTreeMap<String, Value>, Value, Vec<String>) {
    let mut by_id = BTreeMap::new();
    let mut order = Vec::new();
    for s in &pins.stack_pins {
        let id = s["id"].as_str().unwrap_or("").to_owned();
        by_id.insert(
            id.clone(),
            json!({"id": s["id"], "profile": s["profile"], "digest": s["digest"], "root": s["root"],
                   "provision_root": s["provision_root"], "depends_on": s["depends_on"],
                   "gates_always": s["gates_always"]}),
        );
        order.push(id);
    }
    (by_id, pins.policy.clone(), order)
}

fn side(report: &Value, pins: Option<&StackPins>) -> Value {
    match pins {
        Some(p) => {
            json!({"stacks": stack_staging::short_rows(p), "effective_digest": p.effective_digest, "error": null})
        }
        None => json!({"stacks": [], "effective_digest": null,
                       "error": report["errors"].get(0).cloned().unwrap_or(Value::Null)}),
    }
}

fn errors_of(report: &Value) -> Vec<Value> {
    report["errors"].as_array().cloned().unwrap_or_default()
}

// --- the verb ---------------------------------------------------------------------------------------

/// `af stack apply [--drop <seq>] [--dry-run]`.
pub fn run(drop_seq: Option<u64>, dry_run: bool) -> Outcome {
    let r = ready(dry_run)?;
    let h = &r.h;
    // The staging lock is held from the plan to the end of the transaction:
    // a staging verb meanwhile waits, then its CAS sees the new digest.
    let (_stag_timed, locked) = if dry_run {
        (None, None)
    } else {
        let dl = std::time::Instant::now()
            + crate::seams::lock_deadline(std::time::Duration::from_secs(60));
        let tl = crate::control::TimedLock::acquire_until(
            &staging::lock_path(&h.common, Kind::Stacks),
            "stack-staging",
            dl,
            crate::control::HolderKillPolicy::AfterOwnerAge,
        )
        .map_err(|e| match e {
            crate::control::LockError::Busy(m) => (format!("busy: stack: staging lock: {m}"), 3),
            crate::control::LockError::Io(ioe) => (format!("stack: staging lock: {ioe}"), 1),
        })?;
        tl.verify_lock_inode()
            .map_err(|e| (format!("stack: staging lock: {e}"), 1))?;
        let lk = staging::lock_prelocked_in(tl.dir_fd(), &h.common, Kind::Stacks)
            .map_err(|e| (format!("stack: staging lock: {e}"), 1))?;
        (Some(tl), Some(lk))
    };
    let (staging_bytes, staged) = match &locked {
        Some(l) => l.read().map_err(|e| (format!("stack: {e}"), 2))?,
        None => {
            let bytes = r
                .root
                .read(Path::new(STAGING))
                .map_err(|e| (format!("stack: {STAGING}: {e}"), 2))?;
            let s =
                staging::read(&h.common, Kind::Stacks).map_err(|e| (format!("stack: {e}"), 2))?;
            (bytes, s)
        }
    };
    let mut staged = staged.entries;
    staged.sort_by_key(|e| e["seq"].as_u64().unwrap_or(0));
    let team_bytes = read_decl(&r.root, TEAM)?;
    let local_bytes = read_decl(&r.root, LOCAL)?;
    let skills = SkillInputs {
        local: decl::read_optional(&h.leader.join(".agent-flow").join("skills.local.yaml"))
            .map_err(|e| (format!("stack: {e}"), 2))?
            .map(|s| s.bytes),
        staging: staging::read(&h.common, Kind::Skills)
            .map_err(|e| (format!("stack: {e}"), 2))?
            .entries,
    };
    let journal = txn::journal(&r.root, JOURNAL).map_err(|e| (format!("stack: {e}"), 1))?;
    let views = runsel::all(&h.leader, &h.common);
    let verb = if drop_seq.is_some() { "drop" } else { "apply" };

    // The reference: the pin of the files with the staging read as the
    // declaration it names.
    let ref_decls = decls_of(h, &team_bytes, &local_bytes, &staged, &skills, true)
        .map_err(|e| (format!("stack: {e}"), 2))?;
    let (ref_report, ref_pins) = stack_staging::check_with(h, &ref_decls, &views);

    let mut errors: Vec<Value> = Vec::new();
    let mut warnings: Vec<Value> = Vec::new();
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
        Err(e) => errors.push(e),
    }
    let mut remaining = staged.clone();
    match drop_seq {
        Some(seq) => match staged.iter().position(|e| e["seq"].as_u64() == Some(seq)) {
            Some(i) => {
                ops.push(json!({"op": "drop", "seq": seq, "id": staged[i]["id"], "scope": staged[i]["scope"],
                                "stack": staged[i]["stack"], "file": null, "changed": true}));
                remaining.remove(i);
            }
            None => errors.push(error(
                "unknown_seq",
                format!(
                    "no staged stack entry with seq {seq} (pending: {})",
                    staged.len()
                ),
            )),
        },
        None => {
            if ref_report["ok"] != json!(true) {
                errors.extend(errors_of(&ref_report));
            }
            if errors.is_empty() {
                for e in &staged {
                    match apply_entry(&mut files, e) {
                        Ok((file, changed)) => {
                            ops.push(json!({"op": e["op"], "id": e["id"], "scope": e["scope"], "seq": e["seq"],
                                            "stack": e["stack"], "file": file, "changed": changed}));
                            consumed.push(e["seq"].as_u64().unwrap_or(0));
                        }
                        Err(f) => {
                            errors.push(f);
                            break;
                        }
                    }
                }
            }
            remaining.clear();
        }
    }

    // The declarations after the change, and the self-check.
    let new_team = files.team.as_ref().map(|t| t.as_bytes().to_vec());
    let new_local = files.local.as_ref().map(|t| t.as_bytes().to_vec());
    let mut after: (Value, Option<StackPins>) = (json!({"errors": []}), None);
    let mut team_declared = false;
    if errors.is_empty() {
        match decls_of(h, &new_team, &new_local, &remaining, &skills, true) {
            Ok(d) => {
                team_declared = d.team.as_ref().and_then(|t| t.stacks.as_ref()).is_some();
                after = stack_staging::check_with(h, &d, &views);
            }
            Err(e) => errors.push(error(
                "declaration",
                format!("the edited declarations do not read: {e}"),
            )),
        }
    }
    if errors.is_empty() {
        if verb == "apply" {
            errors.extend(errors_of(&after.0));
            if let (true, Some(before), Some(now)) = (errors.is_empty(), &ref_pins, &after.1) {
                let (b, bp, border) = projection(before);
                let (a, ap, aorder) = projection(now);
                if b != a || bp != ap {
                    errors.push(error(
                        "apply_mismatch",
                        "applying the staged entries would change the stacks the next `start` pins: an entry lands \
                         in a declaration file this selection does not honour (a `--local` entry while the team pin \
                         does not allow local overrides, or local entries next to a new team declaration) — \
                         `af stack apply --drop <seq>` and stage it again with the other scope; nothing was written",
                    ));
                } else if border != aorder {
                    warnings.push(json!({
                        "code": "W-STACK-ORDER",
                        "text": "the stack order changes: an entry goes to the end of its declaration file, after \
                                 the stacks staging applied it before — the next run pins `after`",
                    }));
                }
            }
        } else {
            let before = errors_of(&ref_report);
            errors.extend(
                errors_of(&after.0)
                    .into_iter()
                    .filter(|e| !before.iter().any(|b| b["message"] == e["message"])),
            );
        }
    }
    if errors.is_empty()
        && !team_declared
        && std::env::var("AGENT_FLOW_PROFILE").is_ok_and(|v| !v.is_empty())
    {
        warnings.push(json!({
            "code": "W-ENV",
            "text": "AGENT_FLOW_PROFILE is set: without a team declaration this shell's next start pins it first",
        }));
    }

    // The changes, in transaction order.
    let mut changes: Vec<Change> = Vec::new();
    let mut file_rows: Vec<Value> = Vec::new();
    if errors.is_empty() {
        for (rel, old, new) in [
            (TEAM, &team_bytes, &new_team),
            (LOCAL, &local_bytes, &new_local),
        ] {
            if old != new {
                file_rows.push(
                    json!({"path": rel, "before": old.as_deref().map(fsutil::sha256_hex),
                                      "after": new.as_deref().map(fsutil::sha256_hex)}),
                );
                changes.push(Change {
                    path: rel.to_owned(),
                    before: old.clone(),
                    after: new.clone(),
                    mode: 0o644,
                    backup: old.is_some(),
                });
            }
        }
        if remaining != staged {
            let bytes = if remaining.is_empty() {
                Ok(None)
            } else {
                staging::render(Kind::Stacks, &remaining).map(Some)
            };
            match bytes {
                Ok(after_bytes) => changes.push(Change {
                    path: STAGING.to_owned(),
                    before: staging_bytes.clone(),
                    after: after_bytes,
                    mode: 0o600,
                    backup: false,
                }),
                Err(e) => errors.push(error("staging", e.to_string())),
            }
        }
    }
    let effective = after.1.as_ref().map(|p| p.effective_digest.clone());
    let preview = if !errors.is_empty() {
        format!(
            "거부: {}",
            errors[0]["message"].as_str().unwrap_or_default()
        )
    } else if changes.is_empty() {
        "변경 없음".to_owned()
    } else {
        format!(
            "{verb}: {} op · 파일 {} — {}",
            ops.len(),
            file_rows.len(),
            if dry_run {
                "preview"
            } else {
                "applied (team.yaml 변경은 commit·PR로 공유)"
            }
        )
    };
    let mut out = json!({
        "change": "stack",
        "verb": verb,
        "dry_run": dry_run,
        "applies": if dry_run { "preview" } else { "now" },
        "ops": ops,
        "consumed": if errors.is_empty() { json!(consumed) } else { json!([]) },
        "before": side(&ref_report, ref_pins.as_ref()),
        "after": side(&after.0, after.1.as_ref()),
        "files": file_rows,
        "warnings": warnings,
        "errors": errors,
        "journal": {"txn": null, "resumed": journal.open},
        "note": "설치 등급 — 활성 run 0일 때만; 다음 `af start`부터 이 선언이 pin된다",
        "preview": preview,
    });
    if journal.corrupt.is_some() {
        out["journal"]["corrupt"] = json!(journal.corrupt);
    }
    if !out["errors"].as_array().is_some_and(Vec::is_empty) {
        return Ok((line(&out), 2));
    }
    // Nothing to change: done — unless a dead run left its intent open,
    // which an empty transaction closes (`resumes` names it).
    if dry_run || (changes.is_empty() && journal.open.is_none()) {
        return Ok((line(&out), 0));
    }
    let mut fields = Map::new();
    fields.insert("consumed".into(), json!(consumed));
    fields.insert(
        "warnings".into(),
        json!(
            out["warnings"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|w| w["code"].as_str())
                .collect::<Vec<_>>()
        ),
    );
    fields.insert("effective_digest".into(), json!(effective));
    let by =
        json!({"principal": r.principal.kind(), "channel": "cli", "run": null, "session_id": null});
    match txn::commit(
        &r.root,
        JOURNAL,
        &journal,
        BACKUPS,
        &format!("stack.{verb}"),
        by,
        fields,
        &changes,
        &[],
    ) {
        Ok(done) => {
            out["journal"] = json!({"txn": done.txn, "resumed": done.resumed});
            drop(locked);
            Ok((line(&out), 0))
        }
        Err(e) => Err((
            format!(
                "stack: {e} — the previous declarations and staging are in place (nothing applied)"
            ),
            1,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(op: &str, id: &str, scope: &str, stack: Value) -> Value {
        json!({"op": op, "id": id, "scope": scope, "stack": stack})
    }

    #[test]
    fn sequential_application_is_idempotent() {
        let mut files = Files {
            team: Some("schema: 1\nprofile: python\n".to_owned()),
            local: None,
        };
        let entries = [
            entry(
                "set",
                "svc",
                "team",
                json!({"id": "svc", "profile": "python", "root": "s"}),
            ),
            entry(
                "set",
                "loc",
                "local",
                json!({"id": "loc", "profile": "python", "root": "l", "provision_root": "l"}),
            ),
            entry("remove", "default", "team", Value::Null),
        ];
        for e in &entries {
            assert!(apply_entry(&mut files, e).unwrap().1, "{e}");
        }
        assert_eq!(
            files.team.as_deref(),
            Some("schema: 1\nstacks:\n  - {id: svc, profile: python, root: s}\n")
        );
        assert_eq!(
            files.local.as_deref(),
            Some("schema: 1\nstacks:\n  - {id: loc, profile: python, root: l}\n")
        );
        // Again: every entry is already reflected.
        let (team, local) = (files.team.clone(), files.local.clone());
        for e in &entries {
            assert!(!apply_entry(&mut files, e).unwrap().1, "{e}");
        }
        assert_eq!((files.team, files.local), (team, local));
    }

    #[test]
    fn items_spell_only_what_differs_from_the_defaults() {
        let keys = |v: Value| item(&v).iter().map(|(k, _)| *k).collect::<Vec<_>>();
        assert_eq!(
            keys(
                json!({"id": "a", "profile": "p", "root": "x", "provision_root": "x", "depends_on": [], "gates_always": false})
            ),
            ["id", "profile", "root"]
        );
        assert_eq!(
            keys(
                json!({"id": "a", "profile": "p", "root": "x", "provision_root": ".", "depends_on": ["b"], "gates_always": true})
            ),
            [
                "id",
                "profile",
                "root",
                "provision_root",
                "depends_on",
                "gates_always"
            ]
        );
    }
}
