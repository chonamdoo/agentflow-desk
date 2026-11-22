use std::io::{self, Write};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use af_core::record::Payload;
use serde_json::{Value, json};

use crate::Outcome;
use crate::control::{self, ControlState, PrMerged, PrOpened, TimedLock};
use crate::principal::{Principal, ScopeClass};
use crate::publish::{find_gh_executable, run_cmd_bounded, sanitize_stderr};
use crate::store::RunDir;

pub const USAGE: &str =
    "usage: af merge --run <run> --expect <sha>\n       af merge --run <run> --observed";

const MERGE_LOCK_TIMEOUT: Duration = Duration::from_secs(90);
const NETWORK_CMD_TIMEOUT: Duration = Duration::from_secs(20);

type MergeError = (String, u8);

#[derive(Debug, Clone)]
pub struct MergeOpts {
    pub run: String,
    pub expect: Option<String>,
    pub observed: bool,
}

pub fn parse(args: &[&str]) -> Option<MergeOpts> {
    let mut run = None;
    let mut expect = None;
    let mut observed = false;
    let mut args = args.iter().copied();
    while let Some(flag) = args.next() {
        match flag {
            "--run" if run.is_none() => {
                let id = args.next()?;
                if !crate::runsel::is_uuidv7(id) {
                    return None;
                }
                run = Some(id.to_owned());
            }
            "--expect" if expect.is_none() => {
                let sha = args.next()?;
                if sha.is_empty() || sha.starts_with('-') {
                    return None;
                }
                expect = Some(sha.to_owned());
            }
            "--observed" if !observed => observed = true,
            _ => return None,
        }
    }
    if expect.is_some() && observed {
        return None;
    }
    Some(MergeOpts {
        run: run?,
        expect,
        observed,
    })
}

pub fn run(opts: &MergeOpts) -> Outcome {
    if !opts.observed && opts.expect.is_none() {
        return Err(("merge: active merge requires --expect <sha>".to_owned(), 2));
    }

    let w = crate::lifecycle::here()?;
    let scope = crate::principal::classify_scope(Some(&w.common), Some(&opts.run));
    enforce_merge_caller(scope, opts.observed, || {
        crate::principal::derive_scoped(Some(&w.common), Some(&opts.run))
    })?;
    let done_sha = load_done_sha(&w.common, opts)?;
    let missing_pr = || {
        (
            format!("merge: no pr.opened record for run {}", opts.run),
            2,
        )
    };
    let ctl = read_control(&w.common)?.ok_or_else(missing_pr)?;
    let pr = ctl.prs_by_run.get(&opts.run).ok_or_else(missing_pr)?;
    if pr.sha != done_sha {
        return Err((
            format!(
                "sha_mismatch: merge: recorded PR sha {} does not match run.done sha {done_sha}",
                pr.sha
            ),
            2,
        ));
    }

    if ctl.merged_prs_by_run.contains_key(&opts.run) {
        let lock = lock_control(&w.common)?;
        let merged = recheck_pr(&w.common, &lock, pr)?
            .ok_or_else(|| ("merge: recorded pr.merged disappeared".to_owned(), 1))?;
        return handle_already_merged(&w.common, &lock, &merged, &done_sha);
    }

    if let Confirmation::Pending(why) = merge_and_confirm_pr(&w.leader, opts, &pr.url, &done_sha)? {
        return pending_merge(
            opts,
            &done_sha,
            &["confirm_pr_merged", "record_pr_merged"],
            &format!("merge: post-merge confirmation failed: {why}"),
        );
    }
    match record_pr_merged(&w.common, opts, pr, &done_sha) {
        Err((why, _)) if !opts.observed => {
            pending_merge(opts, &done_sha, &["record_pr_merged"], &why)
        }
        result => result,
    }
}

fn enforce_merge_caller(
    scope: ScopeClass,
    observed: bool,
    principal: impl FnOnce() -> Principal,
) -> Result<(), MergeError> {
    match scope {
        ScopeClass::Outside => {}
        ScopeClass::RoleScope => {
            return Err((
                "forbidden_role: merge: cannot be called inside a role scope".to_owned(),
                2,
            ));
        }
        ScopeClass::WorkerLeaf => {
            return Err((
                "forbidden_in_leaf: merge: cannot be called inside a worker leaf".to_owned(),
                2,
            ));
        }
        _ => {
            return Err((
                "forbidden_in_leaf: merge: cannot run from inside an execution scope".to_owned(),
                2,
            ));
        }
    }
    if !observed && principal() != Principal::Human {
        return Err((
            "merge: active merge requires a human principal (terminal or AF_HUMAN_SURFACE=1); nothing was merged".to_owned(),
            2,
        ));
    }
    Ok(())
}

