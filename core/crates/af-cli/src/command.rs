//! Bounded, synchronous internal actions. Never wraps whole-continue retries.
use super::*;
use af_core::record::{ActionRef, CommandActionKind, CommandApplied, CommandResult};
use serde::{Deserialize, Serialize};
use std::io::Read;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    schema: u8,
    command_id: String,
    expected: ActionRef,
    action: Action,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Approve { token: String },
    Takeover {},
}

impl Action {
    fn kind(&self) -> CommandActionKind {
        match self {
            Self::Approve { .. } => CommandActionKind::Approve,
            Self::Takeover {} => CommandActionKind::Takeover,
        }
    }
}

fn answer(state: &str, reason: &str, code: u8) -> Outcome {
    Ok((line(&json!({"state": state, "reason": reason})), code))
}

fn applied(receipt: &CommandApplied, bind: bool) -> Outcome {
    let mut text = line(&json!({"state": "applied", "receipt": receipt}));
    if bind
        && let CommandResult::Takeover {
            attempt,
            nonce_digest,
        } = &receipt.result
    {
        text.push_str(&format!("next_command: af continue --worktree int-{}\nbinding_takeover: {attempt}:{nonce_digest}\n",
                               receipt.expected.run));
        text.push_str(&format!("continue_receipt: {}\n", json!({"schema": 1, "verb": "continue", "exit": 0,
            "run": receipt.expected.run, "command_id": receipt.command_id, "payload_digest": receipt.payload_digest})));
    }
    Ok((text, 0))
}

fn digest(value: &impl Serialize) -> String {
    af_core::ledger::sha256_hex(&af_core::ledger::canonical(
        &serde_json::to_value(value).expect("serializes"),
    ))
}

fn hex_digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn ref_digest(action: &ActionRef) -> String {
    digest(
        &json!({"run": action.run, "head": action.head, "invocation": action.invocation,
                  "attempt": action.attempt, "kind": action.kind}),
    )
}

fn reference(run: &str, read: &af_core::Read, kind: CommandActionKind) -> ActionRef {
    let invocation = read
        .ledger
        .records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::NodeEntered(n) => Some(n.invocation.clone()),
            Payload::EdgeTaken(e) => Some(e.to_invocation.clone()),
            _ => None,
        });
    let mut action = ActionRef {
        run: run.to_owned(),
        head: read.ledger.tail_hash().to_owned(),
        invocation,
        attempt: latest_attempt(&read.ledger.records).map_or(0, |(_, a)| a),
        kind,
        input_digest: String::new(),
    };
    action.input_digest = ref_digest(&action);
    action
}

/// Check the receipt against actual contiguous effects and their prior head.
fn receipt_valid(read: &af_core::Read, row: &Record, receipt: &CommandApplied, run: &str) -> bool {
    let records = &read.ledger.records;
    if receipt.expected.run != run
        || !crate::is_uuidv7(&receipt.command_id)
        || !hex_digest(&receipt.payload_digest)
        || !hex_digest(&receipt.expected.head)
        || receipt.expected.input_digest != ref_digest(&receipt.expected)
        || !matches!(receipt.principal.as_str(), "human" | "harness" | "ci")
    {
        return false;
    }
    let count = match receipt.result {
        CommandResult::Approval { .. } => 1,
        CommandResult::Takeover { .. } => 2,
    };
    if row.seq <= count || receipt.effects != (row.seq - count..row.seq).collect::<Vec<_>>() {
        return false;
    }
    let first = (row.seq - count - 1) as usize;
    if first == 0
        || records
            .get(first - 1)
            .is_none_or(|r| r.hash != receipt.expected.head)
    {
        return false;
    }
    let prior = af_core::Read {
        ledger: af_core::ledger::Ledger {
            records: records[..first].to_vec(),
        },
        error: None,
    };
    if reference(run, &prior, receipt.expected.kind) != receipt.expected {
        return false;
    }
    match (&receipt.result, &records[first].payload) {
        (CommandResult::Approval { ack_seq }, Payload::ApprovalLeaderDriftAck(ack)) => {
            receipt.expected.kind == CommandActionKind::Approve
                && *ack_seq == receipt.effects[0]
                && serde_json::to_value(&ack.authorized_by)
                    .ok()
                    .is_some_and(|v| v["kind"] == receipt.principal)
                && project::latest_report(&prior.ledger.records).is_some_and(|(seq, digest)| {
                    seq == ack.observation_seq && digest == ack.report_digest
                })
        }
        (CommandResult::Approval { ack_seq }, Payload::ApprovalRevisionCapAck(ack)) => {
            receipt.expected.kind == CommandActionKind::Approve
                && *ack_seq == receipt.effects[0]
                && serde_json::to_value(&ack.authorized_by)
                    .ok()
                    .is_some_and(|v| v["kind"] == receipt.principal)
                && af_core::next::fold(&prior.ledger.records)
                    .revision_ack_due()
                    .is_some_and(|(count, digest)| {
                        count == ack.revision_count && digest == ack.delta_digest
                    })
        }
        (
            CommandResult::Takeover {
                attempt,
                nonce_digest,
            },
            Payload::AttemptReserved(reserved),
        ) => {
            receipt.expected.kind == CommandActionKind::Takeover
                && receipt.expected.attempt.checked_add(1) == Some(*attempt)
                && reserved.attempt == *attempt
                && reserved.cause == af_core::record::AttemptCause::Takeover
                && reserved.supersedes_attempt == Some(receipt.expected.attempt)
                && reserved.principal.as_deref() == Some(receipt.principal.as_str())
                && *nonce_digest == af_core::ledger::sha256_hex(reserved.nonce.as_bytes())
                && matches!(&records[first+1].payload, Payload::CostCall(call)
                    if call.attempt == Some(*attempt) && call.kind == af_core::record::CostKind::Host)
                && records[first].attempt == Some(*attempt)
                && records[first + 1].attempt == Some(*attempt)
                && records[first].task.as_deref() == Some(reserved.task.as_str())
                && records[first + 1].task == records[first].task
        }
        _ => false,
    }
}

