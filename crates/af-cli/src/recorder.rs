//! The mid-run recorders and the SPEC observation (design §5 `spec.observed`,
//! §6 `spec confirm`·`spec approve`·`policy override`, §13(d); R11 midrun r1
//! §4.1·§4.2; §20.2 PR 13).
//!
//! The recorders are called by the agent after the user's chat
//! confirmation (nobody types them at a terminal, #162). Each runs under the
//! run lock against the ledger it reads there, records at most one fact and
//! prints one JSON line `{run, result, …, appended}`; every refusal is rc 2
//! and writes nothing:
//!
//! - `spec confirm --worktree <int> --spec-rev <n> --delta <digest>`:
//!   re-reads the int ws artifact, recomputes its delta against rev n (the
//!   latest), and appends `spec.delta_confirmed{rev n+1}` when the digest is
//!   the one shown (G-P6 limits, the common secret check first);
//! - `spec approve <spec-id> --worktree <int> --spec-rev <n>`: a `manual`
//!   item of rev n → `approval.spec_item{spec_id, item_digest, spec_rev}`
//!   (the same item again is a no-op);
//! - `policy override <key> <value> --worktree <int> [--run <id>]`: an
//!   enumerated key, inside the kit envelope, not the current value →
//!   `policy.override{source: user, effective: true}`; allowed while the run
//!   is blocked (a recovery fact, not an advance — `continue` advances).
//!
//! The principal is derived (§13 D-R15), never an argument: `human` (chat)
//! or `harness`; a CI principal is refused. The spec recorders run from the
//! run's int ws only (#370); `policy override` also from the leader with
//! `--run`.

use std::path::{Path, PathBuf};

use af_core::ledger::{Record, sha256_hex};
use af_core::next::{fold, spec_latest};
use af_core::record::{Payload, SpecItem};
use af_core::specdelta;
use af_core::{Blocked, Decision};
use serde_json::{Map, Value, json};

use crate::lifecycle::{self, Select};
use crate::principal::{self, Principal};
use crate::store::{AppendError, RunDir};
use crate::{VERSION, line, runsel, start};

type Outcome = Result<(String, u8), (String, u8)>;

/// The kit's `policy_envelope.override_max` (잠정 §31): the enumerated keys
/// and their largest value. `start` narrows it by the team declaration and
/// pins it (`bundle.pinned.policy_envelope`); the recorder reads the pin.
pub const OVERRIDE_MAX: &[(&str, u64)] = &[
    ("provider_retry.max", 10),
    ("max_schema_errors", 30),
    ("render.max_tokens", 32_000),
    ("decisions.max_total", 12),
];

pub enum Recorder {
    Confirm {
        worktree: String,
        rev: u64,
        delta: String,
    },
    Approve {
        spec_id: String,
        worktree: String,
        rev: u64,
    },
    Override {
        key: String,
        value: String,
        worktree: String,
        run: Option<String>,
    },
    /// `decision answer <id> --worktree <int> (--option <n> | --text <s>)` (§35 6).
    Answer {
        id: String,
        worktree: String,
        option: Option<u64>,
        text: Option<String>,
    },
}

/// `decision answer …` (the words after `decision`).
pub fn parse_decision(args: &[&str]) -> Option<Recorder> {
    let ["answer", id, rest @ ..] = args else {
        return None;
    };
    if id.starts_with('-') {
        return None;
    }
    let o = options(rest, &["--worktree", "--option", "--text"])?;
    let option = match get(&o, "--option") {
        Some(n) => Some(n.parse::<u64>().ok().filter(|n| *n >= 1)?),
        None => None,
    };
    let text = get(&o, "--text").map(str::to_owned);
    if option.is_none() && text.is_none() {
        return None;
    }
    Some(Recorder::Answer {
        id: (*id).to_owned(),
        worktree: get(&o, "--worktree")?.to_owned(),
        option,
        text,
    })
}

/// `--name value` pairs after the positional words; each name once.
fn options<'a>(words: &[&'a str], names: &[&str]) -> Option<Vec<(String, &'a str)>> {
    let mut out: Vec<(String, &str)> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let name = words[i];
        if !names.contains(&name) || out.iter().any(|(n, _)| n == name) {
            return None;
        }
        let value = *words.get(i + 1)?;
        out.push((name.to_owned(), value));
        i += 2;
    }
    Some(out)
}

fn get<'a>(opts: &[(String, &'a str)], name: &str) -> Option<&'a str> {
    opts.iter().find(|(n, _)| n == name).map(|(_, v)| *v)
}