fn load_done_sha(common: &Path, opts: &MergeOpts) -> Result<String, MergeError> {
    let run_dir = RunDir::open(common, &opts.run)
        .map_err(|e| crate::lifecycle::open_error(common, &opts.run, &e))?;
    let bytes = run_dir
        .read_ledger()
        .map_err(|e| (format!("merge: cannot read ledger: {e}"), 1))?;
    let read = af_core::ledger::read(&bytes, &opts.run);
    if read.error.is_some() {
        return Err(("merge: run ledger is corrupt or unreadable".to_owned(), 1));
    }
    let records = &read.ledger.records;

    let run_path = common.join("agent-flow").join("runs").join(&opts.run);
    let has_aborted_marker = std::fs::symlink_metadata(run_path.join("aborted.json")).is_ok()
        || std::fs::symlink_metadata(run_path.join("corrupt.aborted")).is_ok();
    let has_aborted = records
        .iter()
        .any(|r| matches!(r.payload, Payload::RunAborted(_)));
    let has_done = records
        .iter()
        .any(|r| matches!(r.payload, Payload::RunDone(_)));
    if has_aborted || has_aborted_marker || !has_done {
        return Err((
            format!("merge: run {} is not in desired=done state", opts.run),
            2,
        ));
    }

    let summary = crate::summary::card(&opts.run, records)
        .ok_or_else(|| ("merge: failed to build run summary".to_owned(), 2))?;
    let done_sha = summary["summary"]["sha"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ("merge: run.done summary has no sha".to_owned(), 2))?;

    if let Some(expected) = opts.expect.as_deref()
        && expected != done_sha
    {
        return Err((
            format!(
                "sha_mismatch: merge: expected sha {expected} does not match run.done sha {done_sha}"
            ),
            2,
        ));
    }

    Ok(done_sha.to_owned())
}

fn read_control(common: &Path) -> Result<Option<ControlState>, MergeError> {
    control::read(common).map_err(|e| (format!("merge: cannot read control ledger: {e}"), 1))
}

fn lock_control(common: &Path) -> Result<TimedLock, MergeError> {
    TimedLock::acquire(
        &control::control_lock_path(common),
        "merge",
        MERGE_LOCK_TIMEOUT,
        control::HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|e| (format!("merge: control lock failed: {e}"), 3))
}

fn recheck_pr(
    common: &Path,
    _lock: &TimedLock,
    pr: &PrOpened,
) -> Result<Option<PrMerged>, MergeError> {
    let mut ctl = read_control(common)?
        .filter(|ctl| ctl.prs_by_run.get(&pr.run) == Some(pr))
        .ok_or_else(|| {
            (
                "merge: recorded pr.opened disappeared or changed".to_owned(),
                1,
            )
        })?;
    Ok(ctl.merged_prs_by_run.remove(&pr.run))
}

fn handle_already_merged(
    common: &Path,
    lock: &TimedLock,
    merged: &PrMerged,
    done_sha: &str,
) -> Outcome {
    if merged.sha != done_sha {
        return Err((
            format!(
                "sha_mismatch: merge: recorded merged sha {} does not match run.done sha {done_sha}",
                merged.sha
            ),
            2,
        ));
    }
    control::sync_control_ledger(common, lock)
        .map_err(|e| (format!("merge: control ledger sync failed: {e}"), 1))?;
    let body = json!({
        "run": merged.run,
        "sha": merged.sha,
        "observed": merged.observed,
        "already_merged": true,
    });
    Ok((crate::line(&body), 0))
}

enum Confirmation {
    Confirmed,
    Pending(String),
}

fn merge_and_confirm_pr(
    leader: &Path,
    opts: &MergeOpts,
    pr_url: &str,
    done_sha: &str,
) -> Result<Confirmation, MergeError> {
    let gh_bin = find_gh_executable()
        .ok_or_else(|| ("merge: `gh` executable not found in PATH".to_owned(), 1))?;
    if !opts.observed {
        request_pr_merge(Command::new(&gh_bin), leader, pr_url, done_sha)?;
    }
    match confirm_pr(Command::new(&gh_bin), leader, pr_url, done_sha) {
        Ok(()) => Ok(Confirmation::Confirmed),
        Err((why, _)) if !opts.observed => Ok(Confirmation::Pending(why)),
        Err(err) => Err(err),
    }
}

fn request_pr_merge(
    mut gh: Command,
    leader: &Path,
    pr_url: &str,
    done_sha: &str,
) -> Result<(), MergeError> {
    gh.args([
        "pr",
        "merge",
        pr_url,
        "--merge",
        "--match-head-commit",
        done_sha,
    ])
    .current_dir(leader);
    let out = run_cmd_bounded(gh, NETWORK_CMD_TIMEOUT)
        .map_err(|e| (format!("merge: failed to invoke gh pr merge: {e}"), 1))?;
    if out.timed_out || !out.success {
        return Err((
            format!(
                "sha_mismatch: merge: gh pr merge rejected (head moved or merge failed): {}",
                sanitize_stderr(&out.stderr)
            ),
            2,
        ));
    }
    Ok(())
}

