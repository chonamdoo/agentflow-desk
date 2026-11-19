//! `af publish --run <run> [--base <branch>] [--draft]` (CONTRACTS.md §3.8, Design Change #62).
//!
//! Pushes the run's verified `.summary.sha` to full 36-char branch `af/<run>`, creates (or adopts
//! on retry) a PR via `gh pr create` / `gh pr list`, and records `pr.opened` in
//! `<common>/agent-flow/control.jsonl`.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use af_core::record::Payload;
use serde_json::{Value, json};

use crate::Outcome;
use crate::control::{self, TimedLock};
use crate::store::RunDir;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublishOpts {
    pub run: String,
    pub base: Option<String>,
    pub draft: bool,
}

pub fn parse(args: &[&str]) -> Option<PublishOpts> {
    let mut run: Option<String> = None;
    let mut base: Option<String> = None;
    let mut draft = false;
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "--run" => {
                let id = *args.get(i + 1)?;
                if run.is_some() || !crate::is_uuidv7(id) {
                    return None;
                }
                run = Some(id.to_owned());
                i += 2;
            }
            "--base" => {
                let b = *args.get(i + 1)?;
                if base.is_some()
                    || b.is_empty()
                    || b.starts_with('-')
                    || af_core::secret::secret_shaped(b).is_some()
                {
                    return None;
                }
                base = Some(b.to_owned());
                i += 2;
            }
            "--draft" => {
                if draft {
                    return None;
                }
                draft = true;
                i += 1;
            }
            _ => return None,
        }
    }
    Some(PublishOpts {
        run: run?,
        base,
        draft,
    })
}

fn find_gh_executable() -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let cand = dir.join("gh");
        if let Ok(meta) = fs::metadata(&cand)
            && meta.is_file()
            && (meta.permissions().mode() & 0o111 != 0)
        {
            return Some(cand);
        }
    }
    None
}