fn rev(word: &str) -> Option<u64> {
    word.parse::<u64>().ok().filter(|n| *n >= 1)
}

/// `spec confirm …` / `spec approve …` (the words after `spec`).
pub fn parse_spec(args: &[&str]) -> Option<Recorder> {
    match args {
        ["confirm", rest @ ..] => {
            let o = options(rest, &["--worktree", "--spec-rev", "--delta"])?;
            Some(Recorder::Confirm {
                worktree: get(&o, "--worktree")?.to_owned(),
                rev: rev(get(&o, "--spec-rev")?)?,
                delta: get(&o, "--delta")?.to_owned(),
            })
        }
        ["approve", spec_id, rest @ ..] if !spec_id.starts_with('-') => {
            let o = options(rest, &["--worktree", "--spec-rev"])?;
            Some(Recorder::Approve {
                spec_id: (*spec_id).to_owned(),
                worktree: get(&o, "--worktree")?.to_owned(),
                rev: rev(get(&o, "--spec-rev")?)?,
            })
        }
        _ => None,
    }
}

/// `policy override <key> <value> --worktree <int> [--run <id>]`.
pub fn parse_policy(args: &[&str]) -> Option<Recorder> {
    let ["override", key, value, rest @ ..] = args else {
        return None;
    };
    if key.starts_with('-') {
        return None;
    }
    let o = options(rest, &["--worktree", "--run"])?;
    let run = get(&o, "--run");
    if run.is_some_and(|r| !runsel::is_uuidv7(r)) {
        return None;
    }
    Some(Recorder::Override {
        key: (*key).to_owned(),
        value: (*value).to_owned(),
        worktree: get(&o, "--worktree")?.to_owned(),
        run: run.map(str::to_owned),
    })
}

fn refuse(message: impl Into<String>) -> (String, u8) {
    (format!("{} — nothing was recorded", message.into()), 2)
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

// --- the SPEC artifact ---------------------------------------------------------------------

/// The artifact as read now: its digest and its items (`Err`: it does not
/// parse as SPEC items — the reason, never its text).
struct Artifact {
    digest: String,
    items: Result<Vec<SpecItem>, String>,
    /// A secret-shaped line anywhere in an unparsed artifact.
    raw_secret: bool,
}

fn artifact_path(records: &[Record]) -> Option<String> {
    records.iter().find_map(|r| match &r.payload {
        Payload::SpecBaselined(b) => Some(b.artifact_path.clone()),
        _ => None,
    })
}

fn read_artifact(ws: &Path, rel: &str) -> Artifact {
    let path = ws.join(rel);
    let regular = std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_file());
    let bytes = if regular {
        std::fs::read(&path).ok()
    } else {
        None
    };
    let Some(bytes) = bytes else {
        return Artifact {
            // Not the digest of any content: a missing or unreadable artifact
            // is its own observation (fail closed, never "no change").
            digest: sha256_hex(format!("unreadable\0{rel}").as_bytes()),
            items: Err(format!("{rel} is missing or not a readable regular file")),
            raw_secret: false,
        };
    };
    let digest = sha256_hex(&bytes);
    let Ok(text) = String::from_utf8(bytes) else {
        return Artifact {
            digest,
            items: Err(format!("{rel} is not UTF-8")),
            raw_secret: false,
        };
    };
    let raw_secret = text
        .lines()
        .any(|l| af_core::secret::secret_shaped(l).is_some());
    let items = start::parse_spec(&text).and_then(|items| {
        items
            .into_iter()
            .map(|v| serde_json::from_value::<SpecItem>(v).map_err(|e| e.to_string()))
            .collect::<Result<Vec<_>, _>>()
    });
    Artifact {
        digest,
        items: items.map_err(|e| format!("{rel}: {e}")),
        raw_secret,
    }
}

fn delta_secret(items: &[af_core::record::SpecDeltaItem]) -> bool {
    let value = json!({"items": items});
    !af_core::secret::free_strings("spec.observed", &value)
        .iter()
        .all(|(_, text)| af_core::secret::secret_shaped(text).is_none())
}

