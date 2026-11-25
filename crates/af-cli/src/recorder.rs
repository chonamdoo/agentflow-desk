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
//! - `spec confirm --worktree <int> [--run <id>] --spec-rev <n> --delta <digest>`:
//!   re-reads the int ws artifact, recomputes its delta against rev n (the
//!   latest), and appends `spec.delta_confirmed{rev n+1}` when the digest is
//!   the one shown (G-P6 limits, the common secret check first);
//! - `spec approve <spec-id> --worktree <int> [--run <id>] --spec-rev <n>`: a `manual`
//!   item of rev n → `approval.spec_item{spec_id, item_digest, spec_rev}`
//!   (the same item again is a no-op). Pass IDs starting with `--` after the
//!   options as `-- <spec-id>`;
//! - `policy override <key> <value> --worktree <int> [--run <id>]`: an
//!   enumerated key, inside the kit envelope, not the current value →
//!   `policy.override{source: user, effective: true}`; allowed while the run
//!   is blocked (a recovery fact, not an advance — `continue` advances).
//!
//! The principal is derived (§13 D-R15), never an argument: `human` (chat)
//! or `harness`; a CI principal is refused. The SPEC recorders and
//! `policy override` run from the run's int ws or from the project root
//! outside an execution scope with explicit `--run <id>` and a valid int ws (#370).

use std::ffi::OsStr;
use std::io::Read;
use std::os::fd::OwnedFd;
use std::path::{Component, Path, PathBuf};

use af_boundary::repo::{read_git_pointer_at, read_regular_file_at};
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
        run: Option<String>,
        rev: u64,
        delta: String,
    },
    Approve {
        spec_id: String,
        worktree: String,
        run: Option<String>,
        rev: u64,
    },
    Override {
        key: String,
        value: String,
        worktree: String,
        run: Option<String>,
    },
    Answer {
        id: String,
        worktree: String,
        run: Option<String>,
        option: Option<u64>,
        text: Option<AnswerText>,
        if_unanswered: bool,
    },
}

pub enum AnswerText {
    Literal(String),
    Stdin,
}

fn parse_optional_positional<'a>(
    rest: &[&'a str],
    flags: &[&str],
) -> Option<(Option<&'a str>, Vec<&'a str>, Option<&'a str>)> {
    let mut pos: Option<&'a str> = None;
    let mut opt_words: Vec<&'a str> = Vec::new();
    let mut i = 0;
    let mut after_double_dash = false;
    let mut flag = None;
    while i < rest.len() {
        let w = rest[i];
        if !after_double_dash && w == "--" {
            after_double_dash = true;
            i += 1;
        } else if !after_double_dash && flags.contains(&w) {
            if flag.replace(w).is_some() {
                return None;
            }
            i += 1;
        } else if !after_double_dash && w.starts_with("--") {
            opt_words.push(w);
            opt_words.push(rest.get(i + 1)?);
            i += 2;
        } else if pos.is_none() {
            pos = Some(w);
            i += 1;
        } else {
            return None;
        }
    }
    if after_double_dash && pos.is_none() {
        return None;
    }
    Some((pos, opt_words, flag))
}

fn parse_single_positional<'a>(rest: &[&'a str]) -> Option<(&'a str, Vec<&'a str>)> {
    let (pos, opt_words, _) = parse_optional_positional(rest, &[])?;
    pos.map(|p| (p, opt_words))
}

