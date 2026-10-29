//! `af render --task <id> [--run <id> | --worktree int-<run>]` (design §6
//! `render`, §8.3: the reconstruction path of a render).
//!
//! The attempt token is read from `AF_ATTEMPT_TOKEN` (`HMAC(run secret,
//! task, attempt, nonce)` of the task's latest attempt, §4.2; the bound
//! session receives it from the bind hook, §32.14). Without a valid token
//! the output is empty and the exit code 0 — a reviewer's or another
//! session's context never receives the author's render (#232). While the
//! run is blocked by `render_overflow` the command is refused (rc 2).
//! With one it prints the bytes of the latest `render.emitted` of that
//! attempt, recomputed from the ledger prefix before that record and the
//! bundle copy (byte-identical to the render file), or the render of the
//! current state when that attempt has none yet. When the recomputation no
//! longer gives the recorded digest (a review copy gone, §34 r1 5) the
//! stored render file is printed if its sha256 is that digest; otherwise
//! one stderr line names the failure (rc 0: not a block).

use af_core::ledger::Record;
use af_core::next::fold;
use af_core::record::Payload;

use crate::lifecycle::{self, Select};
use crate::{VERSION, interp, runsel};

type Outcome = Result<(String, u8), (String, u8)>;

pub struct RenderOpts {
    pub select: Select,
    pub task: String,
}

pub fn parse(args: &[&str]) -> Option<RenderOpts> {
    let mut select = Select::default();
    let mut task = None;
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "--task" if task.is_none() => {
                task = Some((*args.get(i + 1)?).to_owned());
                i += 1;
            }
            "--run" if select.run.is_none() => {
                let id = args.get(i + 1)?;
                if !runsel::is_uuidv7(id) {
                    return None;
                }
                select.run = Some((*id).to_owned());
                i += 1;
            }
            "--worktree" if select.worktree.is_none() => {
                select.worktree = Some((*args.get(i + 1)?).to_owned());
                i += 1;
            }
            _ => return None,
        }
        i += 1;
    }
    Some(RenderOpts {
        select,
        task: task?,
    })
}

fn latest_attempt<'a>(
    records: &'a [Record],
    task: &str,
) -> Option<&'a af_core::record::AttemptReserved> {
    records.iter().rev().find_map(|r| match &r.payload {
        Payload::AttemptReserved(a) if a.task == task => Some(a),
        _ => None,
    })
}

pub fn run(opts: &RenderOpts) -> Outcome {
    let w = lifecycle::here()?;
    let views = runsel::all(&w.leader, &w.common);
    let run = lifecycle::resolve(&w, &views, &opts.select, true)?.expect("required");
    lifecycle::refuse_foreign(&w, &views, &run)?;
    let dir = lifecycle::open_run(&w.common, &run)?;
    let read = lifecycle::read_records(&dir)?;
    let records = read.ledger.records;
    if let Some(pinned) = lifecycle::pinned_kit(&records)
        && pinned != VERSION
    {
        return Err((
            format!(
                "run {run} was started by kit {pinned}; this kit is {VERSION} (render bytes belong to the run's kit)"
            ),
            2,
        ));
    }
    let presented = std::env::var("AF_ATTEMPT_TOKEN").unwrap_or_default();
    if !token_valid(&dir, &records, &opts.task, presented.trim()) {
        return Ok((String::new(), 0));
    }
    // Blocked means blocked on the reconstruction path too (§8.3·§14.2:
    // never truncated, never delivered over the budget; v2.10.14).
    if let af_core::Decision::Blocked(af_core::Blocked::RenderOverflow { .. }) =
        fold(&records).decide()
    {
        return Err((
            format!(
                "run {run} is blocked by render_overflow: the render is not delivered (`af status`; recovery: `af policy override render.max_tokens`)"
            ),
            2,
        ));
    }
    let root = w.common.join("agent-flow").join("runs").join(&run);
    match reconstruct(&dir, &run, &records, &opts.task, &root) {
        Ok(Some(bytes)) => Ok((bytes, 0)),
        Ok(None) => Ok((String::new(), 0)),
        Err(Unreproducible) => {
            eprintln!("{UNREPRODUCIBLE}");
            Ok((String::new(), 0))
        }
    }
}

/// The line for a recorded render that neither the recomputation nor the
/// stored file reproduces (§34 r1 5).
pub const UNREPRODUCIBLE: &str =
    "render unavailable: reconstructed bytes differ (review copy changed?)";

/// The recorded render digest is reproduced by neither the recomputation
/// nor the stored render file.
#[derive(Debug)]
pub struct Unreproducible;

/// Whether `presented` is the attempt token of the task's latest attempt.
pub fn token_valid(
    dir: &crate::store::RunDir,
    records: &[Record],
    task: &str,
    presented: &str,
) -> bool {
    latest_attempt(records, task).is_some_and(|a| {
        lifecycle::secret(dir).is_some_and(|secret| {
            af_core::token::token_matches(&secret, &a.task, a.attempt, &a.nonce, presented)
        })
    })
}

/// The bytes of the latest `render.emitted` of the task's latest attempt,
/// recomputed from the ledger prefix before it, the bundle copy and the
/// controller's snapshots only (§8.3 v2.10.14), or the render of the
/// current state when that attempt has none yet. A recomputation that no
/// longer gives the recorded digest falls back to the stored render file
/// when its sha256 is that digest (§34 r1 5: the bytes already recorded);
/// otherwise [`Unreproducible`]. `root` is the run directory.
pub fn reconstruct(
    dir: &crate::store::RunDir,
    run: &str,
    records: &[Record],
    task: &str,
    root: &std::path::Path,
) -> Result<Option<String>, Unreproducible> {
    let attempt = latest_attempt(records, task).map(|a| a.attempt);
    let emitted = records.iter().rev().find_map(|r| match &r.payload {
        Payload::RenderEmitted(e) if e.attempt == attempt => Some((r.seq, e.clone())),
        _ => None,
    });
    let prefix: Vec<Record> = match &emitted {
        Some((seq, _)) => records.iter().filter(|r| r.seq < *seq).cloned().collect(),
        None => records.to_vec(),
    };
    let state = fold(&prefix);
    // Nothing renders at all (no active node, a bundle copy missing or
    // changed — §33.3): nothing is handed over, never the stored bytes.
    let Some(render) = interp::render_now(dir, run, &state, root) else {
        return Ok(None);
    };
    let Some((_, e)) = &emitted else {
        return Ok(Some(render.bytes()));
    };
    if render.digest() == e.render_digest {
        return Ok(Some(render.bytes()));
    }
    // The stored file of that record (`runs/<run>/render/<name>`).
    e.render_ref
        .path
        .strip_prefix(&format!("runs/{run}/render/"))
        .filter(|name| !name.contains('/'))
        .and_then(|name| dir.read_in("render", name).ok().flatten())
        .filter(|bytes| af_core::ledger::sha256_hex(bytes) == e.render_digest)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .map(Some)
        .ok_or(Unreproducible)
}