/// The `spec.observed` payload `continue` records for the int ws artifact,
/// or `None` when `(artifact_digest, delta_digest)` is the previous
/// observation's (D-M17: on change only). An artifact with a secret-shaped
/// string is observed without its text (`items: []`, `secret_shaped`,
/// §13(d)); one that is missing, unreadable or does not parse is pending
/// until it is a parsable regular file again (its delta
/// digest is derived from the artifact digest — fail closed).
pub fn observe_spec(ws: &Path, records: &[Record]) -> Option<Value> {
    let rel = artifact_path(records)?;
    let (_, latest) = spec_latest(records)?;
    let artifact = read_artifact(ws, &rel);
    let (items, digest, secret) = match &artifact.items {
        Ok(now) => {
            let d = specdelta::delta(&latest, now);
            let digest = specdelta::delta_digest(&d);
            if delta_secret(&d) {
                (Vec::new(), digest, true)
            } else {
                (d, digest, false)
            }
        }
        Err(_) => {
            let unparsed = sha256_hex(format!("unparsed\0{}", artifact.digest).as_bytes());
            (Vec::new(), Some(unparsed), artifact.raw_secret)
        }
    };
    let previous = match specdelta::latest_observed(records) {
        Some((_, o)) => (o.artifact_digest.clone(), o.delta_digest.clone()),
        None => (latest_artifact_digest(records).unwrap_or_default(), None),
    };
    if previous == (artifact.digest.clone(), digest.clone()) {
        return None;
    }
    let n = records
        .iter()
        .filter(|r| matches!(r.payload, Payload::SpecObserved(_)))
        .count() as u64
        + 1;
    Some(json!({
        "observation_seq": n,
        "artifact_digest": artifact.digest,
        "delta_digest": digest,
        "items": items,
        "secret_shaped": secret,
    }))
}

/// The artifact digest the latest spec rev recorded.
fn latest_artifact_digest(records: &[Record]) -> Option<String> {
    records.iter().rev().find_map(|r| match &r.payload {
        Payload::SpecDeltaConfirmed(d) => Some(d.artifact_digest.clone()),
        Payload::SpecBaselined(b) => Some(b.artifact_digest.clone()),
        _ => None,
    })
}

// --- the common recorder frame ---------------------------------------------------------------

struct Frame {
    common: PathBuf,
    run: String,
    dir: RunDir,
    ws: PathBuf,
    ws_name: String,
    /// The session of the run's latest owner binding (§35 6 audit).
    session: Option<String>,
}

/// Select the run of `--worktree` and check where the call comes from:
/// the run's int ws (or, with `allow_leader`, the leader with `--run`).
fn frame(worktree: &str, run: Option<&str>, allow_leader: bool) -> Result<Frame, (String, u8)> {
    let w = lifecycle::here()?;
    let views = runsel::all(&w.leader, &w.common);
    let sel = Select {
        run: run.map(str::to_owned),
        worktree: Some(worktree.to_owned()),
    };
    let run = lifecycle::resolve(&w, &views, &sel, true)?.expect("required");
    lifecycle::refuse_foreign(&w, &views, &run)?;
    let dir = lifecycle::open_run(&w.common, &run)?;
    let read = lifecycle::read_records(&dir)?;
    let Some((ws_name, ws, true, _)) = runsel::integration_ws(&read.ledger.records) else {
        return Err(refuse(format!(
            "run {run} has no live integration workspace"
        )));
    };
    let in_ws = w.location.linked && canonical(&ws) == canonical(&w.location.top);
    let at_leader = !w.location.linked && canonical(&w.location.top) == canonical(&w.leader);
    if !(in_ws || (allow_leader && at_leader && sel.run.is_some())) {
        return Err(refuse(format!(
            "this recorder runs inside the run's integration workspace {}{} ({} is not it)",
            ws.display(),
            if allow_leader {
                " (or at the leader with --run <id>)"
            } else {
                ""
            },
            w.location.top.display()
        )));
    }
    let session = af_boundary::binding::read_run(&w.common, &run)
        .into_iter()
        .max_by_key(|b| b.seq)
        .map(|b| b.session_id);
    Ok(Frame {
        common: w.common,
        run,
        dir,
        ws,
        ws_name,
        session,
    })
}