/// `decision answer …` (the words after `decision`).
pub fn parse_decision(args: &[&str]) -> Option<Recorder> {
    let ["answer", rest @ ..] = args else {
        return None;
    };
    let (pos_id, opt_words, flag) =
        parse_optional_positional(rest, &["--text-stdin", "--if-unanswered"])?;
    let o = options(
        &opt_words,
        &["--worktree", "--run", "--id", "--option", "--text"],
    )?;
    let id = match (pos_id, get(&o, "--id")) {
        (Some(p), None) => p,
        (None, Some(flag_id)) => flag_id,
        _ => return None,
    };
    let option = match get(&o, "--option") {
        Some(n) => Some(n.parse::<u64>().ok().filter(|n| *n >= 1)?),
        None => None,
    };
    let text = match (flag, option, get(&o, "--text")) {
        (Some("--text-stdin"), None, None) => Some(AnswerText::Stdin),
        (None, _, Some(literal)) => Some(AnswerText::Literal(literal.to_owned())),
        (None | Some("--if-unanswered"), Some(_), None) => None,
        _ => return None,
    };
    Some(Recorder::Answer {
        id: id.to_owned(),
        worktree: get(&o, "--worktree")?.to_owned(),
        run: optional_run(&o)?,
        option,
        text,
        if_unanswered: flag.is_some(),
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

fn optional_run(opts: &[(String, &str)]) -> Option<Option<String>> {
    let run = get(opts, "--run");
    if run.is_some_and(|r| !runsel::is_uuidv7(r)) {
        return None;
    }
    Some(run.map(str::to_owned))
}

fn rev(word: &str) -> Option<u64> {
    word.parse::<u64>().ok().filter(|n| *n >= 1)
}

/// `spec confirm …` / `spec approve …` (the words after `spec`).
pub fn parse_spec(args: &[&str]) -> Option<Recorder> {
    match args {
        ["confirm", rest @ ..] => {
            let o = options(rest, &["--worktree", "--run", "--spec-rev", "--delta"])?;
            Some(Recorder::Confirm {
                worktree: get(&o, "--worktree")?.to_owned(),
                run: optional_run(&o)?,
                rev: rev(get(&o, "--spec-rev")?)?,
                delta: get(&o, "--delta")?.to_owned(),
            })
        }
        ["approve", rest @ ..] => {
            let (id, opt_words) = parse_single_positional(rest)?;
            let o = options(&opt_words, &["--worktree", "--run", "--spec-rev"])?;
            Some(Recorder::Approve {
                spec_id: id.to_owned(),
                worktree: get(&o, "--worktree")?.to_owned(),
                run: optional_run(&o)?,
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
    Some(Recorder::Override {
        key: (*key).to_owned(),
        value: (*value).to_owned(),
        worktree: get(&o, "--worktree")?.to_owned(),
        run: optional_run(&o)?,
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
    parse_artifact_bytes(rel, bytes)
}

fn parse_artifact_bytes(rel: &str, bytes: Option<Vec<u8>>) -> Artifact {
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
    leader: PathBuf,
    run: String,
    dir: RunDir,
    ws: PathBuf,
    ws_name: String,
    /// The session of the run's latest owner binding (§35 6 audit).
    session: Option<String>,
}

impl Frame {
    fn validate_worktree(&self, records: &[Record]) -> Result<(), (String, u8)> {
        let allocated = runsel::integration_ws(records)
            .is_some_and(|(name, path, live, _)| live && name == self.ws_name && path == self.ws);
        if !allocated
            || lifecycle::verified_ws_registration(
                &self.common,
                &self.leader,
                &self.run,
                &self.ws,
                records,
            )
            .is_none()
        {
            return Err(refuse(format!(
                "run {} has no valid integration workspace at {}",
                self.run,
                self.ws.display()
            )));
        }
        Ok(())
    }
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
    let outside_scope = match principal::caller_scope(Some(&w.common), Some(&run)) {
        principal::CallerScope::Outside => true,
        principal::CallerScope::Run(owner) if owner == run => false,
        _ => {
            return Err(refuse(format!(
                "forbidden_in_leaf: caller scope does not own run {run}"
            )));
        }
    };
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
    if !(in_ws || (allow_leader && at_leader && outside_scope && sel.run.is_some())) {
        return Err(refuse(format!(
            "this recorder runs inside the run's integration workspace {}{} ({} is not it)",
            ws.display(),
            if allow_leader {
                " (or from the project root with --run <uuidv7>)"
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
    let frame = Frame {
        common: w.common,
        leader: w.leader,
        run,
        dir,
        ws,
        ws_name,
        session,
    };
    frame.validate_worktree(&read.ledger.records)?;
    Ok(frame)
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
    if let Err(reason) = crate::judge_rules::judge_rules_compat(&records) {
        return Err(refuse(format!(
            "run {}: incompatible judge_rules ({reason})",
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
    f.validate_worktree(&records)?;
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

pub(crate) fn is_drift_blocked(decision: &Decision) -> bool {
    matches!(
        decision,
        Decision::Blocked(
            Blocked::LeaderHeadDrift { .. }
                | Blocked::LeaderStatusDrift
                | Blocked::RepoMetadataTampered
                | Blocked::DriftUnmeasured,
        )
    )
}

/// The spec recorders follow the leader drift check (#370): a run blocked on
/// a leader change records no SPEC decision until that is resolved.
fn refuse_on_drift(run: &str, records: &[Record]) -> Result<(), (String, u8)> {
    if is_drift_blocked(&fold(records).decide()) {
        return Err(refuse(format!(
            "run {run} is blocked on a leader change; resolve it first (`af status --run {run}`)"
        )));
    }
    Ok(())
}

fn append<F: FnOnce() -> std::io::Result<()>>(
    f: &Frame,
    lock: &crate::store::RunLock,
    records: &[Record],
    kind: &str,
    payload: Value,
    before_gate: impl FnOnce() -> std::io::Result<F>,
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
    match f
        .dir
        .append_locked_checked(lock, record, &tail, before_gate)
    {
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
        Err(AppendError::Io(e)) if e.kind() == std::io::ErrorKind::InvalidData => {
            Err((e.to_string(), 2))
        }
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
            run,
            rev,
            delta,
        } => confirm(worktree, run.as_deref(), *rev, delta),
        Recorder::Approve {
            spec_id,
            worktree,
            run,
            rev,
        } => approve(spec_id, worktree, run.as_deref(), *rev),
        Recorder::Override {
            key,
            value,
            worktree,
            run,
        } => policy_override(key, value, worktree, run.as_deref()),
        Recorder::Answer {
            id,
            worktree,
            run,
            option,
            text,
            if_unanswered,
        } => answer(
            id,
            worktree,
            run.as_deref(),
            *option,
            text.as_ref(),
            *if_unanswered,
        ),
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

#[cfg(target_os = "macos")]
fn dev_u64(dev: rustix::fs::Dev) -> u64 {
    u64::from(dev.cast_unsigned())
}

#[cfg(target_os = "linux")]
fn dev_u64(dev: rustix::fs::Dev) -> u64 {
    dev
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn dev_u64(dev: rustix::fs::Dev) -> u64 {
    u64::from(dev)
}

fn invalid_ws(f: &Frame) -> (String, u8) {
    refuse(format!(
        "run {} has no valid integration workspace at {}",
        f.run,
        f.ws.display()
    ))
}

fn invalid_data((message, _): (String, u8)) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, message)
}

fn spec_changed(f: &Frame, rel: &str) -> std::io::Error {
    invalid_data(refuse(format!(
        "{rel} changed during spec confirm — show the user the current delta (`af status --worktree {}`)",
        f.ws_name
    )))
}

fn open_dir_nofollow(path: &Path) -> rustix::io::Result<OwnedFd> {
    rustix::fs::open(
        path,
        rustix::fs::OFlags::RDONLY
            | rustix::fs::OFlags::DIRECTORY
            | rustix::fs::OFlags::NOFOLLOW
            | rustix::fs::OFlags::NONBLOCK
            | rustix::fs::OFlags::CLOEXEC,
        rustix::fs::Mode::empty(),
    )
}

fn forward_gitdir(ws_fd: &OwnedFd, ws: &Path) -> Option<(PathBuf, rustix::fs::Stat)> {
    let (text, stat) = read_git_pointer_at(ws_fd, Path::new(".git"))?;
    Some((ws.join(text.trim_end().strip_prefix("gitdir: ")?), stat))
}

fn reverse_worktree(entry_fd: &OwnedFd, gitdir: &Path) -> Option<(PathBuf, rustix::fs::Stat)> {
    let (text, stat) = read_git_pointer_at(entry_fd, Path::new("gitdir"))?;
    let dotgit = gitdir.join(text.trim_end());
    if dotgit.file_name()? != OsStr::new(".git") {
        return None;
    }
    Some((dotgit.parent()?.to_owned(), stat))
}

fn open_parent_at<'a>(ws_fd: &OwnedFd, rel: &'a str) -> Option<(OwnedFd, &'a OsStr)> {
    let mut parts: Vec<&OsStr> = Vec::new();
    for comp in Path::new(rel).components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(p) => parts.push(p),
            Component::RootDir | Component::Prefix(_) | Component::ParentDir => return None,
        }
    }
    let (last, parents) = parts.split_last()?;
    let mut dir = ws_fd.try_clone().ok()?;
    for parent in parents {
        let next = rustix::fs::openat(
            &dir,
            *parent,
            rustix::fs::OFlags::RDONLY
                | rustix::fs::OFlags::DIRECTORY
                | rustix::fs::OFlags::NOFOLLOW
                | rustix::fs::OFlags::NONBLOCK
                | rustix::fs::OFlags::CLOEXEC,
            rustix::fs::Mode::empty(),
        )
        .ok()?;
        let st = rustix::fs::fstat(&next).ok()?;
        if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_dir() {
            return None;
        }
        dir = next;
    }
    Some((dir, last))
}

fn read_regular_at(
    ws_fd: &OwnedFd,
    rel: &str,
    max_bytes: Option<u64>,
) -> Option<(Vec<u8>, rustix::fs::Stat)> {
    let (dir, name) = open_parent_at(ws_fd, rel)?;
    read_regular_file_at(&dir, Path::new(name), max_bytes)
}

fn same_directory(pinned: &rustix::fs::Stat, current: &rustix::fs::Stat) -> bool {
    rustix::fs::FileType::from_raw_mode(current.st_mode).is_dir()
        && current.st_dev == pinned.st_dev
        && current.st_ino == pinned.st_ino
}

fn same_file(read: &rustix::fs::Stat, current: &rustix::fs::Stat) -> bool {
    (
        read.st_dev,
        read.st_ino,
        read.st_mode,
        read.st_size,
        read.st_mtime,
        read.st_mtime_nsec,
        read.st_ctime,
        read.st_ctime_nsec,
    ) == (
        current.st_dev,
        current.st_ino,
        current.st_mode,
        current.st_size,
        current.st_mtime,
        current.st_mtime_nsec,
        current.st_ctime,
        current.st_ctime_nsec,
    )
}

fn file_matches_at(dir: &OwnedFd, name: &OsStr, expected: &rustix::fs::Stat) -> bool {
    rustix::fs::statat(dir, name, rustix::fs::AtFlags::SYMLINK_NOFOLLOW)
        .is_ok_and(|current| same_file(expected, &current))
}

struct PinnedWorktree {
    ws_fd: OwnedFd,
    ws_stat: rustix::fs::Stat,
    entry_path: PathBuf,
    entry_fd: OwnedFd,
}

struct ValidatedRegistration {
    gitdir: PathBuf,
    back_root: PathBuf,
    entry: rustix::fs::Stat,
    forward: rustix::fs::Stat,
    reverse: rustix::fs::Stat,
}

impl PinnedWorktree {
    fn verify_registration(
        &self,
        f: &Frame,
        ws_fd: &OwnedFd,
    ) -> Result<ValidatedRegistration, (String, u8)> {
        let (gitdir, forward) = forward_gitdir(ws_fd, &f.ws).ok_or_else(|| invalid_ws(f))?;
        let entry_stat = rustix::fs::fstat(&self.entry_fd).map_err(|_| invalid_ws(f))?;
        let linked_stat = rustix::fs::lstat(&gitdir).map_err(|_| invalid_ws(f))?;
        if !same_directory(&entry_stat, &linked_stat) {
            return Err(invalid_ws(f));
        }
        let (back_root, reverse) =
            reverse_worktree(&self.entry_fd, &gitdir).ok_or_else(|| invalid_ws(f))?;
        let back_stat = rustix::fs::lstat(&back_root).map_err(|_| invalid_ws(f))?;
        let registered_stat = rustix::fs::lstat(&self.entry_path).map_err(|_| invalid_ws(f))?;
        if !same_directory(&self.ws_stat, &back_stat)
            || !same_directory(&entry_stat, &registered_stat)
        {
            return Err(invalid_ws(f));
        }
        Ok(ValidatedRegistration {
            gitdir,
            back_root,
            entry: entry_stat,
            forward,
            reverse,
        })
    }

    fn registration_matches(
        &self,
        f: &Frame,
        ws_fd: &OwnedFd,
        reg: &ValidatedRegistration,
    ) -> bool {
        file_matches_at(ws_fd, OsStr::new(".git"), &reg.forward)
            && file_matches_at(&self.entry_fd, OsStr::new("gitdir"), &reg.reverse)
            && rustix::fs::lstat(&self.entry_path)
                .is_ok_and(|current| same_directory(&reg.entry, &current))
            && (reg.gitdir == self.entry_path
                || rustix::fs::lstat(&reg.gitdir)
                    .is_ok_and(|current| same_directory(&reg.entry, &current)))
            && (reg.back_root == f.ws
                || rustix::fs::lstat(&reg.back_root)
                    .is_ok_and(|current| same_directory(&self.ws_stat, &current)))
            && self.worktree_path_matches(f)
    }

    fn worktree_path_matches(&self, f: &Frame) -> bool {
        rustix::fs::lstat(&f.ws).is_ok_and(|stat| same_directory(&self.ws_stat, &stat))
    }

    fn registration_before_gate<'a>(
        &'a self,
        f: &'a Frame,
    ) -> std::io::Result<impl FnOnce() -> std::io::Result<()> + 'a> {
        let ws_fd = self.open_current_worktree(f).map_err(invalid_data)?;
        let registration = self.verify_registration(f, &ws_fd).map_err(invalid_data)?;
        Ok(move || {
            if self.registration_matches(f, &ws_fd, &registration) {
                Ok(())
            } else {
                Err(invalid_data(invalid_ws(f)))
            }
        })
    }

    fn open_current_worktree(&self, f: &Frame) -> Result<OwnedFd, (String, u8)> {
        let ws_fd = open_dir_nofollow(&f.ws).map_err(|_| invalid_ws(f))?;
        let ws_st = rustix::fs::fstat(&ws_fd).map_err(|_| invalid_ws(f))?;
        if !same_directory(&self.ws_stat, &ws_st) {
            return Err(invalid_ws(f));
        }
        Ok(ws_fd)
    }

    fn verify_spec_and_worktree_path(
        &self,
        f: &Frame,
        rel: &str,
        ws_fd: &OwnedFd,
        pinned_parent: &rustix::fs::Stat,
        spec_matches: impl FnOnce() -> bool,
    ) -> std::io::Result<()> {
        let parent = Path::new(rel)
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        if !spec_matches()
            || !rustix::fs::statat(ws_fd, parent, rustix::fs::AtFlags::SYMLINK_NOFOLLOW)
                .is_ok_and(|current| same_directory(pinned_parent, &current))
        {
            return Err(spec_changed(f, rel));
        }
        if !self.worktree_path_matches(f) {
            return Err(invalid_data(invalid_ws(f)));
        }
        Ok(())
    }
}

fn open_pinned_worktree(f: &Frame, records: &[Record]) -> Result<PinnedWorktree, (String, u8)> {
    let allocated = runsel::integration_ws(records)
        .is_some_and(|(name, path, live, _)| live && name == f.ws_name && path == f.ws);
    if !allocated {
        return Err(invalid_ws(f));
    }
    let ws_fd = open_dir_nofollow(&f.ws).map_err(|_| invalid_ws(f))?;
    let ws_st = rustix::fs::fstat(&ws_fd).map_err(|_| invalid_ws(f))?;
    if !rustix::fs::FileType::from_raw_mode(ws_st.st_mode).is_dir() {
        return Err(invalid_ws(f));
    }
    let (gitdir_path, _) = forward_gitdir(&ws_fd, &f.ws).ok_or_else(|| invalid_ws(f))?;
    let entry_fd = open_dir_nofollow(&gitdir_path).map_err(|_| invalid_ws(f))?;
    let entry_st = rustix::fs::fstat(&entry_fd).map_err(|_| invalid_ws(f))?;
    let (back_root, _) = reverse_worktree(&entry_fd, &gitdir_path).ok_or_else(|| invalid_ws(f))?;
    let back_ws_st = rustix::fs::lstat(&back_root).map_err(|_| invalid_ws(f))?;
    if !same_directory(&ws_st, &back_ws_st) {
        return Err(invalid_ws(f));
    }
    let Some(reg) =
        lifecycle::verified_ws_registration(&f.common, &f.leader, &f.run, &f.ws, records)
    else {
        return Err(invalid_ws(f));
    };
    let expected_entry = f.common.join("worktrees").join(&reg.entry);
    let exp_fd = open_dir_nofollow(&expected_entry).map_err(|_| invalid_ws(f))?;
    let exp_st = rustix::fs::fstat(&exp_fd).map_err(|_| invalid_ws(f))?;
    if !same_directory(&entry_st, &exp_st)
        || dev_u64(entry_st.st_dev) != reg.dev
        || !matches!(
            af_boundary::repo::entry_matches(&expected_entry, reg.dev, reg.ino, reg.btime_ns),
            Ok(true)
        )
    {
        return Err(invalid_ws(f));
    }
    let now_ws_fd = open_dir_nofollow(&f.ws).map_err(|_| invalid_ws(f))?;
    let now_ws_st = rustix::fs::fstat(&now_ws_fd).map_err(|_| invalid_ws(f))?;
    if !same_directory(&ws_st, &now_ws_st) {
        return Err(invalid_ws(f));
    }
    Ok(PinnedWorktree {
        ws_fd,
        ws_stat: ws_st,
        entry_path: expected_entry,
        entry_fd,
    })
}

fn confirm(worktree: &str, run: Option<&str>, rev: u64, delta: &str) -> Outcome {
    let f = frame(worktree, run, true)?;
    let lock = crate::scope::lock_run_bounded(&f.dir, &f.run)?;
    confirm_locked(&f, &lock, rev, delta, || {}, || {})
}

fn confirm_locked(
    f: &Frame,
    lock: &crate::store::RunLock,
    rev: u64,
    delta: &str,
    after_validate: impl FnOnce(),
    after_read: impl FnOnce(),
) -> Outcome {
    let (records, principal) = locked_records(f, lock, false)?;
    refuse_on_drift(&f.run, &records)?;
    let latest = latest_rev(&f.run, &records, rev)?;
    let pinned = open_pinned_worktree(f, &records)?;
    after_validate();
    let rel = artifact_path(&records).unwrap_or_default();
    let (bytes, snapshot) = read_regular_at(&pinned.ws_fd, &rel, None).unzip();
    let artifact = parse_artifact_bytes(&rel, bytes);
    let items = artifact.items.map_err(refuse)?;
    let changes = specdelta::delta(&latest, &items);
    let limits = specdelta::validate_confirmation_limits(&latest, &changes);
    if let Err(specdelta::ConfirmationLimit::Items(count)) = limits {
        return Err(refuse(format!(
            "the SPEC has {count} items; at most {} (G-P6)",
            specdelta::ITEMS_MAX
        )));
    }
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
    if let Err(specdelta::ConfirmationLimit::Requirement(i)) = limits {
        return Err(refuse(format!(
            "spec.delta_confirmed.payload.items[{i}].requirement_after ({}) is longer than {} bytes \
             (G-P6); shorten it in {rel}",
            changes[i].spec_id,
            specdelta::REQUIREMENT_MAX_BYTES
        )));
    }
    after_read();
    let payload = json!({
        "rev": rev + 1,
        "supersedes_rev": rev,
        "items": changes,
        "delta_digest": digest,
        "artifact_digest": artifact.digest,
        "authorized_by": principal.authorized_by(),
        "recorded_by": principal::recorded_by_scoped(
            Some(&f.common),
            Some(&f.run),
            f.session.as_deref(),
        ),
    });
    f.validate_worktree(&records)?;
    let rel = rel.as_str();
    let seq = append(f, lock, &records, "spec.delta_confirmed", payload, || {
        crate::seams::fault("spec_confirm.pre_rename")
            .map_err(|(message, _)| std::io::Error::other(message))?;
        let current_ws = pinned.open_current_worktree(f).map_err(invalid_data)?;
        crate::seams::fault("spec_confirm.worktree_opened")
            .map_err(|(message, _)| std::io::Error::other(message))?;
        let registration = pinned
            .verify_registration(f, &current_ws)
            .map_err(invalid_data)?;
        let (parent, name) =
            open_parent_at(&current_ws, rel).ok_or_else(|| spec_changed(f, rel))?;
        let parent_stat = rustix::fs::fstat(&parent).map_err(|_| spec_changed(f, rel))?;
        let snapshot = snapshot.ok_or_else(|| spec_changed(f, rel))?;
        let limit = u64::try_from(snapshot.st_size).map_err(|_| spec_changed(f, rel))?;
        let (bytes, current) = read_regular_file_at(&parent, Path::new(name), Some(limit))
            .ok_or_else(|| spec_changed(f, rel))?;
        if !same_file(&snapshot, &current) || sha256_hex(&bytes) != artifact.digest {
            return Err(spec_changed(f, rel));
        }

        Ok(move || {
            crate::seams::fault("spec_confirm.before_worktree_recheck")
                .map_err(|(message, _)| std::io::Error::other(message))?;
            if !pinned.registration_matches(f, &current_ws, &registration) {
                return Err(invalid_data(invalid_ws(f)));
            }
            pinned.verify_spec_and_worktree_path(f, rel, &current_ws, &parent_stat, || {
                file_matches_at(&parent, name, &current)
            })
        })
    })?;
    Ok((
        line(&json!({"run": f.run, "result": "confirmed", "rev": rev + 1, "appended": [seq]})),
        0,
    ))
}

fn approve(spec_id: &str, worktree: &str, run: Option<&str>, rev: u64) -> Outcome {
    let f = frame(worktree, run, true)?;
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
        "recorded_by": principal::recorded_by_scoped(
            Some(&f.common),
            Some(&f.run),
            f.session.as_deref(),
        ),
    });
    let pinned = open_pinned_worktree(&f, &records)?;
    let seq = append(&f, &lock, &records, "approval.spec_item", payload, || {
        pinned.registration_before_gate(&f)
    })?;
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
        "recorded_by": principal::recorded_by_scoped(
            Some(&f.common),
            Some(&f.run),
            f.session.as_deref(),
        ),
    });
    let seq = append(&f, &lock, &records, "policy.override", payload, || {
        Ok(|| Ok(()))
    })?;
    Ok((
        line(
            &json!({"run": f.run, "result": "recorded", "key": key, "value": n, "appended": [seq]}),
        ),
        0,
    ))
}

fn validate_answer_text_size(len: usize, flag: &str) -> Result<(), (String, u8)> {
    let max = af_core::decisions::ANSWER_TEXT_MAX;
    if !(1..=max).contains(&len) {
        return Err(refuse(format!("{flag} takes 1..={max} bytes")));
    }
    Ok(())
}

fn read_answer_stdin() -> Result<String, (String, u8)> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .lock()
        .take(af_core::decisions::ANSWER_TEXT_MAX as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ("cannot read decision answer from stdin".to_owned(), 1))?;
    validate_answer_text_size(bytes.len(), "--text-stdin")?;
    String::from_utf8(bytes).map_err(|_| refuse("--text-stdin requires valid UTF-8"))
}

/// `af decision answer` (§35 6): the answer to an opened decision, recorded
/// as `approval.user_decision`; a later answer to the same id replaces it.
fn answer(
    id: &str,
    worktree: &str,
    run: Option<&str>,
    option: Option<u64>,
    text: Option<&AnswerText>,
    if_unanswered: bool,
) -> Outcome {
    let stdin_text = match text {
        Some(AnswerText::Stdin) => Some(read_answer_stdin()?),
        _ => None,
    };
    let f = frame(worktree, run, true)?;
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
        && n > opened.options.len() as u64
    {
        return Err(refuse(format!(
            "decision {id} has {} option(s); --option {n} is not one of them",
            opened.options.len()
        )));
    }
    let text = match text {
        Some(AnswerText::Literal(literal)) => {
            validate_answer_text_size(literal.len(), "--text")?;
            Some(literal.as_str())
        }
        Some(AnswerText::Stdin) => {
            if !opened.options.is_empty() {
                return Err(refuse("--text-stdin requires a decision without options"));
            }
            stdin_text.as_deref()
        }
        None => None,
    };
    if if_unanswered
        && af_core::decisions::answers(&records)
            .iter()
            .any(|(did, _, _)| *did == id)
    {
        return Err((
            "action_unavailable: decision already answered".to_owned(),
            2,
        ));
    }
    let payload = json!({
        "decision_id": id,
        "opened_seq": opened_seq,
        "option": option,
        "text": text,
        "authorized_by": principal.authorized_by(),
        "recorded_by": principal::recorded_by_scoped(
            Some(&f.common),
            Some(&f.run),
            f.session.as_deref(),
        ),
    });
    let pinned = open_pinned_worktree(&f, &records)?;
    let seq = append(
        &f,
        &lock,
        &records,
        "approval.user_decision",
        payload,
        || pinned.registration_before_gate(&f),
    )?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_decision_accepts_positional_double_dash_and_id_flag() {
        let run = "0192f3a4-5b6c-7000-8000-000000000001";

        let Some(Recorder::Answer {
            id,
            worktree,
            run: parsed_run,
            option,
            text,
            ..
        }) = parse_decision(&["answer", "d1", "--worktree", "int-r", "--option", "1"])
        else {
            panic!("positional syntax should parse");
        };
        assert_eq!(id, "d1");
        assert_eq!(worktree, "int-r");
        assert_eq!(parsed_run, None);
        assert_eq!(option, Some(1));
        assert!(text.is_none());

        let Some(Recorder::Answer {
            id,
            worktree,
            run: parsed_run,
            option,
            text,
            ..
        }) = parse_decision(&[
            "answer",
            "--worktree",
            "int-r",
            "--run",
            run,
            "--option",
            "2",
            "--",
            "--d1",
        ])
        else {
            panic!("double-dash positional syntax should parse");
        };
        assert_eq!(id, "--d1");
        assert_eq!(worktree, "int-r");
        assert_eq!(parsed_run.as_deref(), Some(run));
        assert_eq!(option, Some(2));
        assert!(text.is_none());

        let Some(Recorder::Answer {
            id,
            worktree,
            run: parsed_run,
            option,
            text,
            ..
        }) = parse_decision(&[
            "answer",
            "--worktree",
            "int-r",
            "--run",
            run,
            "--id",
            "d2",
            "--text",
            "chosen free answer",
        ])
        else {
            panic!("--id syntax with --run should parse");
        };
        assert_eq!(id, "d2");
        assert_eq!(worktree, "int-r");
        assert_eq!(parsed_run.as_deref(), Some(run));
        assert_eq!(option, None);
        assert!(matches!(text, Some(AnswerText::Literal(s)) if s == "chosen free answer"));

        let Some(Recorder::Answer {
            id,
            worktree,
            run: parsed_run,
            option,
            text,
            ..
        }) = parse_decision(&[
            "answer",
            "--worktree",
            "int-r",
            "--id",
            "d2",
            "--text",
            "chosen free answer",
        ])
        else {
            panic!("--id syntax without --run should parse");
        };
        assert_eq!(id, "d2");
        assert_eq!(worktree, "int-r");
        assert_eq!(parsed_run, None);
        assert_eq!(option, None);
        assert!(matches!(text, Some(AnswerText::Literal(s)) if s == "chosen free answer"));

        let Some(Recorder::Answer { id, text, .. }) = parse_decision(&[
            "answer",
            "--worktree",
            "int-r",
            "--run",
            run,
            "--id",
            "--d2",
            "--text",
            "--literal-answer",
        ]) else {
            panic!("dash-prefixed --id and --text values should parse");
        };
        assert_eq!(id, "--d2");
        assert!(matches!(text, Some(AnswerText::Literal(s)) if s == "--literal-answer"));

        let Some(Recorder::Answer { id, text, .. }) = parse_decision(&[
            "answer",
            "--worktree",
            "int-r",
            "--id",
            "-d2",
            "--text",
            "-val",
        ]) else {
            panic!("single-dash --id and --text values should parse");
        };
        assert_eq!(id, "-d2");
        assert!(matches!(text, Some(AnswerText::Literal(s)) if s == "-val"));

        let Some(Recorder::Answer {
            id,
            worktree,
            run: parsed_run,
            option,
            text,
            ..
        }) = parse_decision(&[
            "answer",
            "--worktree",
            "int-r",
            "--run",
            run,
            "--id",
            "d2",
            "--option",
            "1",
            "--text",
            "why",
        ])
        else {
            panic!("combined --option and --text syntax should parse");
        };
        assert_eq!(id, "d2");
        assert_eq!(worktree, "int-r");
        assert_eq!(parsed_run.as_deref(), Some(run));
        assert_eq!(option, Some(1));
        assert!(matches!(text, Some(AnswerText::Literal(s)) if s == "why"));
    }

    #[test]
    fn parse_decision_treats_text_stdin_as_a_standalone_flag() {
        let mut args = vec![
            "answer",
            "--worktree",
            "int-r",
            "--id",
            "d2",
            "--text-stdin",
        ];
        assert!(matches!(
            parse_decision(&args),
            Some(Recorder::Answer {
                option: None,
                text: Some(AnswerText::Stdin),
                ..
            })
        ));
        for extra in [
            &["--text-stdin"][..],
            &["--if-unanswered"],
            &["--text", "literal"],
            &["--option", "1"],
            &["stray"],
        ] {
            args.extend_from_slice(extra);
            assert!(parse_decision(&args).is_none());
            args.truncate(args.len() - extra.len());
        }
    }

    #[test]
    fn parse_decision_treats_if_unanswered_as_a_choice_flag() {
        let prefix = ["answer", "d1", "--worktree", "int-r"];
        let parse = |tail: &[&str]| parse_decision(&[prefix.as_slice(), tail].concat());
        assert!(matches!(
            parse(&["--option", "1", "--if-unanswered"]),
            Some(Recorder::Answer {
                option: Some(1),
                text: None,
                if_unanswered: true,
                ..
            })
        ));
        assert!(matches!(
            parse(&["--text", "--if-unanswered"]),
            Some(Recorder::Answer { text: Some(AnswerText::Literal(text)), if_unanswered: false, .. })
                if text == "--if-unanswered"
        ));
        for tail in [
            &["--if-unanswered"][..],
            &["--if-unanswered", "--text", "literal"],
            &["--if-unanswered", "--option", "1", "--text", "literal"],
            &["--if-unanswered", "--option", "1", "--if-unanswered"],
        ] {
            assert!(parse(tail).is_none());
        }
    }

    #[test]
    fn parse_decision_rejects_ambiguous_or_incomplete_inputs() {
        let run = "0192f3a4-5b6c-7000-8000-000000000001";
        assert!(
            parse_decision(&[
                "answer",
                "d1",
                "--worktree",
                "int-r",
                "--id",
                "d2",
                "--text",
                "x",
            ])
            .is_none()
        );
        assert!(parse_decision(&["answer", "--worktree", "int-r", "--text", "x"]).is_none());
        assert!(
            parse_decision(&[
                "answer",
                "--worktree",
                "int-r",
                "--run",
                run,
                "--id",
                "d2",
                "--text",
            ])
            .is_none()
        );
        assert!(
            parse_decision(&[
                "answer",
                "--worktree",
                "int-r",
                "--id",
                "d1",
                "--id",
                "d2",
                "--text",
                "x",
            ])
            .is_none()
        );
        assert!(
            parse_decision(&[
                "answer",
                "--worktree",
                "int-r",
                "--id",
                "d2",
                "--text",
                "x",
                "--",
            ])
            .is_none()
        );
        assert!(
            parse_decision(&[
                "answer",
                "--worktree",
                "int-r",
                "--run",
                "not-a-uuid",
                "--id",
                "d2",
                "--text",
                "x",
            ])
            .is_none()
        );
    }

    struct ConfirmHarness {
        tmp: PathBuf,
        leader: PathBuf,
        common: PathBuf,
        run_id: String,
        ws_name: String,
        ws_path: PathBuf,
        base_oid: String,
        delta: String,
        new_spec: String,
        alt_spec: String,
    }

    impl ConfirmHarness {
        fn new(slug: &str) -> Self {
            Self::with_worktree_identity(slug, true)
        }

        fn with_worktree_identity(slug: &str, durable: bool) -> Self {
            let tmp = std::env::temp_dir()
                .join(format!("af-recorder-toctou-{}-{slug}", std::process::id()));
            let _ = std::fs::remove_dir_all(&tmp);
            let leader = tmp.join("leader");
            std::fs::create_dir_all(&leader).unwrap();

            let git = |dir: &Path, args: &[&str]| -> std::process::Output {
                let out = std::process::Command::new("git")
                    .args(["-c", "user.name=t", "-c", "user.email=t@e"])
                    .args(args)
                    .current_dir(dir)
                    .env("GIT_CONFIG_NOSYSTEM", "1")
                    .env("GIT_CONFIG_GLOBAL", "/dev/null")
                    .env_remove("GIT_DIR")
                    .env_remove("GIT_WORK_TREE")
                    .output()
                    .unwrap();
                assert!(
                    out.status.success(),
                    "git {:?} failed: {}",
                    args,
                    String::from_utf8_lossy(&out.stderr)
                );
                out
            };

            git(&leader, &["init", "-b", "main"]);
            std::fs::write(leader.join("README.md"), "init\n").unwrap();
            git(&leader, &["add", "README.md"]);
            git(&leader, &["commit", "-m", "init"]);

            let common = af_git::common_dir(&leader).unwrap();
            let base_out = git(&leader, &["rev-parse", "HEAD"]);
            let base_oid = String::from_utf8_lossy(&base_out.stdout).trim().to_owned();
            let run_id = "0192f3a4-5b6c-7000-8000-000000000101".to_owned();
            let ws_name = format!("int-{run_id}");
            let ws_path = tmp.join(&ws_name);
            let ws_str = ws_path.to_string_lossy().into_owned();
            git(
                &leader,
                &[
                    "worktree",
                    "add",
                    "-b",
                    &ws_name,
                    "--no-track",
                    &ws_str,
                    &base_oid,
                ],
            );

            let reg = af_boundary::repo::registration(&common, &ws_path).unwrap();
            let initial_spec = "- S1: baseline requirement (verify: manual)\n";
            let new_spec =
                "- S1: baseline requirement (verify: manual)\n- S2: added check (verify: manual)\n"
                    .to_owned();
            let alt_spec = format!("{new_spec}\n");
            std::fs::create_dir_all(ws_path.join(".agent-flow")).unwrap();
            std::fs::write(ws_path.join(".agent-flow/spec.md"), &new_spec).unwrap();

            let base_items: Vec<SpecItem> = start::parse_spec(initial_spec)
                .unwrap()
                .into_iter()
                .map(|v| serde_json::from_value::<SpecItem>(v).unwrap())
                .collect();
            let new_items: Vec<SpecItem> = start::parse_spec(&new_spec)
                .unwrap()
                .into_iter()
                .map(|v| serde_json::from_value::<SpecItem>(v).unwrap())
                .collect();
            let changes = specdelta::delta(&base_items, &new_items);
            let delta = specdelta::delta_digest(&changes).unwrap();

            let rec = |kind: &str, payload: Value| -> Map<String, Value> {
                json!({
                    "ts": "2025-01-01T00:00:00Z",
                    "type": kind,
                    "run": run_id,
                    "schema": 1,
                    "actor": {"kind": "controller"},
                    "payload": payload,
                })
                .as_object()
                .unwrap()
                .clone()
            };

            let created = rec(
                "run.created",
                json!({
                    "kit_version": crate::VERSION,
                    "render_format": "1",
                    "pricing_digest": "d",
                    "prompt_protocol_digest": "d",
                    "providers": [],
                    "host_compat": {"host": "claude", "registered": true, "roles": []},
                    "enforcement": "none",
                    "integration_base_oid": base_oid,
                    "cost": {"coverage": "controller_spawned_only"},
                    "security_digest": "S",
                    "principal": "harness",
                }),
            );
            let limits = rec(
                "policy.pinned",
                json!({
                    "max_attempts": 3,
                    "max_plan_revs": 2,
                    "review_rounds_max": 3,
                    "max_plan_submissions": 5,
                    "max_revisions": 3,
                    "max_revision_acks": 2,
                    "max_node_invocations": null,
                    "provider_retry": {"max": 3, "backoff_s": [1]},
                    "verify": {"rerun_on_fail": 1},
                    "changed_paths_max": 10,
                }),
            );
            let digest = af_core::graph::expand(&af_core::graph::core_stage1()).digest();
            let bundle = rec(
                "bundle.pinned",
                json!({
                    "graph": {
                        "id": "core-stage1",
                        "version": 1,
                        "digest_source": "d",
                        "digest_expanded": digest,
                        "treatment_digest": "d",
                        "subgraphs": {},
                        "node_types": {},
                        "prompts": {
                            crate::judge_rules::RESERVED_KEY:
                                af_evidence::judge::judge_rules_ledger_digest(),
                        },
                        "loader_format": "1",
                        "source": null,
                        "eval_status": "candidate",
                        "selected_by": "explicit",
                    },
                    "team": null,
                    "skills": {},
                    "skills_placements": {},
                    "profile": {
                        "stacks": [],
                        "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                        "detect_rules_digest": "d",
                        "stacks_declaration_digest": "d",
                        "effective_digest": "d",
                    },
                }),
            );
            let observed = rec(
                "leader.observed",
                json!({
                    "observation_seq": 1,
                    "head": {"old": base_oid, "new": base_oid, "branch": "refs/heads/main"},
                    "status_paths": [],
                    "security_digest": "S",
                    "report_digest": "R1",
                }),
            );
            let mut identity = json!({
                "entry": reg.entry,
                "dev": reg.dev,
                "ino": reg.ino,
            });
            if let Some(btime) = reg.btime_ns {
                identity["btime_ns"] = json!(btime);
            }
            let mut allocation = json!({
                "ws": ws_name,
                "kind": "integration",
                "path": ws_str,
                "branch": format!("refs/heads/{ws_name}"),
                "base_oid": base_oid,
                "host_registrations": null,
            });
            if durable {
                allocation["identity"] = identity;
            }
            let ws_alloc = rec("ws.allocated", allocation);
            let baselined = rec(
                "spec.baselined",
                json!({
                    "rev": 1,
                    "cause": "initial",
                    "artifact_path": ".agent-flow/spec.md",
                    "artifact_digest": sha256_hex(initial_spec.as_bytes()),
                    "items": base_items,
                }),
            );

            let mut bytes = af_core::ledger::seal_genesis(&run_id, created).unwrap();
            for item in [limits, bundle, observed, ws_alloc, baselined] {
                let line = af_core::ledger::seal_next(&bytes, &run_id, item).unwrap();
                bytes.extend_from_slice(&line);
            }
            let run_dir = common.join("agent-flow/runs").join(&run_id);
            std::fs::create_dir_all(&run_dir).unwrap();
            std::fs::write(run_dir.join("ledger.jsonl"), &bytes).unwrap();

            Self {
                tmp,
                leader,
                common,
                run_id,
                ws_name,
                ws_path,
                base_oid,
                delta,
                new_spec,
                alt_spec,
            }
        }

        fn git(&self, args: &[&str]) {
            let out = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@e"])
                .args(args)
                .current_dir(&self.leader)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        }

        fn frame(&self) -> Frame {
            let dir = RunDir::open(&self.common, &self.run_id).unwrap();
            Frame {
                common: self.common.clone(),
                leader: self.leader.clone(),
                run: self.run_id.clone(),
                dir,
                ws: self.ws_path.clone(),
                ws_name: self.ws_name.clone(),
                session: None,
            }
        }

        fn ledger_bytes(&self) -> Vec<u8> {
            std::fs::read(
                self.common
                    .join("agent-flow/runs")
                    .join(&self.run_id)
                    .join("ledger.jsonl"),
            )
            .unwrap()
        }
    }

    impl Drop for ConfirmHarness {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.tmp);
        }
    }

    #[test]
    fn legacy_workspace_requires_claim_for_board_and_recorder() {
        let h = ConfirmHarness::with_worktree_identity("legacy-claim", false);
        let f = h.frame();
        let bytes = h.ledger_bytes();
        let read = lifecycle::read_records(&f.dir).unwrap();
        assert!(read.error.is_none());
        let records = &read.ledger.records;
        let (_, _, _, seq) = runsel::integration_ws(records).unwrap();
        let select = crate::lifecycle::Select {
            run: Some(h.run_id.clone()),
            ..Default::default()
        };
        let row = || {
            let board = crate::board::build_board_for_repo(&h.leader, &h.common, &select).unwrap();
            let row = &board["runs"][0];
            assert_eq!(row["run"], json!(h.run_id));
            assert_eq!(row["desired"], "live");
            row.clone()
        };

        let unverified = row();
        assert!(unverified["worktree"].is_null());
        assert_eq!(unverified["actions"], json!([]));
        assert!(unverified["next_command"].is_null());
        assert_eq!(f.validate_worktree(records).unwrap_err().1, 2);

        let reg = af_boundary::repo::registration(&h.common, &h.ws_path).unwrap();
        let claim = crate::claim::body(&h.run_id, &h.ws_name, &h.ws_path, &reg, seq);
        crate::claim::publish(&h.leader, &h.run_id, &claim).unwrap();
        let verified = row();
        assert_eq!(verified["worktree"], json!(h.ws_path));
        let action = verified["actions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|action| action["op"] == "spec_approve")
            .unwrap();
        assert_eq!(
            action["argv"],
            json!([
                "spec",
                "approve",
                "--worktree",
                h.ws_path,
                "--run",
                h.run_id,
                "--spec-rev",
                "1",
                "--",
                "S1"
            ])
        );
        assert!(verified["next_command"].is_array());
        f.validate_worktree(records).unwrap();
        assert_eq!(h.ledger_bytes(), bytes);
    }

    #[test]
    fn approval_token_is_only_computed_for_a_due_observation() {
        let h = ConfirmHarness::new("no-approval-due");
        let f = h.frame();
        let mut records = lifecycle::read_records(&f.dir).unwrap().ledger.records;
        let mut report = records
            .iter()
            .find(|r| matches!(r.payload, Payload::LeaderObserved(_)))
            .unwrap()
            .clone();
        let lock = f.dir.lock_timeout(std::time::Duration::ZERO).unwrap();
        let fixture_secret = b"fixture bytes";
        f.dir
            .write_sidecar(&lock, "secret", fixture_secret)
            .unwrap();
        assert!(lifecycle::token_of(&f.dir, &h.run_id, &records).is_none());
        assert_eq!(
            f.dir
                .read_sidecar_bounded("secret", fixture_secret.len() as u64)
                .as_deref(),
            Some(fixture_secret.as_slice())
        );
        assert!(
            f.dir
                .read_sidecar_bounded("secret", fixture_secret.len() as u64 - 1)
                .is_none()
        );

        let Payload::LeaderObserved(observation) = &mut report.payload else {
            unreachable!();
        };
        report.seq = records.last().unwrap().seq + 1;
        observation.observation_seq += 1;
        observation.report_digest = "R2".to_owned();
        records.push(report);
        assert_eq!(
            lifecycle::token_of(&f.dir, &h.run_id, &records),
            Some(af_core::token::approval_token(
                fixture_secret,
                &h.run_id,
                "R2"
            ))
        );
    }

    #[test]
    fn descriptor_reads_require_bounded_regular_files() {
        let h = ConfirmHarness::new("safe-read");
        let dir = open_dir_nofollow(&h.tmp).unwrap();
        std::fs::write(h.tmp.join("file"), b"test").unwrap();
        std::fs::create_dir(h.tmp.join("directory")).unwrap();
        std::os::unix::fs::symlink("file", h.tmp.join("symlink")).unwrap();
        assert!(
            std::process::Command::new("mkfifo")
                .arg(h.tmp.join("fifo"))
                .status()
                .unwrap()
                .success()
        );
        let _socket = std::os::unix::net::UnixListener::bind(h.tmp.join("socket")).unwrap();
        for path in ["directory", "symlink", "fifo", "socket"] {
            assert!(read_regular_at(&dir, path, Some(8)).is_none(), "{path}");
            assert!(
                read_git_pointer_at(&dir, Path::new(path)).is_none(),
                "{path}"
            );
        }
        assert_eq!(read_regular_at(&dir, "file", Some(4)).unwrap().0, b"test");
        assert!(read_regular_at(&dir, "file", Some(3)).is_none());
        assert_eq!(
            read_git_pointer_at(&dir, Path::new("file")).unwrap().0,
            "test"
        );
        std::fs::write(h.tmp.join("file"), vec![b'x'; 4097]).unwrap();
        assert!(read_git_pointer_at(&dir, Path::new("file")).is_none());
    }

    #[test]
    fn confirm_locked_succeeds_without_race_and_records_pinned_digest() {
        let h = ConfirmHarness::new("ok");
        let f = h.frame();
        let spec = format!("{}\n# {}\n", h.new_spec, "x".repeat(128 * 1024));
        std::fs::write(f.ws.join(".agent-flow/spec.md"), &spec).unwrap();
        let lock = crate::scope::lock_run_bounded(&f.dir, &f.run).unwrap();
        let out = confirm_locked(&f, &lock, 1, &h.delta, || {}, || {}).unwrap();
        assert_eq!(out.1, 0);
        let parsed: Value = serde_json::from_str(out.0.trim()).unwrap();
        assert_eq!(parsed["result"], json!("confirmed"));
        let read = lifecycle::read_records(&f.dir).unwrap();
        let confirmed = read
            .ledger
            .records
            .iter()
            .find_map(|r| match &r.payload {
                Payload::SpecDeltaConfirmed(d) => Some(d),
                _ => None,
            })
            .unwrap();
        assert_eq!(confirmed.artifact_digest, sha256_hex(spec.as_bytes()));
    }

    #[test]
    fn final_spec_check_precedes_live_worktree_identity_check() {
        let h = ConfirmHarness::new("final-worktree-path");
        let f = h.frame();
        let read = lifecycle::read_records(&f.dir).unwrap();
        let records = &read.ledger.records;
        let pinned = open_pinned_worktree(&f, records).unwrap();
        let current_ws = pinned.open_current_worktree(&f).unwrap();
        let rel = artifact_path(records).unwrap();
        let (_, current) = read_regular_at(&current_ws, &rel, None).unwrap();
        let (parent, name) = open_parent_at(&current_ws, &rel).unwrap();
        let parent_stat = rustix::fs::fstat(&parent).unwrap();
        let err = pinned
            .verify_spec_and_worktree_path(&f, &rel, &current_ws, &parent_stat, || {
                assert!(file_matches_at(&parent, name, &current));
                std::fs::rename(&f.ws, h.tmp.join("moved-ws")).unwrap();
                std::fs::create_dir(&f.ws).unwrap();
                true
            })
            .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(err.to_string(), invalid_ws(&f).0);
    }

    #[test]
    fn final_spec_parent_path_check_rejects_swap_while_open_fd_still_matches() {
        let h = ConfirmHarness::new("final-spec-parent");
        let f = h.frame();
        let read = lifecycle::read_records(&f.dir).unwrap();
        let records = &read.ledger.records;
        let pinned = open_pinned_worktree(&f, records).unwrap();
        let current_ws = pinned.open_current_worktree(&f).unwrap();
        let rel = artifact_path(records).unwrap();
        let (parent, name) = open_parent_at(&current_ws, &rel).unwrap();
        let parent_stat = rustix::fs::fstat(&parent).unwrap();
        let (_, current) = read_regular_file_at(&parent, Path::new(name), None).unwrap();
        let err = pinned
            .verify_spec_and_worktree_path(&f, &rel, &current_ws, &parent_stat, || {
                let live_parent = f.ws.join(".agent-flow");
                std::fs::rename(&live_parent, f.ws.join("old-spec-parent")).unwrap();
                std::fs::create_dir(&live_parent).unwrap();
                std::fs::write(f.ws.join(&rel), &h.alt_spec).unwrap();
                assert!(pinned.open_current_worktree(&f).is_ok());
                assert!(file_matches_at(&parent, name, &current));
                true
            })
            .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(err.to_string(), spec_changed(&f, &rel).to_string());
    }

    #[test]
    fn confirm_locked_refuses_worktree_replacement_race_with_zero_records() {
        let h = ConfirmHarness::new("replace-ws");
        let before = h.ledger_bytes();
        let f = h.frame();
        let lock = crate::scope::lock_run_bounded(&f.dir, &f.run).unwrap();
        let err = confirm_locked(
            &f,
            &lock,
            1,
            &h.delta,
            || {
                let moved = h.tmp.join("moved-ws");
                h.git(&[
                    "worktree",
                    "move",
                    h.ws_path.to_str().unwrap(),
                    moved.to_str().unwrap(),
                ]);
                h.git(&[
                    "worktree",
                    "add",
                    "--detach",
                    h.ws_path.to_str().unwrap(),
                    &h.base_oid,
                ]);
                std::fs::create_dir_all(h.ws_path.join(".agent-flow")).unwrap();
                std::fs::write(h.ws_path.join(".agent-flow/spec.md"), &h.alt_spec).unwrap();
            },
            || {},
        )
        .unwrap_err();
        assert_eq!(err.1, 2);
        assert!(
            err.0.contains("no valid integration workspace"),
            "{}",
            err.0
        );
        assert_eq!(h.ledger_bytes(), before);
    }

    #[test]
    fn confirm_locked_refuses_artifact_swap_after_read_with_zero_records() {
        let h = ConfirmHarness::new("swap-artifact");
        let before = h.ledger_bytes();
        let f = h.frame();
        let lock = crate::scope::lock_run_bounded(&f.dir, &f.run).unwrap();
        let err = confirm_locked(
            &f,
            &lock,
            1,
            &h.delta,
            || {},
            || {
                std::fs::write(h.ws_path.join(".agent-flow/spec.md"), &h.alt_spec).unwrap();
            },
        )
        .unwrap_err();
        assert_eq!(err.1, 2);
        assert!(err.0.contains("changed during spec confirm"), "{}", err.0);
        assert_eq!(h.ledger_bytes(), before);
    }

    #[test]
    fn confirm_locked_refuses_symlinked_artifact_with_zero_records() {
        let h = ConfirmHarness::new("symlink-artifact");
        let external = h.tmp.join("external-spec.md");
        std::fs::write(&external, &h.new_spec).unwrap();
        let spec = h.ws_path.join(".agent-flow/spec.md");
        std::fs::remove_file(&spec).unwrap();
        std::os::unix::fs::symlink(&external, &spec).unwrap();
        let before = h.ledger_bytes();
        let f = h.frame();
        let lock = crate::scope::lock_run_bounded(&f.dir, &f.run).unwrap();
        let err = confirm_locked(&f, &lock, 1, &h.delta, || {}, || {}).unwrap_err();
        assert_eq!(err.1, 2);
        assert!(err.0.contains("not a readable regular file"), "{}", err.0);
        assert_eq!(h.ledger_bytes(), before);
    }
}