fn sanitize_stderr(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    let mut clean = String::new();
    for ch in text.chars() {
        if ch == '\n' || ch == '\r' || ch == '\t' {
            if !clean.ends_with(' ') {
                clean.push(' ');
            }
        } else if !ch.is_control() {
            clean.push(ch);
        }
        if clean.len() >= 240 {
            break;
        }
    }
    let trimmed = clean.trim();
    if af_core::secret::secret_shaped(trimmed).is_some() {
        "[redacted stderr]".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn parse_github_repo_slug(remote_url: &str) -> Option<String> {
    let u = remote_url.trim();
    // Match `git@github.com:owner/repo(.git)?` or `https://github.com/owner/repo(.git)?`
    // or `ssh://git@github.com/owner/repo(.git)?`. Local bare paths return None.
    let rest = u
        .strip_prefix("git@github.com:")
        .or_else(|| u.strip_prefix("https://github.com/"))
        .or_else(|| u.strip_prefix("http://github.com/"))
        .or_else(|| u.strip_prefix("ssh://git@github.com/"))?;
    let rest = rest.trim_end_matches('/').trim_end_matches(".git");
    let mut parts = rest.split('/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    if parts.next().is_some() || owner.is_empty() || repo.is_empty() {
        return None;
    }
    if owner.starts_with('-') || repo.starts_with('-') {
        return None;
    }
    Some(format!("{owner}/{repo}"))
}

fn origin_repo_slug(leader: &Path) -> Option<String> {
    let out = Command::new("git")
        .args(["remote", "get-url", "origin"])
        .current_dir(leader)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let url = String::from_utf8_lossy(&out.stdout);
    parse_github_repo_slug(&url)
}

fn default_base_branch(leader: &Path) -> String {
    let out = Command::new("git")
        .args(["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
        .current_dir(leader)
        .stdin(Stdio::null())
        .output();
    if let Ok(o) = out
        && o.status.success()
    {
        let text = String::from_utf8_lossy(&o.stdout);
        let trimmed = text.trim();
        if let Some(branch) = trimmed.strip_prefix("origin/")
            && !branch.is_empty()
        {
            return branch.to_owned();
        }
    }
    "main".to_owned()
}

fn parse_pr_number(url: &str) -> u64 {
    url.trim()
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .and_then(|seg| seg.parse::<u64>().ok())
        .unwrap_or(0)
}

/// Strictly extract a real HTTP(S) PR URL from `gh pr create` stdout.
/// Rejects arbitrary non-URL output so garbage is never written to `control.jsonl`.
fn extract_pr_url(stdout: &str) -> Option<String> {
    for line in stdout.lines().rev() {
        let t = line.trim();
        if (t.starts_with("https://") || t.starts_with("http://"))
            && !t.contains(char::is_whitespace)
            && t.contains("/pull/")
        {
            return Some(t.to_owned());
        }
    }
    for line in stdout.lines().rev() {
        let t = line.trim();
        if (t.starts_with("https://") || t.starts_with("http://"))
            && !t.contains(char::is_whitespace)
            && t.len() > 10
        {
            return Some(t.to_owned());
        }
    }
    None
}

/// Query `gh pr list --head af/<run> --json url,number` to recover/adopt an existing open PR
/// when a previous `af publish` created the PR on GitHub but died before writing `control.jsonl`.
fn lookup_existing_pr(
    gh_bin: &Path,
    leader: &Path,
    branch: &str,
    repo_slug: Option<&str>,
) -> Option<(String, u64)> {
    let mut cmd = Command::new(gh_bin);
    cmd.args([
        "pr",
        "list",
        "--head",
        branch,
        "--state",
        "open",
        "--json",
        "url,number",
    ])
    .current_dir(leader)
    .stdin(Stdio::null());
    if let Some(slug) = repo_slug {
        cmd.args(["--repo", slug]);
    }
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&text) {
        for item in items {
            if let Some(url) = item.get("url").and_then(Value::as_str)
                && let Some(valid) = extract_pr_url(url)
            {
                let num = item
                    .get("number")
                    .and_then(Value::as_u64)
                    .unwrap_or_else(|| parse_pr_number(&valid));
                return Some((valid, num));
            }
        }
    }
    if let Some(url) = extract_pr_url(&text) {
        let num = parse_pr_number(&url);
        return Some((url, num));
    }
    None
}

pub fn run(opts: &PublishOpts) -> Outcome {
    let w = crate::lifecycle::here()?;
    let run_dir = RunDir::open(&w.common, &opts.run)
        .map_err(|e| crate::lifecycle::open_error(&w.common, &opts.run, &e))?;
    // I/O errors reading ledger return exit 1 (CONTRACTS.md §3.1, #148 m5).
    let bytes = run_dir
        .read_ledger()
        .map_err(|e| (format!("publish: cannot read ledger: {e}"), 1))?;
    let read = af_core::ledger::read(&bytes, &opts.run);
    if read.error.is_some() {
        return Err(("publish: run ledger is corrupt or unreadable".to_owned(), 1));
    }
    let records = &read.ledger.records;

    // Require final desired state == `done` (CONTRACTS.md §2.4, §3.8):
    // must have `run.done` AND must NOT have `run.aborted`, `aborted.json`, or `corrupt.aborted`.
    let run_path = w.common.join("agent-flow").join("runs").join(&opts.run);
    let has_aborted_marker = fs::symlink_metadata(run_path.join("aborted.json")).is_ok()
        || fs::symlink_metadata(run_path.join("corrupt.aborted")).is_ok();
    let has_aborted = records
        .iter()
        .any(|r| matches!(r.payload, Payload::RunAborted(_)));
    let has_done = records
        .iter()
        .any(|r| matches!(r.payload, Payload::RunDone(_)));
    if has_aborted || has_aborted_marker || !has_done {
        return Err((
            format!("publish: run {} is not in desired=done state", opts.run),
            2,
        ));
    }

    let summary = crate::summary::card(&opts.run, records)
        .ok_or_else(|| ("publish: failed to build run summary".to_owned(), 2))?;
    let sha = summary["summary"]["sha"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ("publish: run.done summary has no sha".to_owned(), 2))?
        .to_owned();

    // Full 36-char UUID branch name (Design Change #62 — never truncated).
    let branch = format!("af/{}", opts.run);

    // Idempotent fast path: if pr.opened is already in control.jsonl, return it without calling gh.
    let existing_ctl = control::read(&w.common)
        .map_err(|e| (format!("publish: cannot read control ledger: {e}"), 1))?;
    if let Some(ref ctl) = existing_ctl
        && let Some(pr) = ctl.prs_by_run.get(&opts.run)
    {
        let body = json!({
            "run": pr.run,
            "sha": pr.sha,
            "url": pr.url,
            "number": pr.number,
            "branch": branch,
            "already_opened": true,
        });
        return Ok((crate::line(&body), 0));
    }

    // Verify `gh` is present on PATH BEFORE pushing any branch to `origin` (#148 m5).
    let gh_bin = find_gh_executable()
        .ok_or_else(|| ("publish: `gh` executable not found in PATH".to_owned(), 1))?;

    let repo_slug = origin_repo_slug(&w.leader);

    // Push verified `.summary.sha` to `origin` under `refs/heads/af/<run>`.
    let refspec = format!("{sha}:refs/heads/{branch}");
    let push = Command::new("git")
        .args(["push", "origin", &refspec])
        .current_dir(&w.leader)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| (format!("publish: failed to run git push: {e}"), 1))?;
    if !push.status.success() {
        return Err((
            format!(
                "publish: git push failed: {}",
                sanitize_stderr(&push.stderr)
            ),
            1,
        ));
    }

    let base = opts
        .base
        .clone()
        .unwrap_or_else(|| default_base_branch(&w.leader));
    let title = existing_ctl
        .as_ref()
        .and_then(|c| c.request_for_run(&opts.run))
        .and_then(|r| r.title.clone())
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| format!("af: {}", opts.run));
    let pr_body = format!("Published from agent-flow run `{}` at `{}`.", opts.run, sha);

    let mut gh_cmd = Command::new(&gh_bin);
    gh_cmd
        .args([
            "pr", "create", "--head", &branch, "--base", &base, "--title", &title, "--body",
            &pr_body,
        ])
        .current_dir(&w.leader)
        .stdin(Stdio::null());
    if let Some(ref slug) = repo_slug {
        gh_cmd.args(["--repo", slug]);
    }
    if opts.draft {
        gh_cmd.arg("--draft");
    }

    let gh_out = gh_cmd
        .output()
        .map_err(|e| (format!("publish: failed to invoke gh: {e}"), 1))?;
    let (url, number) = if gh_out.status.success() {
        let stdout_text = String::from_utf8_lossy(&gh_out.stdout);
        let url = extract_pr_url(&stdout_text).ok_or_else(|| {
            (
                "publish: gh pr create did not return a valid PR URL".to_owned(),
                1,
            )
        })?;
        let number = parse_pr_number(&url);
        (url, number)
    } else {
        let err_raw = String::from_utf8_lossy(&gh_out.stderr).to_ascii_lowercase();
        if err_raw.contains("already exists")
            && let Some(found) =
                lookup_existing_pr(&gh_bin, &w.leader, &branch, repo_slug.as_deref())
        {
            found
        } else {
            return Err((
                format!(
                    "publish: gh pr create failed: {}",
                    sanitize_stderr(&gh_out.stderr)
                ),
                1,
            ));
        }
    };

    // Record `pr.opened` in control.jsonl under `control.lock` (exact §2.2 schema: run, sha, url, number).
    let lock = TimedLock::acquire(
        &control::control_lock_path(&w.common),
        "publish",
        std::time::Duration::from_secs(60),
        control::HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|e| (format!("publish: control lock failed: {e}"), 3))?;
    let recheck = control::read(&w.common)
        .map_err(|e| (format!("publish: control ledger unreadable: {e}"), 1))?;
    if let Some(ctl) = recheck
        && let Some(pr) = ctl.prs_by_run.get(&opts.run)
    {
        let body = json!({
            "run": pr.run,
            "sha": pr.sha,
            "url": pr.url,
            "number": pr.number,
            "branch": branch,
            "already_opened": true,
        });
        return Ok((crate::line(&body), 0));
    }
    let payload = json!({
        "run": opts.run,
        "sha": sha,
        "url": url,
        "number": number,
    });
    control::append_under_lock(&w.common, &lock, "pr.opened", payload)
        .map_err(|e| (format!("publish: failed to record pr.opened: {e}"), 1))?;

    let body = json!({
        "run": opts.run,
        "sha": sha,
        "url": url,
        "number": number,
        "branch": branch,
    });
    Ok((crate::line(&body), 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0192f3a4-5b6c-7000-8000-000000000001";

    #[test]
    fn parse_publish_flags() {
        let p = parse(&["--run", ID, "--base", "main", "--draft"]).unwrap();
        assert_eq!(p.run, ID);
        assert_eq!(p.base.as_deref(), Some("main"));
        assert!(p.draft);
        assert!(parse(&["--draft"]).is_none());
        assert!(parse(&["--run", "not-a-uuid"]).is_none());
    }

    #[test]
    fn pr_url_and_slug_parsing() {
        assert_eq!(parse_pr_number("https://github.com/org/repo/pull/42\n"), 42);
        assert_eq!(parse_pr_number("https://github.com/org/repo/pull/7/"), 7);
        assert_eq!(extract_pr_url("not a url"), None);
        assert_eq!(
            extract_pr_url("Creating PR...\nhttps://github.com/org/repo/pull/99\n"),
            Some("https://github.com/org/repo/pull/99".to_owned())
        );
        assert_eq!(
            parse_github_repo_slug("git@github.com:org/repo.git"),
            Some("org/repo".to_owned())
        );
        assert_eq!(
            parse_github_repo_slug("https://github.com/org/repo.git"),
            Some("org/repo".to_owned())
        );
        assert_eq!(parse_github_repo_slug("/tmp/bare/origin.git"), None);
    }
}
