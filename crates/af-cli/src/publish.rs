//! `af publish --run <id> [--base <branch>] [--draft]` — K20 PR publisher
//! (CONTRACTS.md §3.8, §2.2 `pr.opened`, Design Change #62).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use af_core::record::Payload;
use serde_json::{Value, json};

use crate::Outcome;
use crate::control::{self, TimedLock};
use crate::store::RunDir;

const PUBLISH_LOCK_TIMEOUT: Duration = Duration::from_secs(90);
const GH_PREFLIGHT_TIMEOUT: Duration = Duration::from_secs(15);
const NETWORK_CMD_TIMEOUT: Duration = Duration::from_secs(20);
const PIPE_DRAIN_GRACE: Duration = Duration::from_millis(500);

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

/// Resolve hermetic `git` from installed `kit.json` `toolchain.git` when present (#168 m7).
pub(crate) fn resolve_git_bin(leader: &Path, common: &Path) -> PathBuf {
    let layout = af_install::kitjson::Layout::new(leader, common);
    if let af_install::kitjson::Installed::Present(rec) = af_install::kitjson::read(&layout)
        && let Some(p) = rec.toolchain_path("git")
        && p.is_file()
    {
        return p;
    }
    PathBuf::from("git")
}

pub(crate) struct CmdOutput {
    pub(crate) exit_code: Option<i32>,
    pub(crate) timed_out: bool,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
}

impl CmdOutput {
    pub(crate) fn success(&self) -> bool {
        self.exit_code == Some(0)
    }
}

#[derive(Debug)]
pub(crate) enum CmdRunError {
    Spawn(String),
    Wait(String),
}

impl std::fmt::Display for CmdRunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CmdRunError::Spawn(msg) | CmdRunError::Wait(msg) => f.write_str(msg),
        }
    }
}

fn capture_cmd_pipe(
    pipe: impl Read + Send + 'static,
) -> std::io::Result<mpsc::Receiver<std::io::Result<Vec<u8>>>> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new().spawn(move || {
        let max_output = 2 * 1024 * 1024;
        let mut buf = Vec::new();
        let result = pipe
            .take(max_output + 1)
            .read_to_end(&mut buf)
            .and_then(|n| {
                if n as u64 > max_output {
                    Err(std::io::Error::other("output limit exceeded"))
                } else {
                    Ok(buf)
                }
            });
        let _ = tx.send(result);
    })?;
    Ok(rx)
}

fn receive_cmd_pipe(
    pipe: mpsc::Receiver<std::io::Result<Vec<u8>>>,
) -> Result<Vec<u8>, CmdRunError> {
    pipe.recv_timeout(PIPE_DRAIN_GRACE)
        .map_err(|e| CmdRunError::Wait(format!("command output pipe: {e}")))?
        .map_err(|e| CmdRunError::Wait(format!("command output pipe: {e}")))
}

/// Run an external git/gh command non-interactively in its own process group (`process_group(0)`).
/// On timeout, terminates the entire process group via `killpg`, reaps the direct child, and
/// waits at most `PIPE_DRAIN_GRACE` for pipe readers so grandchildren holding pipes can never
/// hang `publish` or `publish.lock` (#168 M2, #167 M8).
pub(crate) fn run_cmd_bounded(
    mut cmd: Command,
    timeout: Duration,
) -> Result<CmdOutput, CmdRunError> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.env("GIT_TERMINAL_PROMPT", "0")
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| CmdRunError::Spawn(e.to_string()))?;
    let child_pid = child.id();
    let pipes = capture_cmd_pipe(child.stdout.take().expect("piped stdout")).and_then(|stdout| {
        capture_cmd_pipe(child.stderr.take().expect("piped stderr")).map(|stderr| (stdout, stderr))
    });
    let (out_rx, err_rx) = match pipes {
        Ok(pipes) => pipes,
        Err(e) => {
            af_sandbox::supervise::kill_pgrp(child_pid);
            let _ = child.kill();
            let _ = child.wait();
            return Err(CmdRunError::Wait(format!("command output pipe: {e}")));
        }
    };

    let deadline = Instant::now() + timeout;
    let exit_code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) => {
                if Instant::now() >= deadline {
                    af_sandbox::supervise::kill_pgrp(child_pid);
                    let _ = child.kill();
                    let _ = child.wait();
                    return Ok(CmdOutput {
                        exit_code: None,
                        timed_out: true,
                        stdout: Vec::new(),
                        stderr: Vec::new(),
                    });
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                af_sandbox::supervise::kill_pgrp(child_pid);
                let _ = child.kill();
                let _ = child.wait();
                return Err(CmdRunError::Wait(e.to_string()));
            }
        }
    };

    Ok(CmdOutput {
        exit_code,
        timed_out: false,
        stdout: receive_cmd_pipe(out_rx)?,
        stderr: receive_cmd_pipe(err_rx)?,
    })
}

