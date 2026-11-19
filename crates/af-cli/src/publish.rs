//! `af publish --run <id> [--base <branch>] [--draft]` — K20 PR publisher
//! (CONTRACTS.md §3.8, §2.2 `pr.opened`, Design Change #62).
//!
//! Requirements:
//! - Run must be in final desired state `done` (`run.done` recorded; not aborted).
//! - Concurrent publishes in the same repo are serialized via `<common>/agent-flow/publish.lock`.
//! - Idempotent when `pr.opened` for `<run>` is already in `control.jsonl` (fsyncs ledger before return).
//! - Preflights `gh` availability AND `gh auth status` BEFORE pushing any branch.
//! - Pushes the run's verified `run.done` `.summary.sha` to `origin` under full
//!   36-char UUID branch `refs/heads/af/<run>` (never truncated, with `GIT_TERMINAL_PROMPT=0`
//!   and bounded timeout).
//! - Opens a PR via `gh pr create` (with `--repo` parsed from the `--push` remote URL),
//!   adopting an existing open PR strictly via verified JSON matching head, base, and SHA.
//! - Redacts secret-shaped text on FULL stderr before truncating.
//! - Records `pr.opened` (`{run, sha, url, number}` with `number > 0`) in `control.jsonl`
//!   under `control.lock`.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use af_core::record::Payload;
use serde_json::{Value, json};

use crate::Outcome;
use crate::control::{self, TimedLock};
use crate::store::RunDir;

const PUBLISH_LOCK_TIMEOUT: Duration = Duration::from_secs(60);
const GH_PREFLIGHT_TIMEOUT: Duration = Duration::from_secs(30);
const NETWORK_CMD_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone)]
pub struct PublishOpts {
    pub run: String,
    pub base: Option<String>,
    pub draft: bool,
}

pub fn parse(args: &[&str]) -> Option<PublishOpts> {
    let mut run: Option<String> = None;
    let mut base: Option<String> = None;
    let mut draft = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--run" => {
                i += 1;
                let v = *args.get(i)?;
                let canon = control::canonicalize_uuid(v)?;
                run = Some(canon);
            }
            "--base" => {
                i += 1;
                let v = *args.get(i)?;
                if v.is_empty() || v.starts_with('-') {
                    return None;
                }
                base = Some(v.to_owned());
            }
            "--draft" => {
                draft = true;
            }
            _ => return None,
        }
        i += 1;
    }
    Some(PublishOpts {
        run: run?,
        base,
        draft,
    })
}

fn publish_lock_path(common: &Path) -> PathBuf {
    common.join("agent-flow").join("publish.lock")
}

struct CmdOutput {
    success: bool,
    timed_out: bool,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// Run an external git/gh command non-interactively with pipe reader threads
/// (preventing pipe buffer deadlocks) and a hard wall-clock timeout.
fn run_cmd_bounded(mut cmd: Command, timeout: Duration) -> Result<CmdOutput, String> {
    cmd.env("GIT_TERMINAL_PROMPT", "0")
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();

    let out_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut p) = out_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });
    let err_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut p) = err_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });

    let deadline = Instant::now() + timeout;
    let (success, timed_out) = loop {
        match child.try_wait() {
            Ok(Some(status)) => break (status.success(), false),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break (false, true);
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = out_handle.join();
                let _ = err_handle.join();
                return Err(e.to_string());
            }
        }
    };

    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();
    Ok(CmdOutput {
        success,
        timed_out,
        stdout,
        stderr,
    })
}

fn find_gh_executable() -> Option<PathBuf> {
    let path_env = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_env) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let cand = dir.join("gh");
        if let Ok(meta) = std::fs::metadata(&cand)
            && meta.is_file()
        {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if meta.permissions().mode() & 0o111 != 0 {
                    return Some(cand);
                }
            }
            #[cfg(not(unix))]
            {
                return Some(cand);
            }
        }
    }
    None
}