/// The records under the lock, refusing a damaged, newer, foreign-kit or
/// ended run and a CI principal.
fn locked_records(
    f: &Frame,
    lock: &crate::store::RunLock,
    allow_worker: bool,
) -> Result<(Vec<Record>, Principal), (String, u8)> {
    // CONTRACTS.md §6.5: check `abort.intent` immediately upon acquiring `run.lock`.
    crate::scope::check_intent_under_lock(&f.dir, &f.common, &f.run, lock)?;
    let read = lifecycle::read_records(&f.dir)?;
    if read.error.is_some() {
        return Err(refuse(format!(
            "run {}: the ledger is damaged or newer than this kit",
            f.run
        )));
    }
    let records = read.ledger.records;
    if let Some(pinned) = lifecycle::pinned_kit(&records)
        && pinned != VERSION
    {
        return Err(refuse(format!(
            "run {} was started by kit {pinned}; this kit is {VERSION}",
            f.run
        )));
    }
    crate::scope::check_not_held(&f.common, &f.run)?;
    if crate::scope::is_run_paused(&records) {
        return Err((format!("run_not_live: run {} is paused", f.run), 2));
    }
    if runsel::ended(&records) {
        // A change after the run ended is a new run (R11 §2.1 C8).
        return Err(refuse(format!(
            "run {} has ended: it takes no SPEC or plan change — a change now is a new run (`af start`)",
            f.run
        )));
    }
    let principal = principal::of_run_scoped(Some(&f.common), Some(&f.run), &records);
    if principal == Principal::Ci {
        return Err(refuse(
            "a recorder writes a human (chat) or harness decision; this call's principal is ci \
             (D-R15: the principal is derived, never a flag)",
        ));
    }
    if !allow_worker
        && (principal == Principal::Worker || principal::is_in_scope(Some(&f.common), Some(&f.run)))
    {
        return Err(refuse(
            "human approval/confirmation/override cannot be executed from inside an execution scope \
             (CONTRACTS.md §5.3)",
        ));
    }
    Ok((records, principal))
}

/// The spec recorders follow the leader drift check (#370): a run blocked on
/// a leader change records no SPEC decision until that is resolved.
fn refuse_on_drift(run: &str, records: &[Record]) -> Result<(), (String, u8)> {
    match fold(records).decide() {
        Decision::Blocked(
            Blocked::LeaderHeadDrift { .. }
            | Blocked::LeaderStatusDrift
            | Blocked::RepoMetadataTampered
            | Blocked::DriftUnmeasured,
        ) => Err(refuse(format!(
            "run {run} is blocked on a leader change; resolve it first (`af status --run {run}`)"
        ))),
        _ => Ok(()),
    }
}

fn append(
    f: &Frame,
    lock: &crate::store::RunLock,
    records: &[Record],
    kind: &str,
    payload: Value,
) -> Result<u64, (String, u8)> {
    let mut record: Map<String, Value> =
        start::record(kind, payload, start::controller_actor(), None, None);
    record.insert("run".into(), json!(f.run));
    // The common secret check (§5·§13(d)) before the append: only the path.
    if let Some(path) = af_core::secret::secret_field(&record) {
        return Err(refuse(format!(
            "{kind}.{path} is secret-shaped; remove the credential from the SPEC artifact"
        )));
    }
    let tail = records
        .last()
        .map_or(af_core::GENESIS.to_owned(), |r| r.hash.clone());
    match f.dir.append_locked(lock, record, &tail) {
        Ok(seq) => Ok(seq),
        Err(AppendError::AbortedIntent) => {
            let _ = crate::scope::check_intent_under_lock(&f.dir, &f.common, &f.run, lock);
            Err((
                "run_not_live: run has pending abort intent; nothing appended".to_owned(),
                2,
            ))
        }
        Err(AppendError::Conflict) => Err((
            "the ledger changed under the run lock; nothing appended".to_owned(),
            1,
        )),
        Err(AppendError::Io(e)) | Err(AppendError::DurabilityPending(e)) => {
            if e.kind() == std::io::ErrorKind::TimedOut {
                Err((format!("busy: {e}"), 3))
            } else {
                Err((format!("cannot append: {e}"), 1))
            }
        }
    }
}

// --- the recorders -------------------------------------------------------------------------

pub fn run(cmd: &Recorder) -> Outcome {
    match cmd {
        Recorder::Confirm {
            worktree,
            rev,
            delta,
        } => confirm(worktree, *rev, delta),
        Recorder::Approve {
            spec_id,
            worktree,
            rev,
        } => approve(spec_id, worktree, *rev),
        Recorder::Override {
            key,
            value,
            worktree,
            run,
        } => policy_override(key, value, worktree, run.as_deref()),
        Recorder::Answer {
            id,
            worktree,
            option,
            text,
        } => answer(id, worktree, *option, text.as_deref()),
    }
}