fn lookup(
    dir: &RunDir,
    lock: &RunLock,
    read: &af_core::Read,
    run: &str,
    id: &str,
    payload: Option<&str>,
) -> Option<Outcome> {
    let matches: Vec<_> = read
        .ledger
        .records
        .iter()
        .filter_map(|r| match &r.payload {
            Payload::CommandApplied(c) if c.command_id == id => Some((r, c)),
            _ => None,
        })
        .collect();
    if matches.is_empty() {
        return None;
    }
    if matches.len() != 1 || !receipt_valid(read, matches[0].0, matches[0].1, run) {
        return Some(answer(
            "unknown",
            "invalid or duplicated command receipt; inspect the run",
            1,
        ));
    }
    let receipt = matches[0].1;
    if payload.is_some_and(|digest| digest != receipt.payload_digest) {
        return Some(answer(
            "conflict",
            "command ID already names a different payload",
            2,
        ));
    }
    if dir.confirm_durable(lock).is_err() {
        return Some(answer(
            "unknown",
            "receipt visible but ledger durability is unconfirmed",
            1,
        ));
    }
    Some(applied(receipt, payload.is_some()))
}

/// Bind hints are checked against the durable action, not self-report labels.
pub(super) fn binding_receipt(records: &[Record], run: &str, marker: &str) -> bool {
    let Ok(value) = serde_json::from_str::<Value>(marker) else {
        return false;
    };
    if value["schema"] != 1
        || value["verb"] != "continue"
        || value["exit"] != 0
        || value["run"] != run
    {
        return false;
    }
    let Some(id) = value["command_id"].as_str() else {
        return false;
    };
    let read = af_core::Read {
        ledger: af_core::ledger::Ledger {
            records: records.to_vec(),
        },
        error: None,
    };
    let found: Vec<_> = records
        .iter()
        .filter_map(|r| match &r.payload {
            Payload::CommandApplied(c) if c.command_id == id => Some((r, c)),
            _ => None,
        })
        .collect();
    found.len() == 1
        && found[0].1.expected.kind == CommandActionKind::Takeover
        && value["payload_digest"] == found[0].1.payload_digest
        && receipt_valid(&read, found[0].0, found[0].1, run)
}

