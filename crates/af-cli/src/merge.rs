use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use rustix::fs::{AtFlags, fsync, unlinkat};
use rustix::process::{Pid, getpid, getppid};
use serde_json::{Value, json};

use crate::Outcome;
use crate::control::{self, ControlState, LockError, PrMerged, PrOpened, TimedLock};
use crate::principal::{Principal, ScopeClass};
use crate::publish::{find_gh_executable, load_done_run_sha, run_cmd_bounded, sanitize_stderr};

pub const USAGE: &str = "usage: af merge --run <run> --expect <sha>\n       af merge --run <run> --observed\n\n\
     After an interrupted or uncertain request, use --observed to confirm the merge.\n\
     An OPEN pull request does not resolve an outstanding request.";

const MERGE_LOCK_TIMEOUT: Duration = Duration::from_secs(control::DEFAULT_LOCK_SECS);
const NETWORK_CMD_TIMEOUT: Duration = Duration::from_secs(20);
const REQUEST_RECEIPT: &str = "merge.request.json";
const MAX_REQUEST_RECEIPT_BYTES: u64 = 8192;
const QUEUE_PREFLIGHT_PAGE_SIZE: usize = 100;
const MAX_QUEUE_PREFLIGHT_BRANCH_BYTES: usize = 512;
const MAX_QUEUE_PREFLIGHT_CURSOR_BYTES: usize = 1024;
const QUEUE_PREFLIGHT_BATCH_SIZE: usize = 25;

type MergeError = (String, u8);

#[derive(Debug, Clone)]
pub struct MergeOpts {
    pub run: String,
    pub expect: Option<String>,
    pub observed: bool,
    controller: Option<Pid>,
}

impl MergeOpts {
    pub(crate) fn is_helper(&self) -> bool {
        self.controller.is_some()
    }
}

