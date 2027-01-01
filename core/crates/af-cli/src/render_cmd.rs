//! `af render --task <id> [--run <id> | --worktree int-<run>]` (design §6
//! `render`, §8.3: the reconstruction path of a render).
//!
//! The attempt token is read from `AF_ATTEMPT_TOKEN` (`HMAC(run secret,
//! task, attempt, nonce)` of the task's latest attempt, §4.2; the bound
//! session receives it from the bind hook, §32.14). Without a valid token
//! the output is empty and the exit code 0 — a reviewer's or another
//! session's context never receives the author's render (#232); one stderr
//! line names what brings the render to the bound session (§33.7). While the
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
    pub mcp: bool,
}

pub fn parse(args: &[&str]) -> Option<RenderOpts> {
    let mut select = Select::default();
    let mut task = None;
    let mut mcp = false;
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
            "--mcp" if !mcp => {
                mcp = true;
            }
            _ => return None,
        }
        i += 1;
    }
    Some(RenderOpts {
        select,
        task: task?,
        mcp,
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

fn render_overflow_err(run: &str) -> (String, u8) {
    (
        format!(
            "run {run} is blocked by render_overflow: the render is not delivered (`af status`; recovery: `af policy override render.max_tokens`)"
        ),
        2,
    )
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
    if let Err(reason) = crate::judge_rules::judge_rules_compat(&records) {
        return Err((
            format!(
                "run {run}: incompatible judge_rules ({reason}) (render bytes belong to the run's judge_rules)"
            ),
            2,
        ));
    }
    let presented = std::env::var("AF_ATTEMPT_TOKEN").unwrap_or_default();
    if !token_valid(&dir, &records, &opts.task, presented.trim()) {
        eprintln!("{}", withheld("render", &run, &records));
        return Ok((String::new(), 0));
    }
    let full_state = fold(&records);
    // Blocked means blocked on the reconstruction path too (§8.3·§14.2:
    // never truncated, never delivered over the budget; v2.10.14).
    if let af_core::Decision::Blocked(af_core::Blocked::RenderOverflow { .. }) = full_state.decide()
    {
        return Err(render_overflow_err(&run));
    }
    let root = w.common.join("agent-flow").join("runs").join(&run);
    let use_mcp = opts.mcp && !interp::b_off_enabled();
    match reconstruct_with_mode(&dir, &run, &records, &opts.task, &root, opts.mcp) {
        Ok(Some(bytes)) => {
            if use_mcp
                && let Some(max) = full_state
                    .policy()
                    .and_then(|p| full_state.effective("render.max_tokens", &p.limits))
                && af_core::render::est_tokens(bytes.len()) > max
            {
                return Err(render_overflow_err(&run));
            }
            Ok((bytes, 0))
        }
        Ok(None) => Ok((String::new(), 0)),
        Err(Unreproducible) => {
            eprintln!("{UNREPRODUCIBLE}");
            Ok((String::new(), 0))
        }
    }
}

/// The stderr line of a call without the current attempt token (§33.7,
/// 2026-11-12): nothing of the render, only who receives it and the command
/// that brings it — never a command that is refused without the token.
fn withheld(what: &str, run: &str, records: &[Record]) -> String {
    let ws = runsel::integration_ws(records).map_or_else(|| format!("int-{run}"), |w| w.0);
    format!(
        "{what} withheld: a current attempt token is required — the agent-flow hook hands the render and its \
         AF_ATTEMPT_TOKEN to the session bound to run {run} after its first tool call once the render is \
         recorded, and again after each `af continue --worktree {ws}`"
    )
}

/// The line for a recorded render that neither the recomputation nor the
/// stored file reproduces (§34 r1 5).
pub const UNREPRODUCIBLE: &str =
    "render unavailable: reconstructed bytes differ (review copy changed?)";

/// The line for a render whose bytes are reproduced but whose run-directory
/// copy is not the recorded bytes: the hook holds no run lock to rewrite it.
pub const COPY_NOT_RECORDED: &str = "render unavailable: the run-directory copy is not the recorded bytes — run `af continue` to restore it";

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
    reconstruct_with_mode(dir, run, records, task, root, false)
}

pub fn reconstruct_with_mode(
    dir: &crate::store::RunDir,
    run: &str,
    records: &[Record],
    task: &str,
    root: &std::path::Path,
    mcp_capable: bool,
) -> Result<Option<String>, Unreproducible> {
    let use_mcp = mcp_capable && !interp::b_off_enabled();
    let attempt = latest_attempt(records, task).map(|a| a.attempt);
    // That attempt's render — of that task too: in a graph with a fan_out
    // another task's attempt can carry the same number (unit brief O9).
    let emitted = records.iter().rev().find_map(|r| match &r.payload {
        Payload::RenderEmitted(e)
            if e.attempt == attempt && r.task.as_deref().is_none_or(|t| t == task) =>
        {
            Some((r.seq, e.clone()))
        }
        _ => None,
    });
    let prefix: Vec<Record> = match &emitted {
        Some((seq, _)) => records.iter().filter(|r| r.seq < *seq).cloned().collect(),
        None => records.to_vec(),
    };
    let state = fold(&prefix);
    if use_mcp {
        if let Some((_, e)) = &emitted {
            let Some(baseline) = interp::render_now_with_mode(dir, run, &state, root, false) else {
                return Err(Unreproducible);
            };
            if baseline.digest() != e.render_digest {
                return Err(Unreproducible);
            }
        }
        let Some(render) = interp::render_now_with_mode(dir, run, &state, root, true) else {
            return Ok(None);
        };
        return Ok(Some(render.bytes()));
    }
    let Some(render) = interp::render_now_with_mode(dir, run, &state, root, false) else {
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

// --- `af review show` (§35 13) -------------------------------------------------------------

pub struct ShowOpts {
    pub select: Select,
    pub seq: Option<u64>,
}

/// `review show [--seq <n>] [--run <id> | --worktree int-<run>]`.
pub fn parse_show(args: &[&str]) -> Option<ShowOpts> {
    let mut select = Select::default();
    let mut seq = None;
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "--seq" if seq.is_none() => {
                seq = Some(args.get(i + 1)?.parse::<u64>().ok().filter(|n| *n >= 1)?);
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
    Some(ShowOpts { select, seq })
}

/// Print the full text of the reviews the render names (or `--seq`): only
/// with the session's attempt token (#232) — without it nothing on stdout
/// (rc 0) and the [`withheld`] line on stderr.
pub fn show(opts: &ShowOpts) -> Outcome {
    let w = lifecycle::here()?;
    let views = runsel::all(&w.leader, &w.common);
    let run = lifecycle::resolve(&w, &views, &opts.select, true)?.expect("required");
    lifecycle::refuse_foreign(&w, &views, &run)?;
    let dir = lifecycle::open_run(&w.common, &run)?;
    let read = lifecycle::read_records(&dir)?;
    let records = read.ledger.records;
    let presented = std::env::var("AF_ATTEMPT_TOKEN").unwrap_or_default();
    let task = records.iter().rev().find_map(|r| match &r.payload {
        Payload::AttemptReserved(a) => Some(a.task.clone()),
        _ => None,
    });
    if !task.is_some_and(|t| token_valid(&dir, &records, &t, presented.trim())) {
        eprintln!("{}", withheld("review text", &run, &records));
        return Ok((String::new(), 0));
    }
    let seqs: Vec<u64> = match opts.seq {
        Some(n) => vec![n],
        None => af_core::render::rework_sources(&fold(&records))
            .map(|src| src.reviews.iter().map(|r| r.0).collect())
            .unwrap_or_default(),
    };
    if seqs.is_empty() {
        return Err((
            format!("run {run}: the render names no review (pass --seq <n>)"),
            2,
        ));
    }
    let root = w.common.join("agent-flow").join("runs").join(&run);
    let copy_dir = std::fs::canonicalize(&root)
        .unwrap_or(root)
        .join("render")
        .to_string_lossy()
        .into_owned();
    let mut out = String::new();
    for seq in seqs {
        let Some(review) = records.iter().find_map(|r| match &r.payload {
            Payload::EvidenceReview(v) if r.seq == seq => Some(v),
            _ => None,
        }) else {
            return Err((format!("run {run}: seq {seq} is not a review"), 2));
        };
        if review.verdict == af_core::record::ReviewVerdict::Unavailable {
            return Err((
                format!("run {run}: review seq {seq} is not shown (unavailable verdict)"),
                2,
            ));
        }
        // A read outside the run lock: the digest-exact diagnostic copy is shown
        // in place of a broken copy, never written back (#111 P5).
        let copy = review
            .output
            .as_ref()
            .map_or(af_core::render::CopyRead::Missing, |o| {
                interp::read_review_copy(&dir, &o.sha256, [seq])
            });
        out.push_str(&af_core::render::show_block(
            &review.reviewer,
            seq,
            review.output.as_ref(),
            copy,
            &copy_dir,
        ));
    }
    Ok((out, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_render_accepts_optional_mcp_and_rejects_duplicate() {
        let plain = parse(&["--task", "t1"]).expect("plain render opts");
        assert!(!plain.mcp);
        assert_eq!(plain.task, "t1");

        let with_mcp = parse(&["--task", "t1", "--mcp"]).expect("mcp render opts");
        assert!(with_mcp.mcp);
        assert_eq!(with_mcp.task, "t1");

        assert!(parse(&["--task", "t1", "--mcp", "--mcp"]).is_none());
    }
}