fn load_request(path: &str) -> Result<Request, (String, u8)> {
    let mut source: Box<dyn Read> = if path == "-" {
        Box::new(std::io::stdin())
    } else {
        Box::new(std::fs::File::open(path).map_err(|e| (format!("cannot read command: {e}"), 2))?)
    };
    let mut bytes = Vec::new();
    source
        .by_ref()
        .take(32_769)
        .read_to_end(&mut bytes)
        .map_err(|e| (format!("cannot read command: {e}"), 2))?;
    if bytes.len() > 32_768 {
        return Err(("command exceeds 32 KiB".to_owned(), 2));
    }
    let request: Request =
        serde_json::from_slice(&bytes).map_err(|_| ("invalid command schema".to_owned(), 2))?;
    if request.schema != 1
        || !crate::is_uuidv7(&request.command_id)
        || !crate::is_uuidv7(&request.expected.run)
        || !hex_digest(&request.expected.head)
        || !hex_digest(&request.expected.input_digest)
        || request.expected.kind != request.action.kind()
        || matches!(&request.action, Action::Approve { token } if token.len() != 64
            || !token.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
    {
        return Err((
            "invalid command identity, action or token shape".to_owned(),
            2,
        ));
    }
    Ok(request)
}

pub(super) fn run(w: &Where, opts: &ContinueOpts) -> Outcome {
    match run_inner(w, opts) {
        Err((reason, 1)) => answer("unknown", &reason, 1),
        result => result,
    }
}

fn run_inner(w: &Where, opts: &ContinueOpts) -> Outcome {
    let request = opts.command.as_deref().map(load_request).transpose()?;
    let views = runsel::all(&w.leader, &w.common);
    let run = resolve(w, &views, &opts.select, true)?.expect("required");
    refuse_foreign(w, &views, &run)?;
    let dir = open_run(&w.common, &run)?;
    let lock = crate::scope::lock_run_bounded(&dir, &run)?;
    let read = read_records(&dir)?;
    if read.error.is_some() {
        return answer("unknown", "ledger unreadable; no action attempted", 1);
    }
    if let Some(id) = &opts.resolve_command {
        return lookup(&dir, &lock, &read, &run, id, None)
            .unwrap_or_else(|| answer("not_started", "no command receipt in this run", 0));
    }
    if let Some(kind) = &opts.inspect_action {
        let kind = if kind == "approve" {
            CommandActionKind::Approve
        } else {
            CommandActionKind::Takeover
        };
        return Ok((line(&json!({"action": reference(&run, &read, kind)})), 0));
    }
    let request = request.expect("one command mode");
    let payload_digest = digest(&request);
    if let Some(result) = lookup(
        &dir,
        &lock,
        &read,
        &run,
        &request.command_id,
        Some(&payload_digest),
    ) {
        return result;
    }
    if request.expected.input_digest != ref_digest(&request.expected) {
        return answer("rejected", "invalid action reference digest", 2);
    }
    if request.expected.run != run {
        return answer("rejected", "request names a different run", 2);
    }
    if pinned_kit(&read.ledger.records).is_some_and(|v| v != VERSION) {
        return answer("rejected", "run belongs to a different kit version", 2);
    }
    if let Err(reason) = crate::judge_rules::judge_rules_compat(&read.ledger.records) {
        return answer(
            "rejected",
            &format!("run belongs to incompatible judge_rules (pre-observe): {reason}"),
            2,
        );
    }
    if matches!(request.action, Action::Takeover {}) && opts.select.worktree.is_none() {
        return answer("rejected", "takeover requires --worktree", 2);
    }
    if reference(&run, &read, request.action.kind()) != request.expected
        || runsel::ended(&read.ledger.records)
    {
        return answer(
            "superseded",
            "original action changed; no observation or next action attempted",
            2,
        );
    }
    if let Err((msg, code)) = crate::scope::check_not_held(&w.common, &run) {
        return answer(if code == 2 { "rejected" } else { "unknown" }, &msg, code);
    }
    if crate::scope::is_run_paused(&read.ledger.records) {
        return answer("rejected", &format!("run_not_live: run {run} is paused"), 2);
    }
    drop(lock);
    // Reuse canonical fresh observations/collection, but launch no new action.
    let observation = ContinueOpts {
        select: Select {
            run: Some(run.clone()),
            worktree: opts.select.worktree.clone(),
        },
        observe_only: true,
        ..ContinueOpts::default()
    };
    if let Err((_, code)) = continue_cmd(&observation) {
        return if code == 2 {
            answer("rejected", "fresh observation rejected the request", 2)
        } else {
            answer(
                "unknown",
                "fresh observation failed; no command action attempted",
                1,
            )
        };
    }
    let fresh = open_run(&w.common, &run)?;
    // Deterministic T3 race seam: the fixture replaces the runtime after
    // collection/open, before the lock and canonical identity recheck.
    if let Some(path) = std::env::var_os("AF_TEST_COMMAND_BARRIER") {
        let path = PathBuf::from(path);
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path.join("ready"))
            .map_err(|e| (format!("command test barrier: {e}"), 1))?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !path.join("release").exists() {
            if std::time::Instant::now() >= deadline {
                return answer("unknown", "command test barrier timed out", 1);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    let lock = crate::scope::lock_run_bounded(&fresh, &run)?;
    // Waiting for the lock is another replacement window. Reopen once more
    // after acquiring it instead of comparing only two stale handles.
    let canonical = open_run(&w.common, &run)?;
    if !dir
        .same_directory(&fresh)
        .map_err(|e| (format!("run identity: {e}"), 1))?
        || !fresh
            .same_directory(&canonical)
            .map_err(|e| (format!("run identity: {e}"), 1))?
    {
        return answer(
            "rejected",
            "runtime_replaced during observation; no action applied",
            2,
        );
    }
    let dir = fresh;
    let read = read_records(&dir)?;
    if read.error.is_some() {
        return answer("unknown", "ledger unreadable after observation", 1);
    }
    if let Some(result) = lookup(
        &dir,
        &lock,
        &read,
        &run,
        &request.command_id,
        Some(&payload_digest),
    ) {
        return result;
    }
    // CONTRACTS.md §6.5: check `abort.intent` immediately under `run.lock` before applying a new action.
    if let Err((msg, code)) = crate::scope::check_intent_under_lock(&dir, &w.common, &run, &lock) {
        return answer(if code == 2 { "superseded" } else { "unknown" }, &msg, code);
    }
    if pinned_kit(&read.ledger.records).is_some_and(|v| v != VERSION) {
        return answer("rejected", "run belongs to a different kit version", 2);
    }
    if let Err(reason) = crate::judge_rules::judge_rules_compat(&read.ledger.records) {
        return answer(
            "rejected",
            &format!("run belongs to incompatible judge_rules (post-lock): {reason}"),
            2,
        );
    }
    if let Err((msg, code)) = crate::scope::check_not_held(&w.common, &run) {
        return answer(if code == 2 { "rejected" } else { "unknown" }, &msg, code);
    }
    if crate::scope::is_run_paused(&read.ledger.records) {
        return answer("rejected", &format!("run_not_live: run {run} is paused"), 2);
    }
    if reference(&run, &read, request.action.kind()) != request.expected
        || runsel::ended(&read.ledger.records)
    {
        return answer(
            "superseded",
            "original action changed; no next action attempted",
            2,
        );
    }
    let principal = principal::of_run_scoped(Some(&w.common), Some(&run), &read.ledger.records);
    let next = read.ledger.records.len() as u64 + 1;
    let mut batch = Vec::new();
    let result = match request.action {
        Action::Approve { token } => {
            if principal::is_in_scope(Some(&w.common), Some(&run)) {
                return answer(
                    "rejected",
                    "approval cannot be executed from inside an execution scope",
                    2,
                );
            }
            let fold = af_core::next::fold(&read.ledger.records);
            if let Some((count, digest)) = fold.revision_ack_due() {
                if !matches!(principal, Principal::Human | Principal::Harness)
                    || !secret(&dir).is_some_and(|s| {
                        af_core::token::revision_cap_matches(&s, &run, count, &digest, &token)
                    })
                {
                    return answer(
                        "rejected",
                        "approval token or current principal is invalid",
                        2,
                    );
                }
                batch.push(rec("approval.revision_cap_ack", json!({"authorized_by": principal.authorized_by(),
                    "recorded_by": principal::recorded_by_agent(), "revision_count": count, "delta_digest": digest}), None, None));
            } else {
                let Some((seq, digest)) = project::latest_report(&read.ledger.records) else {
                    return answer("rejected", "no current approval report", 2);
                };
                if principal != Principal::Human
                    || fold.decide() != Decision::Blocked(Blocked::LeaderStatusDrift)
                    || !secret(&dir).is_some_and(|s| {
                        af_core::token::approval_matches(&s, &run, &digest, &token)
                    })
                {
                    return answer(
                        "rejected",
                        "approval token or current principal is invalid",
                        2,
                    );
                }
                batch.push(rec("approval.leader_drift_ack", json!({"authorized_by": principal.authorized_by(),
                    "recorded_by": principal::recorded_by_agent(), "observation_seq": seq, "report_digest": digest}), None, None));
            }
            CommandResult::Approval { ack_seq: next }
        }
        Action::Takeover {} => {
            if principal == Principal::Worker || principal::is_in_scope(Some(&w.common), Some(&run))
            {
                return answer(
                    "rejected",
                    "takeover cannot be executed from inside an execution scope",
                    2,
                );
            }
            if opts.select.worktree.is_none() {
                return answer("rejected", "takeover requires --worktree", 2);
            }
            if super::owner_resume_uncollected(&w.common, &w.leader, &run, &read.ledger.records) {
                return answer(
                    "superseded",
                    "the owner session was resumed after observation; no action applied",
                    2,
                );
            }
            let Some((task, attempt)) = latest_attempt(&read.ledger.records) else {
                return answer("rejected", "no current attempt", 2);
            };
            let nonce = start::nonce().map_err(|e| (format!("random: {e}"), 1))?;
            let rotated = attempt
                .checked_add(1)
                .ok_or_else(|| ("attempt overflow".to_owned(), 2))?;
            batch.push(rec(
                "attempt.reserved",
                json!({"task": task, "attempt": rotated, "nonce": nonce,
                "cause": "takeover", "supersedes_attempt": attempt, "principal": principal.kind(),
                "recorded_by": principal::recorded_by_agent()}),
                Some(&task),
                Some(rotated),
            ));
            batch.push(rec(
                "cost.call",
                start::host_cost_call(rotated).map_err(|e| (format!("random: {e}"), 1))?,
                Some(&task),
                Some(rotated),
            ));
            CommandResult::Takeover {
                attempt: rotated,
                nonce_digest: af_core::ledger::sha256_hex(nonce.as_bytes()),
            }
        }
    };
    let receipt = CommandApplied {
        command_id: request.command_id.clone(),
        payload_digest,
        principal: principal.kind().to_owned(),
        expected: request.expected,
        effects: (next..next + batch.len() as u64).collect(),
        result,
    };
    batch.push(rec(
        "command.applied",
        serde_json::to_value(&receipt).expect("serializes"),
        None,
        None,
    ));
    for record in &mut batch {
        record.insert("run".into(), json!(run));
    }
    match dir.append_batch_locked(&lock, batch, read.ledger.tail_hash()) {
        Ok(()) => {
            // The receipt is already durable. Settle passive results of the
            // superseded host attempt before returning, as legacy takeover
            // does; never launch or advance a step. Failure here cannot undo
            // the applied action, and retry still resolves its same receipt.
            if receipt.expected.kind == CommandActionKind::Takeover {
                let mut writer = Writer {
                    dir: &dir,
                    lock: Some(lock),
                    commit_gate: None,
                    run: run.clone(),
                    records: Vec::new(),
                    appended: Vec::new(),
                    post_rename_pending: false,
                };
                let collected = writer.reload().and_then(|()| {
                    let ws = runsel::integration_ws(&writer.records);
                    let path = ws
                        .as_ref()
                        .filter(|(_, _, live, _)| *live)
                        .map(|(_, p, _, _)| p.as_path());
                    let root = w.common.join("agent-flow").join("runs").join(&run);
                    crate::interp::collect(&mut writer, &root, path, &mut Map::new())
                });
                if collected.is_err() {
                    eprintln!(
                        "command: action applied; passive collection will be retried by a new continue"
                    );
                }
            }
            applied(&receipt, true)
        }
        Err(AppendError::AbortedIntent) => {
            let _ = crate::scope::check_intent_under_lock(&dir, &w.common, &run, &lock);
            answer(
                "superseded",
                "run_not_live: run has pending abort intent; no next action attempted",
                2,
            )
        }
        Err(AppendError::Conflict) => {
            answer("superseded", "ledger moved; no next action attempted", 2)
        }
        Err(AppendError::Io(ref e)) if e.kind() == std::io::ErrorKind::TimedOut => {
            answer("busy", &format!("busy: {e}"), 3)
        }
        Err(AppendError::Io(_)) | Err(AppendError::DurabilityPending(_)) => {
            // A rename can have committed even when directory fsync failed.
            // Reopen the canonical path; never blindly retry the effects.
            drop(lock);
            let fresh = open_run(&w.common, &run)?;
            let held = crate::scope::lock_run_bounded(&fresh, &run)?;
            let read = read_records(&fresh)?;
            if read.error.is_none()
                && let Some(result) = lookup(
                    &fresh,
                    &held,
                    &read,
                    &run,
                    &request.command_id,
                    Some(&receipt.payload_digest),
                )
            {
                return result;
            }
            answer(
                "unknown",
                "commit outcome unconfirmed; resolve the same command ID",
                1,
            )
        }
    }
}