pub fn parse(args: &[&str]) -> Option<MergeOpts> {
    let mut run = None;
    let mut expect = None;
    let mut observed = false;
    let mut controller = None;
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
            "--internal-controller" if controller.is_none() => {
                controller = Some(Pid::from_raw(args.next()?.parse().ok()?)?);
            }
            _ => return None,
        }
    }
    if (expect.is_some() && observed) || (controller.is_some() && expect.is_none()) {
        return None;
    }
    Some(MergeOpts {
        run: run?,
        expect,
        observed,
        controller,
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
    if !opts.observed && opts.controller.is_none() {
        return supervise_merge(opts, &done_sha);
    }
    if opts.controller.is_some_and(|pid| getppid() != Some(pid)) {
        return Err(("merge: local merge controller is absent".to_owned(), 1));
    }
    let merge_lock = lock_merge(&w.common, &opts.run)?;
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
                "sha_mismatch: merge: recorded PR sha {} does not match run.done sha {}",
                sanitize_stderr(pr.sha.as_bytes()),
                sanitize_stderr(done_sha.as_bytes()),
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

    let outstanding = read_request_receipt(&merge_lock, pr)?;
    if outstanding && !opts.observed {
        return pending_merge(
            opts,
            &done_sha,
            &["confirm_pr_merged", "record_pr_merged"],
            "merge: previous merge request is unresolved; use --observed",
        );
    }
    if let Confirmation::Pending(why) = merge_and_confirm_pr(
        &w.leader,
        opts,
        pr,
        &merge_lock,
        outstanding,
        find_gh_executable,
    )? {
        return pending_merge(
            opts,
            &done_sha,
            &["confirm_pr_merged", "record_pr_merged"],
            &why,
        );
    }
    match record_pr_merged(&w.common, opts, pr, &done_sha) {
        Err((why, _)) if !opts.observed || outstanding => {
            pending_merge(opts, &done_sha, &["record_pr_merged"], &why)
        }
        result => result,
    }
}

fn supervise_merge(opts: &MergeOpts, done_sha: &str) -> Outcome {
    let exe = std::env::current_exe()
        .map_err(|e| (format!("merge: cannot locate local merge helper: {e}"), 1))?;
    let mut cmd = Command::new(exe);
    cmd.args([
        "merge",
        "--run",
        &opts.run,
        "--expect",
        done_sha,
        "--internal-controller",
        &getpid().as_raw_nonzero().to_string(),
    ])
    .stdin(Stdio::inherit());
    if let Some(pinned) = af_install::state_root::pinned_state_root() {
        cmd.env("AGENT_FLOW_STATE_ROOT", pinned);
    }
    let output = af_sandbox::supervise::output_in_new_session(cmd)
        .map_err(|e| (format!("merge: cannot run local merge helper: {e}"), 1))?;
    let _ = io::stderr().lock().write_all(&output.stderr);
    match output.status.code() {
        Some(code) => Ok((
            String::from_utf8_lossy(&output.stdout).into_owned(),
            code as u8,
        )),
        None => pending_merge(
            opts,
            done_sha,
            &["confirm_pr_merged", "record_pr_merged"],
            "merge: local merge helper terminated by a signal; remote merge status is uncertain",
        ),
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
    let done_sha = load_done_run_sha(common, &opts.run, "merge")?;

    if let Some(expected) = opts.expect.as_deref()
        && expected != done_sha
    {
        return Err((
            format!(
                "sha_mismatch: merge: expected sha {} does not match run.done sha {}",
                sanitize_stderr(expected.as_bytes()),
                sanitize_stderr(done_sha.as_bytes()),
            ),
            2,
        ));
    }

    Ok(done_sha)
}

fn read_control(common: &Path) -> Result<Option<ControlState>, MergeError> {
    control::read(common).map_err(|e| (format!("merge: cannot read control ledger: {e}"), 1))
}

fn map_control_lock_error(err: LockError) -> MergeError {
    match err {
        LockError::Busy(msg) => (format!("busy: merge: control lock: {msg}"), 3),
        LockError::Io(ioe) => (format!("merge: control lock failed: {ioe}"), 1),
    }
}

fn lock_control(common: &Path) -> Result<TimedLock, MergeError> {
    lock_control_with_timeout(common, MERGE_LOCK_TIMEOUT)
}

fn lock_merge(common: &Path, run: &str) -> Result<TimedLock, MergeError> {
    TimedLock::try_acquire(
        &common
            .join("agent-flow")
            .join("runs")
            .join(run)
            .join("merge.lock"),
        "merge",
    )
    .map_err(|err| match err {
        LockError::Busy(msg) => (format!("busy: merge: {msg}"), 3),
        LockError::Io(ioe) => (format!("merge: run merge lock failed: {ioe}"), 1),
    })
}

fn lock_control_with_timeout(common: &Path, timeout: Duration) -> Result<TimedLock, MergeError> {
    TimedLock::acquire(
        &control::control_lock_path(common),
        "merge",
        timeout,
        control::HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(map_control_lock_error)
}

fn request_receipt_error(err: impl std::fmt::Display) -> MergeError {
    (format!("merge: request receipt: {err}"), 1)
}

fn read_request_receipt(lock: &TimedLock, pr: &PrOpened) -> Result<bool, MergeError> {
    let bytes = match crate::reconcile::read_regular_in_dirfd(
        lock.dir_fd(),
        REQUEST_RECEIPT,
        MAX_REQUEST_RECEIPT_BYTES,
    ) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(request_receipt_error(err)),
    };
    let recorded: PrOpened = serde_json::from_slice(&bytes).map_err(request_receipt_error)?;
    if recorded != *pr {
        return Err(request_receipt_error(
            "recorded PR does not match pr.opened",
        ));
    }
    Ok(true)
}

fn write_request_receipt(lock: &TimedLock, pr: &PrOpened) -> Result<(), MergeError> {
    lock.verify_lock_inode().map_err(request_receipt_error)?;
    let bytes = serde_json::to_vec(pr).map_err(request_receipt_error)?;
    if bytes.len() as u64 > MAX_REQUEST_RECEIPT_BYTES {
        return Err(request_receipt_error("recorded PR exceeds size limit"));
    }
    control::write_file_in_dirfd_atomic(lock.dir_fd(), REQUEST_RECEIPT, &bytes)
        .map_err(request_receipt_error)?;
    fsync(lock.dir_fd()).map_err(request_receipt_error)
}

fn clear_request_receipt(lock: &TimedLock, pr: &PrOpened) -> Result<(), MergeError> {
    lock.verify_lock_inode().map_err(request_receipt_error)?;
    if !read_request_receipt(lock, pr)? {
        return Err(request_receipt_error("pending request disappeared"));
    }
    unlinkat(lock.dir_fd(), REQUEST_RECEIPT, AtFlags::empty()).map_err(request_receipt_error)?;
    fsync(lock.dir_fd()).map_err(request_receipt_error)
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
                "sha_mismatch: merge: recorded merged sha {} does not match run.done sha {}",
                sanitize_stderr(merged.sha.as_bytes()),
                sanitize_stderr(done_sha.as_bytes()),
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

#[derive(Debug, PartialEq, Eq)]
enum MergeRequest {
    Merged,
    Uncertain(String),
}

fn merge_and_confirm_pr(
    leader: &Path,
    opts: &MergeOpts,
    pr: &PrOpened,
    lock: &TimedLock,
    outstanding: bool,
    find_gh: impl FnOnce() -> Option<PathBuf>,
) -> Result<Confirmation, MergeError> {
    let Some(gh_bin) = find_gh() else {
        let why = "merge: `gh` executable not found in PATH".to_owned();
        return if outstanding {
            Ok(Confirmation::Pending(why))
        } else {
            Err((why, 1))
        };
    };
    if let Some(controller) = opts.controller {
        require_direct_merge_branch(&gh_bin, leader, pr)?;
        if getppid() != Some(controller) {
            return Err((
                "merge: local merge controller exited before request".to_owned(),
                1,
            ));
        }
        match request_pr_merge_under_lock(lock, pr, Command::new(&gh_bin), leader, controller)? {
            MergeRequest::Merged if getppid() == Some(controller) => {}
            MergeRequest::Merged => {
                return Ok(Confirmation::Pending(
                    "merge: local controller exited before confirmation; use --observed".to_owned(),
                ));
            }
            MergeRequest::Uncertain(why) => return Ok(Confirmation::Pending(why)),
        }
    }
    match confirm_pr_with_timeout(
        Command::new(&gh_bin),
        leader,
        &pr.url,
        &pr.sha,
        NETWORK_CMD_TIMEOUT,
    ) {
        Ok(()) => Ok(Confirmation::Confirmed),
        Err((why, _)) if !opts.observed => Ok(Confirmation::Pending(format!(
            "merge: post-merge confirmation failed: {why}"
        ))),
        Err((why, _)) if outstanding && !why.starts_with("sha_mismatch:") => {
            Ok(Confirmation::Pending(format!(
                "merge: previous merge request is unresolved: {why}"
            )))
        }
        Err(err) => Err(err),
    }
}

fn require_direct_merge_branch(
    gh_bin: &Path,
    leader: &Path,
    pr: &PrOpened,
) -> Result<(), MergeError> {
    let invalid_url = || ("merge: invalid recorded pull request URL".to_owned(), 1);
    let rest = pr
        .url
        .strip_prefix("https://")
        .or_else(|| pr.url.strip_prefix("http://"))
        .ok_or_else(invalid_url)?;
    let path = rest
        .split(['?', '#'])
        .next()
        .unwrap_or(rest)
        .trim_end_matches('/');
    let [host, owner, repo, "pull", number] = path.split('/').collect::<Vec<_>>()[..] else {
        return Err(invalid_url());
    };
    if !host.starts_with(|c: char| c.is_ascii_alphanumeric())
        || !owner.starts_with(|c: char| c.is_ascii_alphanumeric())
        || matches!(repo, "" | "." | "..")
        || [host, owner, repo].into_iter().any(|part| {
            !part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        })
        || number.parse::<u64>().ok() != Some(pr.number)
    {
        return Err(invalid_url());
    }
    let deadline = Instant::now() + NETWORK_CMD_TIMEOUT;
    let query_repository = |selection: &str, number: Option<u64>, cursor: Option<&str>| {
        let mut variables = "$owner:String!,$repo:String!".to_owned();
        if number.is_some() {
            variables.push_str(",$number:Int!");
        }
        if cursor.is_some() {
            variables.push_str(",$cursor:String!");
        }
        let query = format!(
            "query=query({variables}){{repository(owner:$owner,name:$repo){{{selection}}}}}"
        );
        let mut gh = Command::new(gh_bin);
        gh.args(["api", "--hostname", host, "graphql", "-f", &query])
            .args([
                "-f",
                &format!("owner={owner}"),
                "-f",
                &format!("repo={repo}"),
            ])
            .current_dir(leader);
        if let Some(number) = number {
            gh.args(["-F", &format!("number={number}")]);
        }
        if let Some(cursor) = cursor {
            gh.args(["-f", &format!("cursor={cursor}")]);
        }
        query_queue_policy(gh, deadline)
    };

    let read_inventory = || {
        queue_preflight_branches(|cursor| {
            let after = if cursor.is_some() {
                ",after:$cursor"
            } else {
                ""
            };
            let selection = format!(
                "refs(refPrefix:\"refs/heads/\",first:{QUEUE_PREFLIGHT_PAGE_SIZE}{after}){{totalCount pageInfo{{hasNextPage endCursor}} nodes{{name prefix}}}}"
            );
            query_repository(&selection, None, cursor)
        })
    };
    let branches = read_inventory()?;
    let ordered_branches: Vec<_> = branches.iter().collect();
    for batch in ordered_branches.chunks(QUEUE_PREFLIGHT_BATCH_SIZE) {
        let mut selection = String::new();
        for (i, branch) in batch.iter().enumerate() {
            if i > 0 {
                selection.push(' ');
            }
            write!(selection, "q{i}:mergeQueue(branch:{}){{id}}", json!(branch))
                .expect("writing to a String cannot fail");
        }
        let response = query_repository(&selection, None, None)?;
        if response.as_object().map(|queues| queues.len()) != Some(batch.len()) {
            return Err(unknown_queue_policy());
        }
        for i in 0..batch.len() {
            require_no_merge_queue(response.get(format!("q{i}")))?;
        }
    }

    if read_inventory()? != branches {
        return Err(unknown_queue_policy());
    }
    let response = query_repository(
        "pullRequest(number:$number){baseRefName mergeQueue{id}}",
        Some(pr.number),
        None,
    )?;
    let current_pr = &response["pullRequest"];
    require_no_merge_queue(current_pr.get("mergeQueue"))?;
    let base = current_pr["baseRefName"]
        .as_str()
        .ok_or_else(unknown_queue_policy)?;
    if !branches.contains(base) || Instant::now() >= deadline {
        return Err(unknown_queue_policy());
    }
    Ok(())
}

fn unknown_queue_policy() -> MergeError {
    (
        "merge: cannot verify base branch merge queue policy".to_owned(),
        1,
    )
}

fn query_queue_policy(gh: Command, deadline: Instant) -> Result<Value, MergeError> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(unknown_queue_policy());
    }
    let result = run_cmd_bounded(gh, remaining).map_err(|_| unknown_queue_policy())?;
    if !result.success() || Instant::now() >= deadline {
        return Err(unknown_queue_policy());
    }
    let mut response = af_decl::yaml::load_json(&result.stdout, "merge queue response", 0)
        .map_err(|_| unknown_queue_policy())?
        .to_json();
    if response.get("errors").is_some() {
        return Err(unknown_queue_policy());
    }
    response
        .pointer_mut("/data/repository")
        .filter(|repository| repository.is_object())
        .map(Value::take)
        .ok_or_else(unknown_queue_policy)
}

fn queue_preflight_branches(
    query_page: impl Fn(Option<&str>) -> Result<Value, MergeError>,
) -> Result<BTreeSet<String>, MergeError> {
    let mut branches = BTreeSet::new();
    let mut cursors = BTreeSet::new();
    let mut after: Option<String> = None;
    let mut total = None;
    loop {
        let repository = query_page(after.as_deref())?;
        let refs = &repository["refs"];
        let nodes = refs["nodes"].as_array().ok_or_else(unknown_queue_policy)?;
        let count = refs["totalCount"]
            .as_u64()
            .ok_or_else(unknown_queue_policy)?;
        let page = &refs["pageInfo"];
        let has_next = page["hasNextPage"]
            .as_bool()
            .ok_or_else(unknown_queue_policy)?;
        let cursor = page["endCursor"]
            .as_str()
            .ok_or_else(unknown_queue_policy)?;
        if nodes.is_empty()
            || nodes.len() > QUEUE_PREFLIGHT_PAGE_SIZE
            || count != *total.get_or_insert(count)
            || cursor.is_empty()
            || cursor.len() > MAX_QUEUE_PREFLIGHT_CURSOR_BYTES
            || !cursor.bytes().all(|b| b.is_ascii_graphic())
            || !cursors.insert(cursor.to_owned())
        {
            return Err(unknown_queue_policy());
        }
        for node in nodes {
            let name = node["name"].as_str().ok_or_else(unknown_queue_policy)?;
            if node["prefix"].as_str() != Some("refs/heads/")
                || !valid_base_branch(name)
                || !branches.insert(name.to_owned())
            {
                return Err(unknown_queue_policy());
            }
        }
        let seen = branches.len() as u64;
        if !has_next && seen == count {
            return Ok(branches);
        }
        if !has_next || seen >= count {
            return Err(unknown_queue_policy());
        }
        after = Some(cursor.to_owned());
    }
}

fn valid_base_branch(name: &str) -> bool {
    name.len() <= MAX_QUEUE_PREFLIGHT_BRANCH_BYTES
        && !name.ends_with('.')
        && !name.contains("..")
        && !name.contains("@{")
        && !name
            .bytes()
            .any(|b| b.is_ascii_control() || b" ~^:?*[\\".contains(&b))
        && name.split('/').all(|component| {
            !component.is_empty() && !component.starts_with('.') && !component.ends_with(".lock")
        })
}

fn require_no_merge_queue(queue: Option<&Value>) -> Result<(), MergeError> {
    match queue {
        Some(Value::Null) => Ok(()),
        Some(Value::Object(queue))
            if queue
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| !id.is_empty()) =>
        {
            Err(("merge: a base branch requires a merge queue".to_owned(), 2))
        }
        _ => Err(unknown_queue_policy()),
    }
}