fn default_base_branch(leader: &Path) -> String {
    let mut cmd = Command::new("git");
    cmd.args(["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
        .current_dir(leader);
    if let Ok(out) = run_cmd_bounded(cmd, Duration::from_secs(10))
        && out.success
    {
        let raw = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if let Some(stripped) = raw.strip_prefix("origin/")
            && !stripped.is_empty()
        {
            return stripped.to_owned();
        }
    }
    let mut cmd = Command::new("git");
    cmd.args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(leader);
    if let Ok(out) = run_cmd_bounded(cmd, Duration::from_secs(10))
        && out.success
    {
        let raw = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !raw.is_empty() && raw != "HEAD" {
            return raw;
        }
    }
    "main".to_owned()
}

fn parse_github_repo_slug(url: &str) -> Option<String> {
    let trimmed = url.trim().trim_end_matches('/');
    let rest = if let Some(s) = trimmed.strip_prefix("git@github.com:") {
        s
    } else if let Some(s) = trimmed.strip_prefix("ssh://git@github.com/") {
        s
    } else if let Some(s) = trimmed.strip_prefix("https://github.com/") {
        s
    } else {
        trimmed.strip_prefix("http://github.com/")?
    };
    let clean = rest.strip_suffix(".git").unwrap_or(rest);
    let mut parts = clean.split('/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    if parts.next().is_some() || owner.is_empty() || repo.is_empty() {
        return None;
    }
    Some(format!("{owner}/{repo}"))
}

fn origin_push_repo_slug(leader: &Path) -> Option<String> {
    // Prefer `--push` URL so `--repo` matches the actual push target (#158 M14).
    for args in [
        &["remote", "get-url", "--push", "origin"][..],
        &["remote", "get-url", "origin"][..],
    ] {
        let mut cmd = Command::new("git");
        cmd.args(args).current_dir(leader);
        if let Ok(out) = run_cmd_bounded(cmd, Duration::from_secs(10))
            && out.success
        {
            let url = String::from_utf8_lossy(&out.stdout);
            if let Some(slug) = parse_github_repo_slug(&url) {
                return Some(slug);
            }
        }
    }
    None
}

/// Extract a valid `http(s)://.../pull/<positive-number>` URL and PR number from output.
/// Rejects non-pull URLs and `/pull/0` (#157 m3, #158 M15).
fn extract_pr_url_and_number(text: &str) -> Option<(String, u64)> {
    for line in text.lines() {
        for tok in line.split_whitespace() {
            let trimmed = tok.trim_end_matches([',', ';', ')', ']']);
            if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
                continue;
            }
            if let Some(num) = parse_pr_number_strict(trimmed) {
                return Some((trimmed.to_owned(), num));
            }
        }
    }
    None
}

fn parse_pr_number_strict(url: &str) -> Option<u64> {
    let without_query = url.split(['?', '#']).next().unwrap_or(url);
    let without_slash = without_query.trim_end_matches('/');
    let (_, after_pull) = without_slash.rsplit_once("/pull/")?;
    let digits = after_pull.split('/').next().unwrap_or("");
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num = digits.parse::<u64>().ok()?;
    (num > 0).then_some(num)
}

/// Sanitize command stderr for error messages: check secret patterns on the FULL
/// stderr BEFORE truncating so secrets beyond byte 240 cannot leak or bypass redaction (#157 m2).
fn sanitize_stderr(raw: &[u8]) -> String {
    let full = String::from_utf8_lossy(raw);
    if af_core::secret::secret_shaped(&full).is_some() {
        return "<redacted>".to_owned();
    }
    let collapsed = full.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut s = String::new();
    for ch in collapsed.chars().take(240) {
        s.push(ch);
    }
    if s.is_empty() {
        "command exited with non-zero status".to_owned()
    } else {
        s
    }
}

/// Strictly adopt an existing open PR via JSON-only `gh pr list`, requiring exact
/// `headRefName`, `baseRefName`, valid `/pull/<num>` URL (`num > 0`), and matching
/// `headRefOid == sha` when present (#158 M15).
fn lookup_existing_pr(
    gh_bin: &Path,
    leader: &Path,
    branch: &str,
    base: &str,
    sha: &str,
    repo_slug: Option<&str>,
) -> Option<(String, u64)> {
    let mut cmd = Command::new(gh_bin);
    cmd.args([
        "pr",
        "list",
        "--head",
        branch,
        "--base",
        base,
        "--state",
        "open",
        "--json",
        "url,number,headRefName,baseRefName,headRefOid",
    ])
    .current_dir(leader);
    if let Some(slug) = repo_slug {
        cmd.args(["--repo", slug]);
    }
    let out = run_cmd_bounded(cmd, GH_PREFLIGHT_TIMEOUT).ok()?;
    if !out.success {
        return None;
    }
    let items = serde_json::from_slice::<Vec<Value>>(&out.stdout).ok()?;
    for item in items {
        let head_ref = item.get("headRefName").and_then(Value::as_str);
        if head_ref != Some(branch) {
            continue;
        }
        let base_ref = item.get("baseRefName").and_then(Value::as_str);
        if base_ref != Some(base) {
            continue;
        }
        if let Some(oid) = item.get("headRefOid").and_then(Value::as_str)
            && !oid.is_empty()
            && oid != sha
        {
            continue;
        }
        let Some(url_raw) = item.get("url").and_then(Value::as_str) else {
            continue;
        };
        let Some((url, url_num)) = extract_pr_url_and_number(url_raw) else {
            continue;
        };
        if let Some(json_num) = item.get("number").and_then(Value::as_u64)
            && (json_num == 0 || json_num != url_num)
        {
            continue;
        }
        return Some((url, url_num));
    }
    None
}

fn ensure_control_ledger_synced(common: &Path) -> Result<(), (String, u8)> {
    let ctl_lock = TimedLock::acquire(
        &control::control_lock_path(common),
        "publish",
        PUBLISH_LOCK_TIMEOUT,
        control::HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|e| (format!("publish: control lock failed: {e}"), 3))?;
    control::sync_control_ledger(common, &ctl_lock)
        .map_err(|e| (format!("publish: control ledger sync failed: {e}"), 1))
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

    // Serialize concurrent publishes in this repository (#158 M14).
    let _pub_lock = TimedLock::acquire(
        &publish_lock_path(&w.common),
        "publish",
        PUBLISH_LOCK_TIMEOUT,
        control::HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|e| (format!("publish: publish lock failed: {e}"), 3))?;

    // Full 36-char UUID branch name (Design Change #62 — never truncated).
    let branch = format!("af/{}", opts.run);

    // Idempotent fast path: if pr.opened is already in control.jsonl, sync and return without calling gh.
    let existing_ctl = control::read(&w.common)
        .map_err(|e| (format!("publish: cannot read control ledger: {e}"), 1))?;
    if let Some(ref ctl) = existing_ctl
        && let Some(pr) = ctl.prs_by_run.get(&opts.run)
    {
        ensure_control_ledger_synced(&w.common)?;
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

    // Preflight `gh` availability AND `gh auth status` BEFORE pushing any branch (#148 m5, #158 M14).
    let gh_bin = find_gh_executable()
        .ok_or_else(|| ("publish: `gh` executable not found in PATH".to_owned(), 1))?;
    let mut auth_cmd = Command::new(&gh_bin);
    auth_cmd.args(["auth", "status"]).current_dir(&w.leader);
    let auth_out = run_cmd_bounded(auth_cmd, GH_PREFLIGHT_TIMEOUT)
        .map_err(|e| (format!("publish: failed to invoke gh auth status: {e}"), 1))?;
    if auth_out.timed_out {
        return Err(("publish: gh auth status timed out".to_owned(), 1));
    }
    if !auth_out.success {
        return Err((
            format!(
                "publish: gh auth status failed: {}",
                sanitize_stderr(&auth_out.stderr)
            ),
            1,
        ));
    }

    let repo_slug = origin_push_repo_slug(&w.leader);

    // Push verified `.summary.sha` to `origin` under `refs/heads/af/<run>`.
    let refspec = format!("{sha}:refs/heads/{branch}");
    let mut push_cmd = Command::new("git");
    push_cmd
        .args(["push", "origin", &refspec])
        .current_dir(&w.leader);
    let push = run_cmd_bounded(push_cmd, NETWORK_CMD_TIMEOUT)
        .map_err(|e| (format!("publish: failed to run git push: {e}"), 1))?;
    if push.timed_out {
        return Err(("publish: git push timed out".to_owned(), 1));
    }
    if !push.success {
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
        .current_dir(&w.leader);
    if let Some(ref slug) = repo_slug {
        gh_cmd.args(["--repo", slug]);
    }
    if opts.draft {
        gh_cmd.arg("--draft");
    }

    let gh_out = run_cmd_bounded(gh_cmd, NETWORK_CMD_TIMEOUT)
        .map_err(|e| (format!("publish: failed to invoke gh: {e}"), 1))?;
    if gh_out.timed_out {
        return Err(("publish: gh pr create timed out".to_owned(), 1));
    }
    let (url, number) = if gh_out.success {
        let stdout_text = String::from_utf8_lossy(&gh_out.stdout);
        extract_pr_url_and_number(&stdout_text).ok_or_else(|| {
            (
                "publish: gh pr create did not return a valid PR URL with positive number"
                    .to_owned(),
                1,
            )
        })?
    } else {
        let err_raw = String::from_utf8_lossy(&gh_out.stderr).to_ascii_lowercase();
        if err_raw.contains("already exists")
            && let Some(found) = lookup_existing_pr(
                &gh_bin,
                &w.leader,
                &branch,
                &base,
                &sha,
                repo_slug.as_deref(),
            )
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
        PUBLISH_LOCK_TIMEOUT,
        control::HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|e| (format!("publish: control lock failed: {e}"), 3))?;
    let recheck = control::read(&w.common)
        .map_err(|e| (format!("publish: control ledger unreadable: {e}"), 1))?;
    if let Some(ctl) = recheck
        && let Some(pr) = ctl.prs_by_run.get(&opts.run)
    {
        control::sync_control_ledger(&w.common, &lock)
            .map_err(|e| (format!("publish: control ledger sync failed: {e}"), 1))?;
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
        assert_eq!(
            parse_pr_number_strict("https://github.com/org/repo/pull/42"),
            Some(42)
        );
        assert_eq!(
            parse_pr_number_strict("https://github.com/org/repo/pull/7/"),
            Some(7)
        );
        assert_eq!(
            parse_pr_number_strict("https://github.com/org/repo/pull/0"),
            None
        );
        assert_eq!(
            parse_pr_number_strict("https://github.com/org/repo/issues/7"),
            None
        );
        assert_eq!(extract_pr_url_and_number("not a url"), None);
        assert_eq!(
            extract_pr_url_and_number("https://github.com/org/repo/issues/12"),
            None
        );
        assert_eq!(
            extract_pr_url_and_number("https://github.com/org/repo/pull/0"),
            None
        );
        assert_eq!(
            extract_pr_url_and_number("Creating PR...\nhttps://github.com/org/repo/pull/99\n"),
            Some(("https://github.com/org/repo/pull/99".to_owned(), 99))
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

    #[test]
    fn sanitize_stderr_checks_secrets_before_truncation() {
        let prefix = "x".repeat(300);
        let with_late_secret = format!("{prefix} ghp_1234567890abcdefghijklmnopqrstuvwxyz1234");
        assert_eq!(sanitize_stderr(with_late_secret.as_bytes()), "<redacted>");
    }
}