fn confirm_pr(
    mut gh: Command,
    leader: &Path,
    pr_url: &str,
    done_sha: &str,
) -> Result<(), MergeError> {
    gh.args(["pr", "view", pr_url, "--json", "state,headRefOid"])
        .current_dir(leader);
    let out = run_cmd_bounded(gh, NETWORK_CMD_TIMEOUT)
        .map_err(|e| (format!("failed to invoke gh pr view: {e}"), 1))?;
    if out.timed_out {
        return Err(("gh pr view timed out".to_owned(), 1));
    }
    if !out.success {
        return Err((
            format!("gh pr view failed: {}", sanitize_stderr(&out.stderr)),
            1,
        ));
    }

    let view: Value = serde_json::from_slice(&out.stdout)
        .map_err(|e| (format!("invalid JSON from gh pr view: {e}"), 1))?;
    let state = view["state"].as_str();
    if state != Some("MERGED") {
        return Err((format!("PR is not merged (state is {state:?})"), 1));
    }
    let head = view["headRefOid"].as_str();
    if head != Some(done_sha) {
        return Err((
            format!("sha_mismatch: merged head {head:?} does not match run.done sha {done_sha}"),
            2,
        ));
    }
    Ok(())
}

fn record_pr_merged(common: &Path, opts: &MergeOpts, pr: &PrOpened, done_sha: &str) -> Outcome {
    let lock = lock_control(common)?;
    if let Some(merged) = recheck_pr(common, &lock, pr)? {
        return handle_already_merged(common, &lock, &merged, done_sha);
    }

    let payload = json!({
        "run": opts.run,
        "sha": done_sha,
        "observed": opts.observed,
    });
    control::append_under_lock(common, &lock, "pr.merged", payload.clone())
        .map_err(|e| (format!("merge: failed to record pr.merged: {e}"), 1))?;
    Ok((crate::line(&payload), 0))
}

fn pending_merge(opts: &MergeOpts, done_sha: &str, pending: &[&str], why: &str) -> Outcome {
    let _ = writeln!(io::stderr().lock(), "af: {why}");
    let body = json!({
        "run": opts.run,
        "sha": done_sha,
        "confirmed": false,
        "pending": pending,
        "recovery": [format!("af merge --run {} --observed", opts.run)],
    });
    Ok((crate::line(&body), 4))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0192f3a4-5b6c-7000-8000-000000000001";
    const SHA: &str = "1383c43534ff222bf50c273a1b904d6844ada828";

    #[test]
    fn parse_merge_flags() {
        let p = parse(&["--run", ID, "--expect", SHA]).unwrap();
        assert_eq!(p.run, ID);
        assert_eq!(p.expect.as_deref(), Some(SHA));
        assert!(!p.observed);

        let obs = parse(&["--run", ID, "--observed"]).unwrap();
        assert_eq!(obs.run, ID);
        assert_eq!(obs.expect, None);
        assert!(obs.observed);

        let bare = parse(&["--run", ID]).unwrap();
        assert_eq!(bare.run, ID);
        assert_eq!(bare.expect, None);
        assert!(!bare.observed);

        assert!(parse(&["--expect", SHA]).is_none());
        assert!(parse(&["--observed"]).is_none());
        assert!(parse(&["--run", ID, "--expect", SHA, "--observed"]).is_none());
        assert!(parse(&["--run", "not-a-uuid", "--expect", SHA]).is_none());
    }

    #[test]
    fn rejects_duplicate_flags() {
        assert!(parse(&["--run", ID, "--run", ID, "--observed"]).is_none());
        assert!(parse(&["--run", ID, "--expect", SHA, "--expect", SHA]).is_none());
        assert!(parse(&["--run", ID, "--observed", "--observed"]).is_none());
    }

    #[test]
    fn validates_uuidv7_version_variant_and_canonical_form() {
        for id in [
            "0192f3a4-5b6c-4000-8000-000000000001",
            "0192f3a4-5b6c-7000-0000-000000000001",
            "0192F3A4-5B6C-7000-8000-000000000001",
        ] {
            assert!(parse(&["--run", id, "--observed"]).is_none(), "{id}");
        }
    }

    #[test]
    fn merges_are_forbidden_in_role_scopes_even_for_a_human() {
        for observed in [false, true] {
            let (why, code) =
                enforce_merge_caller(ScopeClass::RoleScope, observed, || Principal::Human)
                    .unwrap_err();
            assert_eq!(code, 2);
            assert!(why.starts_with("forbidden_role:"));
        }
    }
}