fn latest_rev(run: &str, records: &[Record], rev: u64) -> Result<Vec<SpecItem>, (String, u8)> {
    let Some((latest, items)) = spec_latest(records) else {
        return Err(refuse(format!("run {run} has no SPEC baseline")));
    };
    if latest != rev {
        return Err(refuse(format!(
            "--spec-rev {rev} is not the latest SPEC rev of run {run} (rev {latest})"
        )));
    }
    Ok(items)
}

fn confirm(worktree: &str, rev: u64, delta: &str) -> Outcome {
    let f = frame(worktree, None, false)?;
    let lock = crate::scope::lock_run_bounded(&f.dir, &f.run)?;
    let (records, principal) = locked_records(&f, &lock, false)?;
    refuse_on_drift(&f.run, &records)?;
    let latest = latest_rev(&f.run, &records, rev)?;
    let rel = artifact_path(&records).unwrap_or_default();
    let artifact = read_artifact(&f.ws, &rel);
    let items = artifact.items.map_err(refuse)?;
    if items.len() > specdelta::ITEMS_MAX {
        return Err(refuse(format!(
            "the SPEC has {} items; at most {} (G-P6)",
            items.len(),
            specdelta::ITEMS_MAX
        )));
    }
    let changes = specdelta::delta(&latest, &items);
    let Some(digest) = specdelta::delta_digest(&changes) else {
        return Err(refuse(format!(
            "{rel} has no delta against rev {rev}: nothing to confirm"
        )));
    };
    if digest != delta {
        return Err(refuse(format!(
            "the delta of {rel} against rev {rev} is now {digest}, not --delta {delta}: the artifact \
             changed since it was shown — show the user the current delta (`af status --worktree {}`)",
            f.ws_name
        )));
    }
    for (i, change) in changes.iter().enumerate() {
        if change
            .requirement_after
            .as_ref()
            .is_some_and(|t| t.len() > specdelta::REQUIREMENT_MAX_BYTES)
        {
            return Err(refuse(format!(
                "spec.delta_confirmed.payload.items[{i}].requirement_after ({}) is longer than {} bytes \
                 (G-P6); shorten it in {rel}",
                change.spec_id,
                specdelta::REQUIREMENT_MAX_BYTES
            )));
        }
    }
    let payload = json!({
        "rev": rev + 1,
        "supersedes_rev": rev,
        "items": changes,
        "delta_digest": digest,
        "artifact_digest": artifact.digest,
        "authorized_by": principal.authorized_by(),
        "recorded_by": principal::recorded_by(f.session.as_deref()),
    });
    let seq = append(&f, &lock, &records, "spec.delta_confirmed", payload)?;
    Ok((
        line(&json!({"run": f.run, "result": "confirmed", "rev": rev + 1, "appended": [seq]})),
        0,
    ))
}

fn approve(spec_id: &str, worktree: &str, rev: u64) -> Outcome {
    let f = frame(worktree, None, false)?;
    let lock = crate::scope::lock_run_bounded(&f.dir, &f.run)?;
    let (records, principal) = locked_records(&f, &lock, false)?;
    refuse_on_drift(&f.run, &records)?;
    let items = latest_rev(&f.run, &records, rev)?;
    let Some(item) = items.iter().find(|i| i.spec_id == spec_id) else {
        return Err(refuse(format!("rev {rev} has no item {spec_id:?}")));
    };
    if item.verifier.kind != af_core::record::VerifierKind::Manual {
        return Err(refuse(format!(
            "{spec_id} is verified by the controller ({:?}), not by a manual approval",
            item.verifier.kind
        )));
    }
    let digest = specdelta::item_digest(item);
    let already = records.iter().any(|r| {
        matches!(&r.payload, Payload::ApprovalSpecItem(a) if a.spec_id == spec_id && a.item_digest == digest)
    });
    if already {
        return Ok((
            line(&json!({"run": f.run, "result": "unchanged", "spec_id": spec_id, "appended": []})),
            0,
        ));
    }
    let payload = json!({
        "spec_id": spec_id,
        "item_digest": digest,
        "spec_rev": rev,
        "authorized_by": principal.authorized_by(),
        "recorded_by": principal::recorded_by(f.session.as_deref()),
    });
    let seq = append(&f, &lock, &records, "approval.spec_item", payload)?;
    Ok((
        line(&json!({"run": f.run, "result": "approved", "spec_id": spec_id, "appended": [seq]})),
        0,
    ))
}

