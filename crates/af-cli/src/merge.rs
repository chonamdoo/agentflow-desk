use std::process::Command;
use std::time::Duration;

use af_core::record::Payload;
use serde_json::{Value, json};

use crate::Outcome;
use crate::control::{self, TimedLock};
use crate::principal::{Principal, ScopeClass};
use crate::publish::{
    find_gh_executable, resolve_git_bin, resolve_origin_push_slug, run_cmd_bounded, sanitize_stderr,
};
use crate::store::RunDir;

const MERGE_LOCK_TIMEOUT: Duration = Duration::from_secs(90);
const NETWORK_CMD_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone)]
pub struct MergeOpts {
    pub run: String,
    pub expect: Option<String>,
    pub observed: bool,
}

pub fn parse(args: &[&str]) -> Option<MergeOpts> {
    let mut run: Option<String> = None;
    let mut expect: Option<String> = None;
    let mut observed = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--run" => {
                i += 1;
                let v = *args.get(i)?;
                let canon = control::canonicalize_uuid(v)?;
                run = Some(canon);
            }
            "--expect" => {
                i += 1;
                let v = *args.get(i)?;
                if v.is_empty() || v.starts_with('-') {
                    return None;
                }
                expect = Some(v.to_owned());
            }
            "--observed" => {
                observed = true;
            }
            _ => return None,
        }
        i += 1;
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

    let scope_class = crate::principal::classify_scope(Some(&w.common), Some(&opts.run));
    if matches!(scope_class, ScopeClass::RoleScope) {
        return Err((
            "forbidden_role: merge: cannot be called inside a role scope".to_owned(),
            2,
        ));
    }
    if matches!(scope_class, ScopeClass::WorkerLeaf) {
        return Err((
            "forbidden_in_leaf: merge: cannot be called inside a worker leaf".to_owned(),
            2,
        ));
    }
    if !matches!(scope_class, ScopeClass::Outside) {
        return Err((
            "forbidden_in_leaf: merge: cannot run from inside an execution scope".to_owned(),
            2,
        ));
    }

    if !opts.observed {
        let principal = crate::principal::derive_scoped(Some(&w.common), Some(&opts.run));
        if principal != Principal::Human {
            return Err((
                "merge: active merge requires a human principal (terminal or AF_HUMAN_SURFACE=1); nothing was merged".to_owned(),
                2,
            ));
        }
    }

    let run_dir = RunDir::open(&w.common, &opts.run)
        .map_err(|e| crate::lifecycle::open_error(&w.common, &opts.run, &e))?;
    let bytes = run_dir
        .read_ledger()
        .map_err(|e| (format!("merge: cannot read ledger: {e}"), 1))?;
    let read = af_core::ledger::read(&bytes, &opts.run);
    if read.error.is_some() {
        return Err(("merge: run ledger is corrupt or unreadable".to_owned(), 1));
    }
    let records = &read.ledger.records;

    let run_path = w.common.join("agent-flow").join("runs").join(&opts.run);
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
        .ok_or_else(|| ("merge: run.done summary has no sha".to_owned(), 2))?
        .to_owned();

    if let Some(ref expected) = opts.expect {
        if expected != &done_sha {
            return Err((
                format!(
                    "merge: sha_mismatch: expected sha {expected} does not match run.done sha {done_sha}"
                ),
                2,
            ));
        }
    }

    let existing_ctl = control::read(&w.common)
        .map_err(|e| (format!("merge: cannot read control ledger: {e}"), 1))?;
    if let Some(ref ctl) = existing_ctl
        && let Some(merged) = ctl.merged_prs_by_run.get(&opts.run)
    {
        if merged.sha != done_sha {
            return Err((
                format!(
                    "merge: sha_mismatch: recorded merged sha {} does not match run.done sha {done_sha}",
                    merged.sha
                ),
                2,
            ));
        }
        let body = json!({
            "run": merged.run,
            "sha": merged.sha,
            "observed": merged.observed,
            "already_merged": true,
        });
        return Ok((crate::line(&body), 0));
    }

    let pr_target = if let Some(ref ctl) = existing_ctl
        && let Some(pr) = ctl.prs_by_run.get(&opts.run)
    {
        pr.number.to_string()
    } else {
        format!("af/{}", opts.run)
    };

    let git_bin = resolve_git_bin(&w.leader, &w.common);
    let repo_slug = resolve_origin_push_slug(&git_bin, &w.leader).unwrap_or(None);
    let gh_bin = find_gh_executable()
        .ok_or_else(|| ("merge: `gh` executable not found in PATH".to_owned(), 1))?;

    if !opts.observed {
        let mut merge_cmd = Command::new(&gh_bin);
        merge_cmd
            .args(["pr", "merge", &pr_target, "--match-head-commit", &done_sha])
            .current_dir(&w.leader);
        if let Some(ref slug) = repo_slug {
            merge_cmd.args(["--repo", slug]);
        }

        let merge_out = run_cmd_bounded(merge_cmd, NETWORK_CMD_TIMEOUT)
            .map_err(|e| (format!("merge: failed to invoke gh pr merge: {e}"), 1))?;
        if merge_out.timed_out || !merge_out.success {
            return Err((
                format!(
                    "merge: sha_mismatch: gh pr merge rejected (head moved or merge failed): {}",
                    sanitize_stderr(&merge_out.stderr)
                ),
                2,
            ));
        }
    }

    let mut view_cmd = Command::new(&gh_bin);
    view_cmd
        .args(["pr", "view", &pr_target, "--json", "state,headRefOid"])
        .current_dir(&w.leader);
    if let Some(ref slug) = repo_slug {
        view_cmd.args(["--repo", slug]);
    }

    let view_out = run_cmd_bounded(view_cmd, NETWORK_CMD_TIMEOUT).map_err(|e| {
        if opts.observed {
            (format!("merge: failed to invoke gh pr view: {e}"), 1)
        } else {
            (format!("merge: post-merge confirmation failed: {e}"), 4)
        }
    })?;

    if view_out.timed_out || !view_out.success {
        if opts.observed {
            return Err((
                format!(
                    "merge: gh pr view failed: {}",
                    sanitize_stderr(&view_out.stderr)
                ),
                1,
            ));
        } else {
            return Err((
                format!(
                    "merge: post-merge confirmation failed: gh pr view query failed: {}",
                    sanitize_stderr(&view_out.stderr)
                ),
                4,
            ));
        }
    }

    let view_val: Value = serde_json::from_slice(&view_out.stdout).map_err(|e| {
        if opts.observed {
            (format!("merge: invalid JSON from gh pr view: {e}"), 1)
        } else {
            (
                format!("merge: post-merge confirmation failed: invalid JSON: {e}"),
                4,
            )
        }
    })?;

    let state = view_val["state"].as_str().unwrap_or("");
    let head_ref_oid = view_val["headRefOid"].as_str().unwrap_or("");

    if !state.eq_ignore_ascii_case("MERGED") {
        if opts.observed {
            return Err((format!("merge: PR is not merged (state is {state:?})"), 1));
        } else {
            return Err((
                format!("merge: post-merge confirmation failed: state is {state:?}, not MERGED"),
                4,
            ));
        }
    }

    if head_ref_oid != done_sha {
        return Err((
            format!(
                "merge: sha_mismatch: merged head {head_ref_oid} does not match run.done sha {done_sha}"
            ),
            2,
        ));
    }

    let lock = TimedLock::acquire(
        &control::control_lock_path(&w.common),
        "merge",
        MERGE_LOCK_TIMEOUT,
        control::HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|e| (format!("merge: control lock failed: {e}"), 3))?;

    let recheck = control::read(&w.common)
        .map_err(|e| (format!("merge: control ledger unreadable: {e}"), 1))?;
    if let Some(ctl) = recheck
        && let Some(merged) = ctl.merged_prs_by_run.get(&opts.run)
    {
        control::sync_control_ledger(&w.common, &lock)
            .map_err(|e| (format!("merge: control ledger sync failed: {e}"), 1))?;
        let body = json!({
            "run": merged.run,
            "sha": merged.sha,
            "observed": merged.observed,
            "already_merged": true,
        });
        return Ok((crate::line(&body), 0));
    }

    let payload = json!({
        "run": opts.run,
        "sha": done_sha,
        "observed": opts.observed,
    });
    control::append_under_lock(&w.common, &lock, "pr.merged", payload)
        .map_err(|e| (format!("merge: failed to record pr.merged: {e}"), 1))?;

    let body = json!({
        "run": opts.run,
        "sha": done_sha,
        "observed": opts.observed,
    });
    Ok((crate::line(&body), 0))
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
}