fn named_pr_diagnostic(reason: &str) -> &str {
    if let Some((reference, message)) = reason.split_once(' ')
        && let Some((_, number)) = reference.rsplit_once('#')
        && !number.is_empty()
        && number.bytes().all(|byte| byte.is_ascii_digit())
    {
        return message;
    }
    reason
}

fn strip_ansi(raw: &[u8]) -> String {
    let lossy = String::from_utf8_lossy(raw);
    let bytes = lossy.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b {
            if bytes.get(i + 1) == Some(&b'[') {
                i += 2;
                while i < bytes.len() && (0x30..=0x3f).contains(&bytes[i]) {
                    i += 1;
                }
                while i < bytes.len() && (0x20..=0x2f).contains(&bytes[i]) {
                    i += 1;
                }
                if i < bytes.len() && (0x40..=0x7e).contains(&bytes[i]) {
                    i += 1;
                }
                continue;
            }
            if bytes.get(i + 1) == Some(&b']') {
                i += 2;
                while i < bytes.len() {
                    if bytes[i] == 0x07 {
                        i += 1;
                        break;
                    }
                    if bytes[i] == 0x1b && bytes.get(i + 1) == Some(&b'\\') {
                        i += 2;
                        break;
                    }
                    i += 1;
                }
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn strip_diagnostic_prefixes(mut line: &str) -> &str {
    loop {
        let trimmed = line.trim_start();
        if let Some(rest) = ["graphql: ", "message: ", "error: ", "x ", "✗ ", "× "]
            .iter()
            .find_map(|prefix| trimmed.strip_prefix(prefix))
        {
            line = rest;
        } else {
            return trimmed;
        }
    }
}

fn is_debug_trace_line(line: &str) -> bool {
    line.is_empty()
        || line.starts_with("warning:")
        || line.starts_with("! ")
        || line.starts_with("* ")
        || line.starts_with("> ")
        || line.starts_with("< ")
        || matches!(line, ">" | "<")
        || line.starts_with("[git ")
        || (line.starts_with('{') && line.ends_with('}'))
        || (line.starts_with('[') && line.ends_with(']'))
}

fn is_http_5xx(diagnostic: &str) -> bool {
    diagnostic
        .strip_prefix("http ")
        .or_else(|| diagnostic.strip_prefix("non-200 ok status code: "))
        .and_then(|rest| rest.split([' ', ':']).next())
        .is_some_and(|code| {
            code.len() == 3 && code.starts_with('5') && code.bytes().all(|b| b.is_ascii_digit())
        })
}

fn is_ambiguous_transport_line(diagnostic: &str) -> bool {
    is_http_5xx(diagnostic)
        || matches!(diagnostic, "eof" | "unexpected eof")
        || [
            "post ",
            "get ",
            "put ",
            "patch ",
            "delete ",
            "invalid character ",
            "unexpected end of json input",
            "json: cannot unmarshal",
            "context deadline exceeded",
            "context canceled",
            "i/o timeout",
            "dial tcp ",
            "read tcp ",
            "write tcp ",
            "tls:",
            "net/http:",
        ]
        .iter()
        .any(|prefix| diagnostic.starts_with(prefix))
}

fn is_definite_refusal_line(diagnostic: &str) -> bool {
    if let Some(status) = diagnostic
        .strip_prefix("http ")
        .or_else(|| diagnostic.strip_prefix("non-200 ok status code: "))
    {
        return matches!(status.split([' ', ':']).next(), Some("401" | "403" | "404"));
    }
    if let Some(reason) = diagnostic.strip_prefix("pull request ") {
        let reason = named_pr_diagnostic(reason);
        if [
            "has merge conflicts",
            "is not mergeable",
            "cannot be merged",
            "is still a draft",
            "is a draft",
            "is not approved",
            "is closed",
            "was not found",
            "not found",
        ]
        .iter()
        .any(|prefix| reason.starts_with(prefix))
        {
            return true;
        }
    }
    if let Some((count, review)) = diagnostic
        .strip_prefix("at least ")
        .and_then(|requirement| requirement.split_once(" approving review"))
        && count.parse::<u32>().is_ok()
        && (review.starts_with(" is required") || review.starts_with("s are required"))
    {
        return true;
    }
    matches!(
        diagnostic.trim_end_matches('.'),
        "forbidden" | "unauthenticated"
    ) || [
        "head commit does not match",
        "head sha does not match",
        "head sha mismatch",
        "head oid does not match",
        "head sha was modified",
        "head branch was modified",
        "base branch was modified",
        "merge conflict",
        "the merge commit cannot be cleanly created",
        "the base branch policy prohibits the merge",
        "the head branch is not up to date with the base branch",
        "base branch is protected",
        "head branch is protected",
        "protected branch update failed",
        "branch protection rules",
        "repository rule violations found",
        "changes must be made through the merge queue",
        "merge commits are not allowed on this repository",
        "auto merge is not allowed for this repository",
        "required status check ",
        "required status checks ",
        "required reviews ",
        "resource not accessible by integration",
        "resource not accessible by personal access token",
        "you are not authorized to merge this pull request",
        "you do not have permission to merge",
        "requires authentication",
        "authentication required",
        "bad credentials",
        "to get started with github cli, please run:",
        "you are not logged into any github hosts",
        "could not resolve to a pullrequest with the number of ",
        "could not find pull request ",
        "no pull requests found",
        "unknown flag:",
    ]
    .iter()
    .any(|prefix| diagnostic.starts_with(prefix))
}

fn is_definite_merge_refusal(raw: &[u8]) -> bool {
    let cleaned = strip_ansi(raw).to_ascii_lowercase();
    let lines: Vec<&str> = cleaned.lines().map(str::trim).collect();
    let start = lines
        .iter()
        .rposition(|line| line.starts_with("* request took "))
        .map_or(0, |idx| idx + 1);
    let mut saw_refusal = false;
    for line in &lines[start..] {
        if is_debug_trace_line(line) {
            continue;
        }
        let diagnostic = strip_diagnostic_prefixes(line);
        if is_ambiguous_transport_line(diagnostic) {
            return false;
        }
        if is_definite_refusal_line(diagnostic) {
            saw_refusal = true;
        }
    }
    saw_refusal
}

fn request_pr_merge_under_lock(
    lock: &TimedLock,
    pr: &PrOpened,
    gh: Command,
    leader: &Path,
    controller: Pid,
) -> Result<MergeRequest, MergeError> {
    write_request_receipt(lock, pr)?;
    let result = request_pr_merge_with_timeout(
        gh,
        leader,
        &pr.url,
        &pr.sha,
        NETWORK_CMD_TIMEOUT,
        controller,
    );
    if result.is_err() {
        clear_request_receipt(lock, pr)?;
    }
    result
}

fn request_pr_merge_with_timeout(
    mut gh: Command,
    leader: &Path,
    pr_url: &str,
    done_sha: &str,
    timeout: Duration,
    controller: Pid,
) -> Result<MergeRequest, MergeError> {
    gh.args([
        "pr",
        "merge",
        pr_url,
        "--merge",
        "--match-head-commit",
        done_sha,
    ])
    .env("GIT_TERMINAL_PROMPT", "0")
    .env("GH_PROMPT_DISABLED", "1")
    .current_dir(leader);
    let limits = af_sandbox::supervise::Limits {
        timeout,
        grace: Duration::ZERO,
        output_limit: 2 * 1024 * 1024,
    };
    use af_sandbox::supervise::ParentRun;
    let outcome = match af_sandbox::supervise::run_for_parent(gh, limits, controller) {
        ParentRun::NotStarted(None) => {
            return Err((
                "merge: local controller exited before gh pr merge started".to_owned(),
                1,
            ));
        }
        ParentRun::NotStarted(Some(error)) => {
            return Err((format!("merge: failed to invoke gh pr merge: {error}"), 1));
        }
        ParentRun::Started(Err(error)) => {
            return Ok(MergeRequest::Uncertain(format!(
                "merge: gh pr merge supervision failed ({error}); remote merge status is uncertain"
            )));
        }
        ParentRun::Started(Ok(outcome)) => outcome,
    };
    classify_merge_outcome(outcome, timeout)
}

fn classify_merge_outcome(
    out: af_sandbox::supervise::Outcome,
    timeout: Duration,
) -> Result<MergeRequest, MergeError> {
    let incomplete =
        out.unreaped || out.escaped || out.output_truncated || out.leftover_output_pipes;
    if !incomplete
        && out.exit_code.is_some_and(|code| code != 0)
        && is_definite_merge_refusal(&out.stderr)
    {
        let detail = sanitize_stderr(&out.stderr);
        return Err((
            format!("sha_mismatch: merge: gh pr merge rejected: {detail}"),
            2,
        ));
    }
    match out {
        out if out.interrupted => Ok(MergeRequest::Uncertain(
            "merge: local controller interrupted; remote merge status is uncertain".to_owned(),
        )),
        out if out.timed_out => Ok(MergeRequest::Uncertain(format!(
            "merge: gh pr merge timed out after {}s; remote merge status is uncertain",
            timeout.as_secs()
        ))),
        out if out.exit_code.is_none() => Ok(MergeRequest::Uncertain(
            "merge: gh pr merge terminated by a signal; remote merge status is uncertain"
                .to_owned(),
        )),
        _ if incomplete => Ok(MergeRequest::Uncertain(
            "merge: gh pr merge cleanup or output pipe incomplete; remote merge status is uncertain"
                .to_owned(),
        )),
        out if out.exit_code == Some(0) => Ok(MergeRequest::Merged),
        out => {
            let detail = sanitize_stderr(&out.stderr);
            Ok(MergeRequest::Uncertain(format!(
                "merge: gh pr merge ended with an ambiguous transport error; remote merge status is uncertain: {detail}"
            )))
        }
    }
}

fn confirm_pr_with_timeout(
    mut gh: Command,
    leader: &Path,
    pr_url: &str,
    done_sha: &str,
    timeout: Duration,
) -> Result<(), MergeError> {
    gh.args(["pr", "view", pr_url, "--json", "state,headRefOid"])
        .current_dir(leader);
    let out = run_cmd_bounded(gh, timeout)
        .map_err(|e| (format!("failed to invoke gh pr view: {e}"), 1))?;
    if out.timed_out {
        return Err(("gh pr view timed out".to_owned(), 1));
    }
    if !out.success() {
        return Err((
            format!("gh pr view failed: {}", sanitize_stderr(&out.stderr)),
            1,
        ));
    }

    let view: Value = serde_json::from_slice(&out.stdout)
        .map_err(|e| (format!("invalid JSON from gh pr view: {e}"), 1))?;
    let Some(state) = view["state"].as_str() else {
        return Err(("invalid JSON from gh pr view: missing state".to_owned(), 1));
    };
    if state != "MERGED" {
        let state = sanitize_stderr(state.as_bytes());
        return Err((format!("PR is not merged (state is {state:?})"), 2));
    }
    let head = view["headRefOid"].as_str().ok_or_else(|| {
        (
            "invalid JSON from gh pr view: expected a string headRefOid".to_owned(),
            1,
        )
    })?;
    if head != done_sha {
        let head = sanitize_stderr(head.as_bytes());
        let done_sha = sanitize_stderr(done_sha.as_bytes());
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
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    const ID: &str = "0192f3a4-5b6c-7000-8000-000000000001";
    const SHA: &str = "1383c43534ff222bf50c273a1b904d6844ada828";

    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_test_dir(prefix: &str) -> PathBuf {
        let n = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("{prefix}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn in_isolated_supervisor(test: &str) -> bool {
        const FIXTURE: &str = "AF_MERGE_SUPERVISOR_TEST";
        if std::env::var(FIXTURE).as_deref() == Ok(test) {
            return true;
        }
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test])
            .env(FIXTURE, test)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        false
    }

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

    #[test]
    fn control_lock_deadline_is_60s() {
        assert_eq!(MERGE_LOCK_TIMEOUT, Duration::from_secs(60));
    }

    #[test]
    fn control_lock_error_maps_busy_to_3_and_io_to_1() {
        let (busy_why, busy_code) = map_control_lock_error(LockError::Busy("held".to_owned()));
        assert_eq!(busy_code, 3);
        assert!(busy_why.starts_with("busy:"));

        let (io_why, io_code) = map_control_lock_error(LockError::Io(io::Error::other("disk")));
        assert_eq!(io_code, 1);
        assert!(io_why.contains("control lock failed"));
    }

    #[test]
    fn lock_control_distinguishes_held_timeout_from_io_error() {
        let held_common = temp_test_dir("af-merge-lock-held");
        let _held = lock_control(&held_common).unwrap();
        let (why_busy, code_busy) =
            lock_control_with_timeout(&held_common, Duration::from_millis(100))
                .err()
                .unwrap();
        assert_eq!(code_busy, 3);
        assert!(why_busy.starts_with("busy:"), "{why_busy}");
        drop(_held);
        let _ = std::fs::remove_dir_all(&held_common);

        let bad_common = temp_test_dir("af-merge-lock-io");
        std::fs::write(bad_common.join("agent-flow"), b"not-a-dir").unwrap();
        let (why_io, code_io) = lock_control_with_timeout(&bad_common, Duration::from_millis(100))
            .err()
            .unwrap();
        assert_eq!(code_io, 1);
        assert!(why_io.contains("control lock failed"), "{why_io}");
        let _ = std::fs::remove_dir_all(&bad_common);
    }

    #[test]
    fn lock_merge_refuses_parallel_active_merge_for_same_run() {
        let common = temp_test_dir("af-merge-lock-run");
        let first = lock_merge(&common, ID).unwrap();
        let (why, code) = lock_merge(&common, ID).err().unwrap();
        assert_eq!(code, 3);
        assert!(why.starts_with("busy:"));
        let another = "0192f3a4-5b6c-7000-8000-000000000002";
        assert!(lock_merge(&common, another).is_ok());
        drop(first);
        assert!(lock_merge(&common, ID).is_ok());
        let _ = std::fs::remove_dir_all(&common);
    }

    #[test]
    fn request_pr_merge_distinguishes_refusal_timeout_ambiguity_and_spawn() {
        if !in_isolated_supervisor(
            "merge::tests::request_pr_merge_distinguishes_refusal_timeout_ambiguity_and_spawn",
        ) {
            return;
        }
        let dir = temp_test_dir("af-merge-req");

        let mut refuse_cmd = Command::new("sh");
        refuse_cmd.args(["-c", "echo 'head commit does not match' >&2; exit 1"]);
        let (why_refuse, code_refuse) = request_pr_merge_with_timeout(
            refuse_cmd,
            &dir,
            "https://github.com/example/repo/pull/42",
            SHA,
            Duration::from_secs(5),
            getppid().unwrap(),
        )
        .unwrap_err();
        assert_eq!(code_refuse, 2);
        assert!(why_refuse.starts_with("sha_mismatch:"), "{why_refuse}");

        let mut timeout_cmd = Command::new("sh");
        timeout_cmd.args([
            "-c",
            "while :; do printf 'merge progress\n'; printf 'merge diagnostic\n' >&2; sleep 0.02; done",
        ]);
        let timeout_started = Instant::now();
        let timeout_res = request_pr_merge_with_timeout(
            timeout_cmd,
            &dir,
            "https://github.com/example/repo/pull/42",
            SHA,
            Duration::from_millis(100),
            getppid().unwrap(),
        )
        .unwrap();
        assert!(timeout_started.elapsed() < Duration::from_secs(5));
        match timeout_res {
            MergeRequest::Uncertain(why) => assert!(why.contains("timed out"), "{why}"),
            MergeRequest::Merged => panic!("expected uncertain merge outcome on timeout"),
        }

        let mut ambig_cmd = Command::new("sh");
        ambig_cmd.args([
            "-c",
            "echo 'Post https://api.github.com: context deadline exceeded' >&2; exit 1",
        ]);
        let ambig_res = request_pr_merge_with_timeout(
            ambig_cmd,
            &dir,
            "https://github.com/example/repo/pull/42",
            SHA,
            Duration::from_secs(5),
            getppid().unwrap(),
        )
        .unwrap();
        match ambig_res {
            MergeRequest::Uncertain(why) => assert!(why.contains("ambiguous"), "{why}"),
            MergeRequest::Merged => panic!("expected uncertain merge outcome on ambiguous stderr"),
        }

        let missing_cmd = Command::new("/nonexistent/af-merge-missing-gh");
        let (why_spawn, code_spawn) = request_pr_merge_with_timeout(
            missing_cmd,
            &dir,
            "https://github.com/example/repo/pull/42",
            SHA,
            Duration::from_secs(5),
            getppid().unwrap(),
        )
        .unwrap_err();
        assert_eq!(code_spawn, 1);
        assert!(
            why_spawn.contains("failed to invoke gh pr merge"),
            "{why_spawn}"
        );

        let pr = PrOpened {
            run: ID.to_owned(),
            sha: SHA.to_owned(),
            url: "https://github.com/example/repo/pull/42".to_owned(),
            number: 42,
        };
        let lock = lock_merge(&dir, ID).unwrap();
        write_request_receipt(&lock, &pr).unwrap();
        let another_head = PrOpened {
            sha: "0123456789abcdef0123456789abcdef01234567".to_owned(),
            ..pr.clone()
        };
        assert!(clear_request_receipt(&lock, &another_head).is_err());
        assert!(read_request_receipt(&lock, &pr).unwrap());
        clear_request_receipt(&lock, &pr).unwrap();

        let mut command = Command::new("sh");
        command.args(["-c", "touch gh-started"]);
        let (why, code) =
            request_pr_merge_under_lock(&lock, &pr, command, &dir, getpid()).unwrap_err();
        assert_eq!(code, 1);
        assert!(why.contains("before gh pr merge started"), "{why}");
        assert!(!read_request_receipt(&lock, &pr).unwrap());
        assert!(!dir.join("gh-started").exists());

        drop(lock);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn normal_refusal_requires_complete_evidence_after_controller_stop() {
        let mut outcome = af_sandbox::supervise::Outcome {
            interrupted: true,
            exit_code: Some(1),
            stderr: b"head commit does not match\n".to_vec(),
            ..Default::default()
        };
        let (_, code) = classify_merge_outcome(outcome.clone(), NETWORK_CMD_TIMEOUT).unwrap_err();
        assert_eq!(code, 2);
        outcome.leftover_output_pipes = true;
        assert!(matches!(
            classify_merge_outcome(outcome.clone(), NETWORK_CMD_TIMEOUT),
            Ok(MergeRequest::Uncertain(_))
        ));
        outcome.leftover_output_pipes = false;
        outcome.exit_code = None;
        outcome.signal = Some(9);
        assert!(matches!(
            classify_merge_outcome(outcome, NETWORK_CMD_TIMEOUT),
            Ok(MergeRequest::Uncertain(_))
        ));
    }

    #[test]
    fn confirm_pr_distinguishes_open_refusal_sha_mismatch_and_io_errors() {
        let dir = temp_test_dir("af-merge-view");

        let mut open_cmd = Command::new("sh");
        open_cmd.args([
            "-c",
            &format!("printf '{{\"state\":\"OPEN\",\"headRefOid\":\"{SHA}\"}}'"),
        ]);
        let (why_open, code_open) = confirm_pr_with_timeout(
            open_cmd,
            &dir,
            "https://github.com/example/repo/pull/42",
            SHA,
            Duration::from_secs(5),
        )
        .unwrap_err();
        assert_eq!(code_open, 2);
        assert!(why_open.contains("PR is not merged"), "{why_open}");

        let mut mismatch_cmd = Command::new("sh");
        mismatch_cmd.args([
            "-c",
            "printf '{\"state\":\"MERGED\",\"headRefOid\":\"0000000000000000000000000000000000000000\"}'",
        ]);
        let (why_mismatch, code_mismatch) = confirm_pr_with_timeout(
            mismatch_cmd,
            &dir,
            "https://github.com/example/repo/pull/42",
            SHA,
            Duration::from_secs(5),
        )
        .unwrap_err();
        assert_eq!(code_mismatch, 2);
        assert!(why_mismatch.starts_with("sha_mismatch:"), "{why_mismatch}");

        let mut ok_cmd = Command::new("sh");
        ok_cmd.args([
            "-c",
            &format!("printf '{{\"state\":\"MERGED\",\"headRefOid\":\"{SHA}\"}}'"),
        ]);
        confirm_pr_with_timeout(
            ok_cmd,
            &dir,
            "https://github.com/example/repo/pull/42",
            SHA,
            Duration::from_secs(5),
        )
        .unwrap();

        let mut missing_state_cmd = Command::new("sh");
        missing_state_cmd.args(["-c", &format!("printf '{{\"headRefOid\":\"{SHA}\"}}'")]);
        let (_, code_missing_state) = confirm_pr_with_timeout(
            missing_state_cmd,
            &dir,
            "https://github.com/example/repo/pull/42",
            SHA,
            Duration::from_secs(5),
        )
        .unwrap_err();
        assert_eq!(code_missing_state, 1);

        let mut invalid_cmd = Command::new("sh");
        invalid_cmd.args(["-c", "printf 'not-json'"]);
        let (_, code_invalid) = confirm_pr_with_timeout(
            invalid_cmd,
            &dir,
            "https://github.com/example/repo/pull/42",
            SHA,
            Duration::from_secs(5),
        )
        .unwrap_err();
        assert_eq!(code_invalid, 1);

        let mut timeout_cmd = Command::new("sh");
        timeout_cmd.args(["-c", "sleep 2"]);
        let (why_timeout, code_timeout) = confirm_pr_with_timeout(
            timeout_cmd,
            &dir,
            "https://github.com/example/repo/pull/42",
            SHA,
            Duration::from_millis(100),
        )
        .unwrap_err();
        assert_eq!(code_timeout, 1);
        assert!(why_timeout.contains("timed out"), "{why_timeout}");

        let mut fail_cmd = Command::new("sh");
        fail_cmd.args(["-c", "echo 'network error' >&2; exit 1"]);
        let (_, code_fail) = confirm_pr_with_timeout(
            fail_cmd,
            &dir,
            "https://github.com/example/repo/pull/42",
            SHA,
            Duration::from_secs(5),
        )
        .unwrap_err();
        assert_eq!(code_fail, 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn request_pr_merge_treats_post_launch_failures_as_uncertain() {
        if !in_isolated_supervisor(
            "merge::tests::request_pr_merge_treats_post_launch_failures_as_uncertain",
        ) {
            return;
        }
        let dir = temp_test_dir("af-merge-uncertain");
        for (script, message) in [
            (
                "echo 'head commit does not match' >&2; kill -KILL $$",
                "signal",
            ),
            (
                "echo 'Post https://api.github.com/graphql: unexpected EOF' >&2; exit 1",
                "unexpected EOF",
            ),
            (
                "echo 'Post https://api.github.com/graphql: read tcp 10.0.0.1:443: connection reset by peer' >&2; exit 1",
                "connection reset by peer",
            ),
            ("echo 'HTTP 502: Bad Gateway' >&2; exit 1", "HTTP 502"),
            (
                "printf '%s\\n' 'HTTP 503: Service Unavailable' 'Forbidden' >&2; exit 1",
                "HTTP 503",
            ),
            (
                "echo \"invalid character '<' looking for beginning of value\" >&2; exit 1",
                "invalid character",
            ),
            ("echo 'unexpected end of JSON input' >&2; exit 2", "JSON"),
            (
                "echo 'json: cannot unmarshal object' >&2; exit 1",
                "unmarshal",
            ),
            ("echo 'EOF' >&2; exit 1", "EOF"),
            (
                "printf '%s\\n' '* Request at 2026-11-23' '< HTTP/2.0 503 Service Unavailable' '< ' 'Forbidden' '* Request took 512ms' 'HTTP 503: Service Unavailable' >&2; exit 1",
                "HTTP 503",
            ),
            (
                "printf '%s\\n' '* Request at 2026-11-23' '< HTTP/2.0 200 OK' '< ' '<html>Forbidden</html>' '* Request took 123ms' \"invalid character '<' looking for beginning of value\" >&2; exit 1",
                "invalid character",
            ),
            (
                "printf '\\033[0;31mHTTP 503: Service Unavailable\\033[0m\\nForbidden\\n' >&2; exit 1",
                "HTTP 503",
            ),
            ("exit 1", "ambiguous transport error"),
            ("exit 4", "ambiguous transport error"),
            ("sleep 2 & exit 0", "pipe"),
        ] {
            let mut gh = Command::new("sh");
            gh.args(["-c", script]);
            let result = request_pr_merge_with_timeout(
                gh,
                &dir,
                "https://github.com/example/repo/pull/42",
                SHA,
                Duration::from_secs(5),
                getppid().unwrap(),
            );
            assert!(
                matches!(&result, Ok(MergeRequest::Uncertain(why)) if why.contains(message)),
                "{result:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn request_pr_merge_distinguishes_clear_refusal_reasons() {
        if !in_isolated_supervisor(
            "merge::tests::request_pr_merge_distinguishes_clear_refusal_reasons",
        ) {
            return;
        }
        let dir = temp_test_dir("af-merge-refusal");
        for (exit_code, stderr) in [
            (1, "head commit does not match"),
            (
                1,
                "GraphQL: Head branch was modified. Review and try the merge again. (mergePullRequest)",
            ),
            (
                1,
                "Warning: merge queue enabled\nGraphQL: Head branch was modified. Review and try the merge again. (mergePullRequest)",
            ),
            (
                1,
                "GraphQL: Head sha was modified. Review and try the merge again. (mergePullRequest)",
            ),
            (
                1,
                "X Pull request example/repo#42 is not mergeable: the base branch policy prohibits the merge.",
            ),
            (
                1,
                "GraphQL: Pull Request is not mergeable (mergePullRequest)",
            ),
            (
                1,
                "GraphQL: Pull request is still a draft (mergePullRequest)",
            ),
            (
                1,
                "GraphQL: Resource not accessible by integration (mergePullRequest)",
            ),
            (1, "You are not authorized to merge this pull request"),
            (
                4,
                "To get started with GitHub CLI, please run:  gh auth login",
            ),
            (
                1,
                "You are not logged into any GitHub hosts. To log in, run: gh auth login",
            ),
            (1, "unknown flag: --match-head-commit"),
            (
                1,
                "GraphQL: Could not resolve to a PullRequest with the number of 42.",
            ),
            (
                1,
                "GraphQL: Required status check \"timeout-test\" is expected. (mergePullRequest)",
            ),
            (
                1,
                "GraphQL: Required status check \"service unavailable\" is expected. (mergePullRequest)",
            ),
            (
                1,
                "! The merge strategy for main is set by the merge queue\nGraphQL: Auto merge is not allowed for this repository (enablePullRequestAutoMerge)",
            ),
            (
                1,
                "GraphQL: Merge commits are not allowed on this repository. (mergePullRequest)",
            ),
            (
                1,
                "GraphQL: Repository rule violations found\nRequired status check \"service unavailable\" is expected.",
            ),
            (1, "Required status check \"HTTP 503\" is expected."),
            (1, "HTTP 403: Forbidden (https://api.github.com/graphql)"),
            (1, "GraphQL: Merge conflict (mergePullRequest)"),
            (
                1,
                "GraphQL: Pull Request has merge conflicts (mergePullRequest)",
            ),
            (1, "Pull request example/repo#42 has merge conflicts"),
            (1, "GraphQL: At least 1 approving review is required."),
            (
                1,
                "could not resolve to a PullRequest with the number of 42",
            ),
            (
                1,
                "\x1b[0;31mX\x1b[0m Pull request example/repo#42 is not mergeable: the base branch policy prohibits the merge.",
            ),
            (
                1,
                "\x1b[0;31m✗\x1b[0m Pull request \x1b]8;;https://github.com/example/repo/pull/42\x1b\\example/repo#42\x1b]8;;\x1b\\ is not mergeable",
            ),
            (
                1,
                "\x1b[0;31mX\x1b[0m \x1b[1mGraphQL: Required status check \"service unavailable\" is expected.\x1b[0m",
            ),
            (
                1,
                "GraphQL: Changes must be made through the merge queue (mergePullRequest)",
            ),
            (
                1,
                "\x1b[0;33m!\x1b[0m The merge strategy for main is set by the merge queue\n\x1b[0;31mGraphQL:\x1b[0m Changes must be made through the merge queue (mergePullRequest)",
            ),
            (
                1,
                "* Request at 2026-11-23 09:00:00\n> POST /graphql HTTP/1.1\n< HTTP/2.0 200 OK\n{\"data\":{\"mergePullRequest\":null}}\n* Request took 142ms\n\x1b[0;31mGraphQL:\x1b[0m Changes must be made through the merge queue (mergePullRequest)",
            ),
            (
                1,
                "* Request at 2026-11-23 09:00:00\n> POST /graphql HTTP/1.1\n< HTTP/2.0 200 OK\n{\"data\":{\"mergePullRequest\":null}}\nGraphQL: Head branch was modified. Review and try the merge again. (mergePullRequest)",
            ),
            (
                1,
                "[git remote -v]\nGraphQL: Changes must be made through the merge queue (mergePullRequest)",
            ),
        ] {
            let mut gh = Command::new("sh");
            gh.args([
                "-c",
                "if [ -n \"$1\" ]; then printf '%s\n' \"$1\" >&2; fi; exit \"$2\"",
                "gh",
                stderr,
                &exit_code.to_string(),
            ]);
            let (why, code) = request_pr_merge_with_timeout(
                gh,
                &dir,
                "https://github.com/example/repo/pull/42",
                SHA,
                Duration::from_secs(5),
                getppid().unwrap(),
            )
            .unwrap_err();
            assert_eq!(code, 2, "{stderr} -> {why}");
            assert!(why.starts_with("sha_mismatch:"), "{stderr} -> {why}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn confirm_pr_rejects_merged_response_without_string_head() {
        let dir = temp_test_dir("af-merge-view-malformed");
        for response in [
            r#"{"state":"MERGED"}"#,
            r#"{"state":"MERGED","headRefOid":42}"#,
        ] {
            let mut gh = Command::new("sh");
            gh.args(["-c", "printf '%s' \"$1\"", "gh", response]);
            let (why, code) = confirm_pr_with_timeout(
                gh,
                &dir,
                "https://github.com/example/repo/pull/42",
                SHA,
                Duration::from_secs(5),
            )
            .unwrap_err();
            assert_eq!(code, 1);
            assert!(why.contains("headRefOid"), "{why}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn confirm_pr_redacts_credentials_in_unexpected_fields() {
        let dir = temp_test_dir("af-merge-view-redact");
        for response in [
            r#"{"state":"https://user:secret_tok@github.com","headRefOid":"irrelevant"}"#,
            r#"{"state":"MERGED","headRefOid":"http://user:secret_tok@github.com"}"#,
        ] {
            let mut gh = Command::new("sh");
            gh.args(["-c", "printf '%s' \"$1\"", "gh", response]);
            let (why, code) = confirm_pr_with_timeout(
                gh,
                &dir,
                "https://github.com/example/repo/pull/42",
                SHA,
                Duration::from_secs(5),
            )
            .unwrap_err();
            assert_eq!(code, 2);
            assert!(why.contains("<redacted>"));
            assert!(!why.contains("secret_tok"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_checks_later_inventory_pages_before_requesting_a_merge() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_test_dir("af-merge-queue-pages");
        let gh = dir.join("gh");
        let pr = PrOpened {
            run: ID.to_owned(),
            sha: SHA.to_owned(),
            url: "https://github.com/example/repo/pull/42".to_owned(),
            number: 42,
        };
        let refs = |names: Vec<String>, has_next: bool, cursor: Value| {
            json!({"data": {"repository": {"refs": {
                "totalCount": 101,
                "pageInfo": {"hasNextPage": has_next, "endCursor": cursor},
                "nodes": names.iter().map(|name| {
                    json!({"name": name, "prefix": "refs/heads/"})
                }).collect::<Vec<_>>()
            }}}})
        };
        std::fs::write(
            dir.join("first.json"),
            refs(
                std::iter::once("main".to_owned())
                    .chain((0..99).map(|i| format!("topic/{i:02}")))
                    .collect(),
                true,
                json!("page-1"),
            )
            .to_string(),
        )
        .unwrap();
        let queues: serde_json::Map<_, _> =
            (0..25).map(|i| (format!("q{i}"), Value::Null)).collect();
        std::fs::write(
            dir.join("batch.json"),
            json!({"data": {"repository": queues}}).to_string(),
        )
        .unwrap();
        std::fs::write(
            &gh,
            r#"#!/bin/sh
printf '%s\n' "$*" >> calls
case "$*" in
    'api '*refs*'cursor=page-1')
        if grep -q 'mergeQueue(branch:' calls; then cat recheck.json; else cat second.json; fi ;;
    'api '*refs*'cursor='*) exit 1 ;;
    'api '*refs*) cat first.json ;;
    'api '*pullRequest*) printf '%s' '{"data":{"repository":{"pullRequest":{"baseRefName":"main","mergeQueue":null}}}}' ;;
    'api '*'q0:mergeQueue(branch:"topic/99"){id}}} -f owner=example -f repo=repo') cat last-queue.json ;;
    'api '*mergeQueue*) cat batch.json ;;
    *) exit 1 ;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        for (cursor, queue, rechecked_branch, expected, calls) in [
            (json!("page-2"), Value::Null, "topic/99", Ok(()), 10),
            (
                json!("page-2"),
                json!({"id": "fixture-queue"}),
                "topic/99",
                Err(("merge: a base branch requires a merge queue".to_owned(), 2)),
                7,
            ),
            (
                json!(42),
                Value::Null,
                "topic/99",
                Err(unknown_queue_policy()),
                2,
            ),
            (
                json!("page-1"),
                Value::Null,
                "topic/99",
                Err(unknown_queue_policy()),
                2,
            ),
            (
                json!("page-2"),
                Value::Null,
                "topic/new",
                Err(unknown_queue_policy()),
                9,
            ),
        ] {
            std::fs::write(
                dir.join("second.json"),
                refs(vec!["topic/99".to_owned()], false, cursor).to_string(),
            )
            .unwrap();
            std::fs::write(
                dir.join("recheck.json"),
                refs(vec![rechecked_branch.to_owned()], false, json!("page-2")).to_string(),
            )
            .unwrap();
            std::fs::write(
                dir.join("last-queue.json"),
                json!({"data": {"repository": {"q0": queue}}}).to_string(),
            )
            .unwrap();
            std::fs::write(dir.join("calls"), "").unwrap();
            assert_eq!(require_direct_merge_branch(&gh, &dir, &pr), expected);
            assert_eq!(
                std::fs::read_to_string(dir.join("calls"))
                    .unwrap()
                    .lines()
                    .count(),
                calls,
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_uses_recorded_url_after_origin_is_removed() {
        if !in_isolated_supervisor("merge::tests::merge_uses_recorded_url_after_origin_is_removed")
        {
            return;
        }
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_test_dir("af-merge-no-origin");
        for args in [
            &["init", "-q"][..],
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/example/repo.git",
            ][..],
            &["remote", "remove", "origin"][..],
        ] {
            assert!(
                Command::new("git")
                    .args(args)
                    .current_dir(&dir)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        let pr = PrOpened {
            run: ID.to_owned(),
            sha: SHA.to_owned(),
            url: "https://github.com/example/.github/pull/42".to_owned(),
            number: 42,
        };
        let gh = dir.join("gh");
        let merge_call = format!("pr merge {} --merge --match-head-commit {SHA}", pr.url);
        let view_call = format!("pr view {} --json state,headRefOid", pr.url);
        let script = format!(
            r#"#!/bin/sh
printf '%s\n' "$*" >> "$0.calls"
case "$*" in
    'api --hostname github.com graphql '*refs*'-f owner=example -f repo=.github') printf '%s' '{{"data":{{"repository":{{"refs":{{"totalCount":1,"pageInfo":{{"hasNextPage":false,"endCursor":"fixture-cursor"}},"nodes":[{{"name":"main","prefix":"refs/heads/"}}]}}}}}}}}' ;;
    'api --hostname github.com graphql '*mergeQueue*'-f owner=example -f repo=.github') printf '%s' '{{"data":{{"repository":{{"q0":null}}}}}}' ;;
    'api --hostname github.com graphql '*pullRequest*'-f owner=example -f repo=.github -F number=42') printf '%s' '{{"data":{{"repository":{{"pullRequest":{{"baseRefName":"main","mergeQueue":null}}}}}}}}' ;;
    '{merge_call}') exit 0 ;;
    '{view_call}') printf '%s' '{{"state":"MERGED","headRefOid":"{SHA}"}}' ;;
    *) exit 1 ;;
esac
"#
        );
        std::fs::write(&gh, script).unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let calls = dir.join("gh.calls");
        for repo in [".", "..", ".github%2frepo", "@repo", "repo=name"] {
            let invalid = PrOpened {
                run: pr.run.clone(),
                sha: pr.sha.clone(),
                url: format!("https://github.com/example/{repo}/pull/42"),
                number: pr.number,
            };
            assert_eq!(
                require_direct_merge_branch(&gh, &dir, &invalid).unwrap_err(),
                ("merge: invalid recorded pull request URL".to_owned(), 1),
                "{repo}"
            );
            assert!(!calls.exists(), "{repo}");
        }
        std::fs::create_dir_all(dir.join("agent-flow/runs").join(ID)).unwrap();
        let lock = lock_merge(&dir, ID).unwrap();
        for (mut opts, expected_calls) in [
            (
                parse(&["--run", ID, "--observed"]).unwrap(),
                format!("{view_call}\n"),
            ),
            (
                parse(&["--run", ID, "--expect", SHA]).unwrap(),
                format!("{merge_call}\n{view_call}\n"),
            ),
        ] {
            std::fs::write(&calls, "").unwrap();
            if !opts.observed {
                opts.controller = getppid();
            }
            assert!(matches!(
                merge_and_confirm_pr(&dir, &opts, &pr, &lock, false, || Some(gh.clone())),
                Ok(Confirmation::Confirmed)
            ));
            let calls = std::fs::read_to_string(&calls).unwrap();
            if !opts.observed {
                let mut lines = calls.lines();
                for selection in ["refs(", "mergeQueue(branch:", "refs(", "pullRequest("] {
                    let preflight = lines.next().unwrap();
                    assert!(preflight.starts_with("api --hostname github.com graphql "));
                    assert!(preflight.contains(selection));
                }
                assert_eq!(
                    lines.collect::<Vec<_>>(),
                    expected_calls.lines().collect::<Vec<_>>()
                );
            } else {
                assert_eq!(calls, expected_calls);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pending_merge_returns_exit_4_with_recovery_json() {
        let opts = MergeOpts {
            run: ID.to_owned(),
            expect: Some(SHA.to_owned()),
            observed: false,
            controller: None,
        };
        let (out, code) = pending_merge(
            &opts,
            SHA,
            &["confirm_pr_merged", "record_pr_merged"],
            "merge: gh pr merge timed out after 20s",
        )
        .unwrap();
        assert_eq!(code, 4);
        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            parsed,
            json!({
                "run": ID,
                "sha": SHA,
                "confirmed": false,
                "pending": ["confirm_pr_merged", "record_pr_merged"],
                "recovery": [format!("af merge --run {ID} --observed")],
            })
        );
    }

    fn seed_pr_opened(common: &Path, run_id: &str, sha: &str) -> PrOpened {
        let lock = lock_control(common).unwrap();
        let pr = PrOpened {
            run: run_id.to_owned(),
            sha: sha.to_owned(),
            url: format!("https://github.com/example/repo/pull/{}", run_id.len()),
            number: 42,
        };
        control::append_under_lock(
            common,
            &lock,
            "pr.opened",
            json!({
                "run": pr.run,
                "sha": pr.sha,
                "url": pr.url,
                "number": pr.number,
            }),
        )
        .unwrap();
        pr
    }

    fn pr_merged_records_for_run(common: &Path, run_id: &str) -> Vec<PrMerged> {
        control::read(common)
            .unwrap()
            .unwrap_or_default()
            .records
            .into_iter()
            .filter_map(|rec| match rec.payload {
                control::ControlPayload::PrMerged(m) if m.run == run_id => Some(m),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn record_pr_merged_writes_exactly_one_record_and_prevents_duplicates() {
        let common = temp_test_dir("af-merge-record-single");
        let pr1 = seed_pr_opened(&common, ID, SHA);
        assert!(pr_merged_records_for_run(&common, ID).is_empty());

        let active_opts = MergeOpts {
            run: ID.to_owned(),
            expect: Some(SHA.to_owned()),
            observed: false,
            controller: None,
        };
        let (out1, code1) = record_pr_merged(&common, &active_opts, &pr1, SHA).unwrap();
        assert_eq!(code1, 0);
        assert_eq!(
            serde_json::from_str::<Value>(&out1).unwrap(),
            json!({"run": ID, "sha": SHA, "observed": false})
        );
        assert_eq!(
            pr_merged_records_for_run(&common, ID),
            vec![PrMerged {
                run: ID.to_owned(),
                sha: SHA.to_owned(),
                observed: false,
            }]
        );

        let before = control::read(&common).unwrap().unwrap();
        let obs_opts = MergeOpts {
            run: ID.to_owned(),
            expect: None,
            observed: true,
            controller: None,
        };
        for dup_opts in [&obs_opts, &active_opts] {
            let (out_dup, code_dup) = record_pr_merged(&common, dup_opts, &pr1, SHA).unwrap();
            assert_eq!(code_dup, 0);
            assert_eq!(
                serde_json::from_str::<Value>(&out_dup).unwrap(),
                json!({"run": ID, "sha": SHA, "observed": false, "already_merged": true})
            );
        }
        let after = control::read(&common).unwrap().unwrap();
        assert_eq!(after.records.len(), before.records.len());
        assert_eq!(after.raw_bytes.len(), before.raw_bytes.len());
        assert_eq!(pr_merged_records_for_run(&common, ID).len(), 1);

        let (why_mismatch, code_mismatch) = record_pr_merged(
            &common,
            &obs_opts,
            &pr1,
            "0000000000000000000000000000000000000000",
        )
        .unwrap_err();
        assert_eq!(code_mismatch, 2);
        assert!(why_mismatch.starts_with("sha_mismatch:"), "{why_mismatch}");
        assert_eq!(pr_merged_records_for_run(&common, ID).len(), 1);

        let id2 = "0192f3a4-5b6c-7000-8000-000000000002";
        let pr2 = seed_pr_opened(&common, id2, SHA);
        let obs2_opts = MergeOpts {
            run: id2.to_owned(),
            expect: None,
            observed: true,
            controller: None,
        };
        let active2_opts = MergeOpts {
            run: id2.to_owned(),
            expect: Some(SHA.to_owned()),
            observed: false,
            controller: None,
        };
        let (out2, code2) = record_pr_merged(&common, &obs2_opts, &pr2, SHA).unwrap();
        assert_eq!(code2, 0);
        assert_eq!(
            serde_json::from_str::<Value>(&out2).unwrap(),
            json!({"run": id2, "sha": SHA, "observed": true})
        );
        for dup2_opts in [&active2_opts, &obs2_opts] {
            let (out2_dup, code2_dup) = record_pr_merged(&common, dup2_opts, &pr2, SHA).unwrap();
            assert_eq!(code2_dup, 0);
            assert_eq!(
                serde_json::from_str::<Value>(&out2_dup).unwrap(),
                json!({"run": id2, "sha": SHA, "observed": true, "already_merged": true})
            );
        }
        assert_eq!(
            pr_merged_records_for_run(&common, id2),
            vec![PrMerged {
                run: id2.to_owned(),
                sha: SHA.to_owned(),
                observed: true,
            }]
        );
        assert_eq!(pr_merged_records_for_run(&common, ID).len(), 1);

        let _ = std::fs::remove_dir_all(&common);
    }

    #[test]
    fn record_pr_merged_concurrent_callers_append_only_one_record() {
        use std::sync::{Arc, Barrier};

        let common = Arc::new(temp_test_dir("af-merge-record-concurrent"));
        let pr = seed_pr_opened(&common, ID, SHA);
        let barrier = Arc::new(Barrier::new(2));

        let c1 = Arc::clone(&common);
        let b1 = Arc::clone(&barrier);
        let p1 = pr.clone();
        let t1 = std::thread::spawn(move || {
            let opts = MergeOpts {
                run: ID.to_owned(),
                expect: Some(SHA.to_owned()),
                observed: false,
                controller: None,
            };
            b1.wait();
            record_pr_merged(&c1, &opts, &p1, SHA).unwrap()
        });

        let c2 = Arc::clone(&common);
        let b2 = Arc::clone(&barrier);
        let p2 = pr.clone();
        let t2 = std::thread::spawn(move || {
            let opts = MergeOpts {
                run: ID.to_owned(),
                expect: None,
                observed: true,
                controller: None,
            };
            b2.wait();
            record_pr_merged(&c2, &opts, &p2, SHA).unwrap()
        });

        let (out1, code1) = t1.join().unwrap();
        let (out2, code2) = t2.join().unwrap();
        assert_eq!(code1, 0);
        assert_eq!(code2, 0);
        let v1: Value = serde_json::from_str(&out1).unwrap();
        let v2: Value = serde_json::from_str(&out2).unwrap();
        let already_count = [v1.get("already_merged"), v2.get("already_merged")]
            .into_iter()
            .filter(|val| val == &Some(&json!(true)))
            .count();
        assert_eq!(already_count, 1, "{v1} / {v2}");

        let recs = pr_merged_records_for_run(&common, ID);
        assert_eq!(recs.len(), 1, "{recs:?}");
        assert_eq!(recs[0].run, ID);
        assert_eq!(recs[0].sha, SHA);

        let _ = std::fs::remove_dir_all(&*common);
    }
}
