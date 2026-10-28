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
//! current state when that attempt has none yet.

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
    match reconstruct(&dir, &run, &records, &opts.task)? {
        Some(bytes) => Ok((bytes, 0)),
        None => Ok((String::new(), 0)),
    }
}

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
/// current state when that attempt has none yet.
pub fn reconstruct(
    dir: &crate::store::RunDir,
    run: &str,
    records: &[Record],
    task: &str,
) -> Result<Option<String>, (String, u8)> {
    let attempt = latest_attempt(records, task).map(|a| a.attempt);
    let emitted = records.iter().rev().find_map(|r| match &r.payload {
        Payload::RenderEmitted(e) if e.attempt == attempt => Some((r.seq, e.render_digest.clone())),
        _ => None,
    });
    let prefix: Vec<Record> = match &emitted {
        Some((seq, _)) => records.iter().filter(|r| r.seq < *seq).cloned().collect(),
        None => records.to_vec(),
    };
    let state = fold(&prefix);
    let Some(render) = interp::render_now(dir, run, &state) else {
        return Ok(None);
    };
    if let Some((_, digest)) = &emitted
        && *digest != render.digest()
    {
        return Err((
            format!(
                "the render of run {run} no longer reproduces its recorded digest (bundle copy changed?)"
            ),
            1,
        ));
    }
    Ok(Some(render.bytes()))
}