fn policy_override(key: &str, value: &str, worktree: &str, run: Option<&str>) -> Outcome {
    let Some((_, kit_max)) = OVERRIDE_MAX.iter().find(|(k, _)| *k == key) else {
        return Err(refuse(format!(
            "{key:?} cannot be overridden during a run; the keys are {}",
            OVERRIDE_MAX
                .iter()
                .map(|(k, _)| *k)
                .collect::<Vec<_>>()
                .join(", ")
        )));
    };
    let (min, _) = af_decl::policy::int_bounds(key);
    let Some(n) = value
        .parse::<u64>()
        .ok()
        .filter(|n| (min..=*kit_max).contains(n))
    else {
        return Err(refuse(format!(
            "{key} takes an integer in {min}..={kit_max} (policy_envelope.override_max), got {value:?}"
        )));
    };
    let f = frame(worktree, run, true)?;
    let lock = crate::scope::lock_run_bounded(&f.dir, &f.run)?;
    let (records, principal) = locked_records(&f, &lock, false)?;
    // Only the envelope the run pinned at `start` (§6·§16): never the
    // current `team.yaml`, which the leader may change mid-run.
    let pinned = records.iter().find_map(|r| match &r.payload {
        Payload::BundlePinned(b) => b.policy_envelope.as_ref(),
        _ => None,
    });
    let Some(max) = pinned.and_then(|e| e.override_max.get(key)) else {
        return Err(refuse(format!(
            "run {} pins no policy_envelope.override_max for {key}; it takes no override",
            f.run
        )));
    };
    if n > *max {
        return Err(refuse(format!(
            "{key} takes at most {max} in run {} (its pinned policy_envelope.override_max), got {n}",
            f.run
        )));
    }
    let state = fold(&records);
    let Some(policy) = state.policy() else {
        return Err(refuse(format!("run {} pins no single policy", f.run)));
    };
    let Some(current) = state.effective(key, &policy.limits) else {
        return Err(refuse(format!(
            "run {} pins no {key}: the policy is off for this run and an override does not turn it on",
            f.run
        )));
    };
    if current == n {
        return Err(refuse(format!("{key} is already {n} for run {}", f.run)));
    }
    let payload = json!({
        "key": key,
        "value": n,
        "source": "user",
        "effective": true,
        "authorized_by": principal.authorized_by(),
        "recorded_by": principal::recorded_by(f.session.as_deref()),
    });
    let seq = append(&f, &lock, &records, "policy.override", payload)?;
    Ok((
        line(
            &json!({"run": f.run, "result": "recorded", "key": key, "value": n, "appended": [seq]}),
        ),
        0,
    ))
}

/// `af decision answer` (§35 6): the answer to an opened decision, recorded
/// as `approval.user_decision`; a later answer to the same id replaces it.
fn answer(id: &str, worktree: &str, option: Option<u64>, text: Option<&str>) -> Outcome {
    let f = frame(worktree, None, false)?;
    let lock = crate::scope::lock_run_bounded(&f.dir, &f.run)?;
    let (records, principal) = locked_records(&f, &lock, true)?;
    refuse_on_drift(&f.run, &records)?;
    let Some((opened_seq, opened)) = af_core::decisions::opened(&records)
        .into_iter()
        .find(|(_, d)| d.id == id)
    else {
        return Err(refuse(format!(
            "run {} has no opened decision {id:?} (`af status --worktree {}`)",
            f.run, f.ws_name
        )));
    };
    if let Some(n) = option
        && (n as usize) > opened.options.len()
    {
        return Err(refuse(format!(
            "decision {id} has {} option(s); --option {n} is not one of them",
            opened.options.len()
        )));
    }
    if let Some(t) = text
        && (t.is_empty() || t.len() > af_core::decisions::ANSWER_TEXT_MAX)
    {
        return Err(refuse(format!(
            "--text takes 1..={} bytes",
            af_core::decisions::ANSWER_TEXT_MAX
        )));
    }
    let payload = json!({
        "decision_id": id,
        "opened_seq": opened_seq,
        "option": option,
        "text": text,
        "authorized_by": principal.authorized_by(),
        "recorded_by": principal::recorded_by(f.session.as_deref()),
    });
    let seq = append(&f, &lock, &records, "approval.user_decision", payload)?;
    Ok((
        line(
            &json!({"run": f.run, "result": "answered", "decision": id, "appended": [seq],
                     "next": "act on the answer in this workspace and commit (an empty commit if nothing \
                              changes), write the handoff for the new commit, then `af continue`; an answer \
                              that changes a criterion is a spec delta (`af spec confirm`)"}),
        ),
        0,
    ))
}