pub(crate) fn find_gh_executable() -> Option<PathBuf> {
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

fn default_base_branch(git_bin: &Path, leader: &Path) -> String {
    let mut cmd = Command::new(git_bin);
    cmd.args(["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
        .current_dir(leader);
    if let Ok(out) = run_cmd_bounded(cmd, Duration::from_secs(10))
        && out.success()
    {
        let raw = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if let Some(stripped) = raw.strip_prefix("origin/")
            && !stripped.is_empty()
        {
            return stripped.to_owned();
        }
    }
    let mut cmd = Command::new(git_bin);
    cmd.args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(leader);
    if let Ok(out) = run_cmd_bounded(cmd, Duration::from_secs(10))
        && out.success()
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

fn looks_like_remote_url(url: &str) -> bool {
    let t = url.trim();
    t.starts_with("http://")
        || t.starts_with("https://")
        || t.starts_with("ssh://")
        || t.starts_with("git@")
        || t.contains("github.com")
}

/// Resolve the single push target slug for `origin`. Rejects ambiguous multiple push URLs
/// and unparseable remote URLs rather than falling back to a mismatched fetch URL (#167 M7).
pub(crate) fn resolve_origin_push_slug(
    git_bin: &Path,
    leader: &Path,
) -> Result<Option<String>, (String, u8)> {
    let mut cmd = Command::new(git_bin);
    cmd.args(["remote", "get-url", "--push", "--all", "origin"])
        .current_dir(leader);
    let out = run_cmd_bounded(cmd, Duration::from_secs(10))
        .map_err(|e| (format!("publish: cannot inspect origin push URL: {e}"), 1))?;
    if !out.success() {
        return Err((
            format!(
                "publish: origin remote is not configured: {}",
                sanitize_stderr(&out.stderr)
            ),
            1,
        ));
    }
    let urls: Vec<&str> = std::str::from_utf8(&out.stdout)
        .unwrap_or("")
        .lines()
        .collect();
    let Some(first) = urls.first().copied() else {
        return Err(("publish: origin remote has no push URL".to_owned(), 1));
    };
    if urls.len() > 1 {
        let reason = if urls.iter().any(|url| *url != first) {
            "multiple distinct push URLs"
        } else {
            "duplicate push URLs"
        };
        return Err((
            format!("publish: origin has {reason} (ambiguous PR target)"),
            1,
        ));
    }
    if first.trim().is_empty() {
        Err(("publish: origin remote has no push URL".to_owned(), 1))
    } else if let Some(slug) = parse_github_repo_slug(first) {
        Ok(Some(slug))
    } else if first.starts_with("file://") {
        let mut check = Command::new(git_bin);
        check
            .args(["ls-remote", "--quiet", "--", first, "HEAD"])
            .env("GIT_ALLOW_PROTOCOL", "file")
            .current_dir(leader);
        if run_cmd_bounded(check, Duration::from_secs(10)).is_ok_and(|out| out.success()) {
            Ok(None)
        } else {
            Err((
                "publish: origin file URL is not a local Git repository".to_owned(),
                1,
            ))
        }
    } else if looks_like_remote_url(first) {
        Err((
            "publish: cannot parse GitHub owner/repo from origin push URL".to_owned(),
            1,
        ))
    } else if leader.join(first).is_dir() {
        Ok(None)
    } else {
        Err((
            "publish: origin push path is not an existing directory".to_owned(),
            1,
        ))
    }
}

/// Extract a valid `http(s)://.../pull/<positive-number>` URL and PR number from output.
/// Rejects non-pull URLs and `/pull/0`. When `expected_slug` is `Some("owner/repo")`,
/// also verifies the URL belongs to `github.com/<owner>/<repo>/pull/<num>` (#157 m3, #167 M7).
fn extract_pr_url_and_number(text: &str, expected_slug: Option<&str>) -> Option<(String, u64)> {
    for line in text.lines() {
        for tok in line.split_whitespace() {
            let trimmed = tok.trim_end_matches([',', ';', ')', ']']);
            if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
                continue;
            }
            if let Some(num) = parse_pr_number_strict(trimmed) {
                if let Some(slug) = expected_slug
                    && !pr_url_matches_slug(trimmed, slug)
                {
                    continue;
                }
                return Some((trimmed.to_owned(), num));
            }
        }
    }
    None
}

fn pr_url_matches_slug(url: &str, expected_slug: &str) -> bool {
    let rest = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("http://github.com/"));
    let Some(after_host) = rest else {
        return false;
    };
    let Some((repo_part, _)) = after_host.split_once("/pull/") else {
        return false;
    };
    repo_part.eq_ignore_ascii_case(expected_slug)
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
pub(crate) fn sanitize_stderr(raw: &[u8]) -> String {
    let full = String::from_utf8_lossy(raw);
    let has_url_userinfo = full.split("://").skip(1).any(|tail| {
        tail.split(|c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#'))
            .next()
            .is_some_and(|authority| authority.contains('@'))
    });
    if has_url_userinfo || af_core::secret::secret_shaped(&full).is_some() {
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
/// `headRefName == branch`, `baseRefName == base`, non-empty `headRefOid == sha`,
/// explicit positive `number` matching the `/pull/<num>` URL, and (when `repo_slug`
/// is known) matching host/owner/repo and `headRepositoryOwner.login` (#167 M7, #168 m8).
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
        "url,number,headRefName,baseRefName,headRefOid,headRepositoryOwner",
    ])
    .current_dir(leader);
    if let Some(slug) = repo_slug {
        cmd.args(["--repo", slug]);
    }
    let out = run_cmd_bounded(cmd, GH_PREFLIGHT_TIMEOUT).ok()?;
    if !out.success() {
        return None;
    }
    let expected_owner = repo_slug.and_then(|s| s.split('/').next());
    let items = serde_json::from_slice::<Vec<Value>>(&out.stdout).ok()?;
    for item in items {
        if item.get("headRefName").and_then(Value::as_str) != Some(branch) {
            continue;
        }
        if item.get("baseRefName").and_then(Value::as_str) != Some(base) {
            continue;
        }
        let Some(oid) = item.get("headRefOid").and_then(Value::as_str) else {
            continue;
        };
        if oid.is_empty() || oid != sha {
            continue;
        }
        let Some(json_num) = item.get("number").and_then(Value::as_u64) else {
            continue;
        };
        if json_num == 0 {
            continue;
        }
        if let Some(exp_owner) = expected_owner
            && let Some(head_owner) = item.get("headRepositoryOwner").and_then(|o| {
                o.get("login")
                    .and_then(Value::as_str)
                    .or_else(|| o.as_str())
            })
            && !head_owner.eq_ignore_ascii_case(exp_owner)
        {
            continue;
        }
        let Some(url_raw) = item.get("url").and_then(Value::as_str) else {
            continue;
        };
        let Some((url, url_num)) = extract_pr_url_and_number(url_raw, repo_slug) else {
            continue;
        };
        if json_num != url_num {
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
    if crate::principal::is_in_scope(Some(&w.common), Some(&opts.run)) {
        return Err((
            "publish: cannot run from inside an execution scope".to_owned(),
            2,
        ));
    }
    let run_dir = RunDir::open(&w.common, &opts.run)
        .map_err(|e| crate::lifecycle::open_error(&w.common, &opts.run, &e))?;
    let bytes = run_dir
        .read_ledger()
        .map_err(|e| (format!("publish: cannot read ledger: {e}"), 1))?;
    let read = af_core::ledger::read(&bytes, &opts.run);
    if read.error.is_some() {
        return Err(("publish: run ledger is corrupt or unreadable".to_owned(), 1));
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

    let _pub_lock = TimedLock::acquire(
        &publish_lock_path(&w.common),
        "publish",
        PUBLISH_LOCK_TIMEOUT,
        control::HolderKillPolicy::Never,
    )
    .map_err(|e| (format!("publish: publish lock failed: {e}"), 3))?;

    let branch = format!("af/{}", opts.run);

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

    let git_bin = resolve_git_bin(&w.leader, &w.common);
    let repo_slug = resolve_origin_push_slug(&git_bin, &w.leader)?;

    let gh_bin = find_gh_executable()
        .ok_or_else(|| ("publish: `gh` executable not found in PATH".to_owned(), 1))?;
    let mut auth_cmd = Command::new(&gh_bin);
    auth_cmd.args(["auth", "status"]).current_dir(&w.leader);
    let auth_out = run_cmd_bounded(auth_cmd, GH_PREFLIGHT_TIMEOUT)
        .map_err(|e| (format!("publish: failed to invoke gh auth status: {e}"), 1))?;
    if auth_out.timed_out {
        return Err(("publish: gh auth status timed out".to_owned(), 1));
    }
    if !auth_out.success() {
        return Err((
            format!(
                "publish: gh auth status failed: {}",
                sanitize_stderr(&auth_out.stderr)
            ),
            1,
        ));
    }

    let refspec = format!("{sha}:refs/heads/{branch}");
    let mut push_cmd = Command::new(&git_bin);
    push_cmd
        .args(["push", "origin", &refspec])
        .current_dir(&w.leader);
    let push = run_cmd_bounded(push_cmd, NETWORK_CMD_TIMEOUT)
        .map_err(|e| (format!("publish: failed to run git push: {e}"), 1))?;
    if push.timed_out {
        return Err(("publish: git push timed out".to_owned(), 1));
    }
    if !push.success() {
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
        .unwrap_or_else(|| default_base_branch(&git_bin, &w.leader));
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
    let (url, number) = if gh_out.success() {
        let stdout_text = String::from_utf8_lossy(&gh_out.stdout);
        extract_pr_url_and_number(&stdout_text, repo_slug.as_deref()).ok_or_else(|| {
            (
                "publish: gh pr create did not return a valid PR URL matching target repository"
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
        assert_eq!(extract_pr_url_and_number("not a url", None), None);
        assert_eq!(
            extract_pr_url_and_number("https://github.com/org/repo/issues/12", None),
            None
        );
        assert_eq!(
            extract_pr_url_and_number("https://github.com/org/repo/pull/0", None),
            None
        );
        assert_eq!(
            extract_pr_url_and_number(
                "Creating PR...\nhttps://github.com/org/repo/pull/99\n",
                Some("org/repo")
            ),
            Some(("https://github.com/org/repo/pull/99".to_owned(), 99))
        );
        assert_eq!(
            extract_pr_url_and_number("https://github.com/other/repo/pull/99\n", Some("org/repo")),
            None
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

    #[test]
    fn sanitize_stderr_redacts_url_userinfo() {
        for scheme in ["http", "https"] {
            let stderr = format!(
                "fatal: failed to access '{scheme}://user:secret_tok@github.com/example/repo.git'"
            );
            assert_eq!(sanitize_stderr(stderr.as_bytes()), "<redacted>");
        }
    }
}
