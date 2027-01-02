//! The run projection of `start`/`status`/`continue` output (design §5
//! `status_json` 합성 규칙, §6 `status`, product-gaps G-P12·G-P14).
//!
//! Everything here is a pure function of the ledger records (and, for the
//! token, the run secret): the v1 `status_json` object with exactly the v1
//! keys, `next_command` (pause → `continue`, blocked/drift → read-only
//! `status`, both with the `--worktree` selector; never a token, #290·#291),
//! `approval_command` (only the status-axis drift, token bound to the
//! recorded `report_digest`), and the status row facts (`last_progress_at`,
//! `waiting_on`, `stale`, label, `block_count`).

use std::collections::BTreeMap;

use af_core::ledger::Record;
use af_core::record::Payload;
use af_core::{Blocked, Decision};
use serde_json::{Value, json};

/// The phase label of the run (§4.1 projection): the active run-scope
/// node's path, `blocked`/`aborted` as overlays.
pub fn phase(records: &[Record], decision: &Decision) -> String {
    let path = records.iter().rev().find_map(|r| match &r.payload {
        Payload::EdgeTaken(e) => Some(e.to_path.as_str()),
        Payload::NodeEntered(n) => Some(n.path.as_str()),
        _ => None,
    });
    match decision {
        Decision::Done => return "done".to_owned(),
        Decision::Wait {
            on: af_core::WaitOn::RunAborted,
        } => return "aborted".to_owned(),
        _ => {}
    }
    let custom_graph = records.iter().any(|r| {
        matches!(
            &r.payload,
            Payload::BundlePinned(b) if b.graph.definition.is_some()
        )
    });
    if custom_graph
        && let Some(p) = path
        && let Some(node) = af_core::next::fold(records)
            .graph()
            .and_then(|exp| exp.node(p).cloned())
    {
        if let Some(pinned_phase) = node.phase {
            return pinned_phase;
        }
        return match node.kind {
            af_core::graph::Kind::Spec => "spec_pending",
            af_core::graph::Kind::Plan => "planned",
            af_core::graph::Kind::AgentStep | af_core::graph::Kind::FanOut => "executing",
            af_core::graph::Kind::Integrate => "integrating",
            _ => "verifying",
        }
        .to_owned();
    }
    match path.and_then(|p| p.rsplit('/').next()) {
        Some("spec") => "spec_pending",
        Some("plan") => "planned",
        Some("work" | "fan_out" | "explore") => "executing",
        Some("integrate") => "integrating",
        Some(_) => "verifying",
        None => "created",
    }
    .to_owned()
}

fn status_word(decision: &Decision) -> &'static str {
    match decision {
        Decision::Done => "done",
        Decision::Wait {
            on: af_core::WaitOn::RunAborted,
        } => "aborted",
        Decision::Blocked(_) => "blocked",
        Decision::Pause => "paused",
        _ => "running",
    }
}

pub(crate) fn reason_word(decision: &Decision) -> Option<String> {
    match decision {
        Decision::Wait {
            on: af_core::WaitOn::SpecDeltaPending,
        } => Some("spec_delta_pending".to_owned()),
        Decision::Wait {
            on: af_core::WaitOn::UserDecisionPending,
        } => Some("user_decision_pending".to_owned()),
        Decision::Wait {
            on: af_core::WaitOn::HandoffPending,
        } => Some("handoff_pending".to_owned()),
        Decision::Wait {
            on: af_core::WaitOn::SkillReadPending,
        } => Some("skill_read_pending".to_owned()),
        Decision::Blocked(blocked) => serde_json::to_value(blocked)
            .ok()
            .and_then(|v| v.get("reason").and_then(Value::as_str).map(str::to_owned)),
        _ => None,
    }
}

/// The session attempt's task (`status_json.task`): the run's host session's
/// — in a graph with a fan_out `_run`, never a slice (unit brief O9).
pub fn task(records: &[Record]) -> Option<String> {
    af_core::next::session_reserved(records).map(|a| a.task.clone())
}

/// `next_command` (§5: pause/running → `continue`, blocked·drift → read-only
/// `status`; terminal runs have none).
pub fn next_command(run: &str, ws: &str, decision: &Decision) -> Option<String> {
    next_command_argv(run, Some(ws), decision).map(|args| format!("af {}", args.join(" ")))
}

pub fn next_command_argv(run: &str, ws: Option<&str>, decision: &Decision) -> Option<Vec<String>> {
    match decision {
        Decision::Done
        | Decision::Wait {
            on: af_core::WaitOn::RunAborted,
        } => None,
        Decision::Blocked(Blocked::Budget) => {
            Some(vec!["abort".to_owned(), "--run".to_owned(), run.to_owned()])
        }
        Decision::Blocked(Blocked::BudgetUnknown) => Some(vec![
            "continue".to_owned(),
            "--worktree".to_owned(),
            ws?.to_owned(),
        ]),
        Decision::Blocked(_)
        | Decision::Wait {
            on: af_core::WaitOn::SpecDeltaPending | af_core::WaitOn::UserDecisionPending,
        } => Some(vec![
            "status".to_owned(),
            "--worktree".to_owned(),
            ws?.to_owned(),
        ]),
        _ => Some(vec![
            "continue".to_owned(),
            "--worktree".to_owned(),
            ws?.to_owned(),
        ]),
    }
}

pub fn approval_command_argv(
    ws: &str,
    decision: &Decision,
    token: Option<&str>,
) -> Option<Vec<String>> {
    match (decision, token) {
        (Decision::Blocked(Blocked::LeaderStatusDrift | Blocked::RevisionCap), Some(token))
        | (
            Decision::Wait {
                on: af_core::WaitOn::UserDecisionPending,
            },
            Some(token),
        ) => Some(vec![
            "continue".to_owned(),
            "--worktree".to_owned(),
            ws.to_owned(),
            "--approve".to_owned(),
            token.to_owned(),
        ]),
        _ => None,
    }
}

/// `approval_command` with the token of the recorded status report or of a
/// `revision_cap` with acks left (the two 1a approvals; the caller computes
/// the token only when one is due).
pub fn approval_command(ws: &str, decision: &Decision, token: Option<&str>) -> Option<String> {
    approval_command_argv(ws, decision, token).map(|args| format!("af {}", args.join(" ")))
}

/// The figure-out report waiting for the person (proposal figure-out-graph
/// §3.4): where to read it and how the decision is recorded (no token here:
/// it is in `approval_command` only).
fn report_detail(records: &[Record]) -> Option<String> {
    let due = af_core::next::fold(records).approval_due()?;
    Some(format!(
        "the report .agent-flow/findings.md at commit {} (blob {}, {} bytes, sha256 {}) waits for the \
         user's decision: show it to them; once they decide in the chat, run approval_command to \
         approve it, or the same command with --reject in place of --approve (and --text <why>) to send \
         it back — this records their decision, never yours",
        short(&due.sha),
        due.blob_oid.as_deref().map_or_else(String::new, short),
        due.bytes,
        due.sha256
    ))
}

pub fn latest_report(records: &[Record]) -> Option<(u64, String)> {
    records.iter().rev().find_map(|r| match &r.payload {
        Payload::LeaderObserved(o) => Some((o.observation_seq, o.report_digest.clone())),
        _ => None,
    })
}

/// The pending spec delta (R11 §5.2): since which seq, what changed and the
/// agent-facing recorder command (never a token; the user is not asked to
/// type it, #162).
pub(crate) fn pending_detail(ws: &str, records: &[Record]) -> Option<String> {
    let (seq, observed) = af_core::specdelta::pending(records)?;
    if observed.secret_shaped {
        return Some(format!(
            "spec.md holds a secret-shaped string (observed at seq {seq}; none of its text was \
             recorded) — remove it from .agent-flow/spec.md and run `af continue --worktree {ws}` again"
        ));
    }
    if observed.items.is_empty() {
        return Some(format!(
            "spec.md does not parse as SPEC items (observed at seq {seq}) — fix .agent-flow/spec.md \
             (`- <id>: <requirement> (verify: …)` lines) and run `af continue --worktree {ws}` again"
        ));
    }
    let rev = af_core::next::spec_latest(records).map_or(0, |(rev, _)| rev);
    let summary: Vec<String> = observed
        .items
        .iter()
        .map(|i| {
            let kind = serde_json::to_value(i.kind)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default();
            format!("{kind} {}", i.spec_id)
        })
        .collect();
    let since = records.iter().filter(|r| r.seq > seq).count();
    Some(format!(
        "spec delta pending since seq {seq} ({since} records since): {}; show it to the user and, once \
         they confirm it in the chat, record it with `af spec confirm --worktree {ws} --spec-rev {rev} \
         --delta {}` — or restore .agent-flow/spec.md, or abort the run",
        summary.join(", "),
        observed.delta_digest.as_deref().unwrap_or_default()
    ))
}

/// §35 8: the open blocking decisions — what to ask and how to record it.
fn decision_detail(ws: &str, records: &[Record]) -> Option<String> {
    let open = af_core::decisions::open_blocking(records);
    if open.is_empty() {
        return None;
    }
    let opened = af_core::decisions::opened(records);
    let parts: Vec<String> = open
        .iter()
        .filter_map(|(seq, id)| {
            let d = opened.iter().find(|(s, _)| s == seq)?.1;
            let mut q = d.question.clone();
            if q.len() > 200 {
                let mut end = 200;
                while !q.is_char_boundary(end) {
                    end -= 1;
                }
                q.truncate(end);
                q.push('…');
            }
            let options: Vec<String> = d
                .options
                .iter()
                .enumerate()
                .map(|(i, o)| format!("{}) {o}", i + 1))
                .collect();
            Some(if options.is_empty() {
                format!("open decision `{id}` (seq {seq}): {q}")
            } else {
                format!(
                    "open decision `{id}` (seq {seq}): {q}; options {}",
                    options.join(" ")
                )
            })
        })
        .collect();
    Some(format!(
        "{} — ask the user in the chat and, once they answer, record it with `af decision answer <id> \
         --worktree {ws} --option <n>|--text <answer>`; or abort the run",
        parts.join("; ")
    ))
}

pub(crate) fn detail(
    run: &str,
    ws: &str,
    records: &[Record],
    decision: &Decision,
) -> Option<String> {
    let own = decision_own_detail(run, ws, records, decision);
    // A fan-out run (proposal parallel-fanout §10.3 F3·F8, R11 §4.1): a
    // pending SPEC delta names its recorder command whatever else the run
    // shows — a block of its own (`int_moved`) included; the wait and the CI
    // block already carry it. Other graphs keep their detail as it was.
    let carried = matches!(
        decision,
        Decision::Wait {
            on: af_core::WaitOn::SpecDeltaPending
        } | Decision::Blocked(Blocked::ApprovalUnavailable)
    );
    let fans_out = af_core::next::fold(records).graph().is_some_and(|g| {
        g.graph
            .nodes
            .iter()
            .any(|n| n.kind == af_core::graph::Kind::FanOut)
    });
    match (carried || !fans_out, pending_detail(ws, records)) {
        (false, Some(pending)) => Some(match own {
            Some(own) => format!("{own}; {pending}"),
            None => pending,
        }),
        _ => own,
    }
}

/// The detail of the Decision itself (without the pending SPEC delta a
/// fan-out run's `status_json.detail` adds; the live-state block shows that
/// on its own `pending:` line).
pub(crate) fn decision_own_detail(
    run: &str,
    ws: &str,
    records: &[Record],
    decision: &Decision,
) -> Option<String> {
    let base = own_detail(run, ws, records, decision);
    if !matches!(decision, Decision::Blocked(_)) {
        return base;
    }
    // A branch a worker's provider error closed Unknown is named beside
    // whatever block the run shows (proposal parallel-fanout §10.5); the
    // block keeps its own recovery class and exits.
    let closed = af_core::next::fold(records).provider_closed();
    with_closed(base, &closed)
}

/// `base` (the block's own detail) with the closed branches named after it.
/// The block keeps its own class and exits; the closed branch only adds what
/// will stop the run at `unknown_unresolved` unless a revision releases it.
fn with_closed(
    base: Option<String>,
    closed: &[(String, u64, af_core::taxonomy::ProviderCategory)],
) -> Option<String> {
    if closed.is_empty() {
        return base;
    }
    let words: Vec<String> = closed
        .iter()
        .map(|(task, attempt, category)| {
            let category = serde_json::to_value(category)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default();
            format!(
                "branch {task}: its worker's provider error ({category}) closed attempt {attempt} as unknown"
            )
        })
        .collect();
    let closed = format!(
        "{} — nothing is published or retried for it (an automatic provider retry of a worker is not built); unless a SPEC or plan revision gives it a new attempt (or drops it), the run ends at unknown_unresolved, where abort is the only exit",
        words.join("; ")
    );
    Some(match base {
        Some(base) => format!("{base}; also {closed}"),
        None => closed,
    })
}

fn own_detail(run: &str, ws: &str, records: &[Record], decision: &Decision) -> Option<String> {
    match decision {
        Decision::Blocked(Blocked::Budget) => {
            return Some(format!(
                "the immutable controller launch allowance cannot admit another batch; \
                 run `af abort --run {run}`; a new run is a user decision, \
                 and does not change this run's recorded costs"
            ));
        }
        Decision::Blocked(Blocked::BudgetUnknown) => {
            return Some(format!(
                "controller cost has no reservation or usable observation; \
                 run `af continue --worktree {ws}` to collect genuine observations; \
                 unknown cost cannot be treated as zero"
            ));
        }
        Decision::Wait {
            on: af_core::WaitOn::SpecDeltaPending,
        } => return pending_detail(ws, records),
        Decision::Wait {
            on: af_core::WaitOn::UserDecisionPending,
        } => return decision_detail(ws, records).or_else(|| report_detail(records)),
        Decision::Wait {
            on: af_core::WaitOn::SkillReadPending,
        } => {
            let missing = af_core::next::fold(records).missing_required_skill_reads_current();
            let list = missing
                .iter()
                .map(|(s, f)| format!("{s}/{f}"))
                .collect::<Vec<_>>()
                .join(", ");
            return Some(format!(
                "read required index-mode skill file(s) in full ({list}), then run `af continue --worktree {ws}`"
            ));
        }
        Decision::Wait {
            on: af_core::WaitOn::HandoffPending,
        } => {
            let sha = records.iter().rev().find_map(|r| match &r.payload {
                Payload::EvidenceTree(t) if t.clean => Some(short(&t.sha)),
                _ => None,
            });
            return Some(format!(
                "write .agent-flow-scratch/handoff.json bound to sha {} with `open_decisions` stated \
                 (an empty array if none; `af handoff schema`), then run `af continue --worktree {ws}`",
                sha.unwrap_or_else(|| "<HEAD>".to_owned())
            ));
        }
        _ => {}
    }
    let Decision::Blocked(blocked) = decision else {
        return None;
    };
    if *blocked == Blocked::ApprovalUnavailable {
        let ci = " (this run's principal is ci: nobody can confirm it here — restore or abort)";
        let at_decide = af_core::next::fold(records).active().is_some_and(|inv| {
            af_core::next::fold(records)
                .graph()
                .and_then(|exp| exp.node(&inv.path).map(|n| n.kind))
                == Some(af_core::graph::Kind::Approval)
        });
        if at_decide {
            return Some(
                "the report waits for a person's decision; this run's principal is ci: nobody can \
                 decide here — abort the run"
                    .to_owned(),
            );
        }
        return pending_detail(ws, records)
            .map(|d| format!("{d}{ci}"))
            .or_else(|| {
                decision_detail(ws, records).map(|_| {
                    let ids: Vec<&str> = af_core::decisions::open_blocking(records)
                        .into_iter()
                        .map(|(_, id)| id)
                        .collect();
                    format!(
                        "open blocking decision(s) {} wait for the user; this run's principal is ci: \
                         nobody can answer here — abort the run",
                        ids.join(", ")
                    )
                })
            });
    }
    if *blocked == Blocked::DecisionCap {
        return Some(format!(
            "the run opened {} blocking decisions (policy.decisions.max_total): raise it with `af policy \
             override decisions.max_total <n> --worktree {ws}` once the user agrees, or abort the run",
            af_core::decisions::blocking_total(records)
        ));
    }
    let latest = records.iter().rev().find_map(|r| match &r.payload {
        Payload::LeaderObserved(o) => Some(o),
        _ => None,
    });
    Some(match (blocked, latest) {
        (Blocked::LeaderStatusDrift, Some(o)) => format!(
            "the leader working tree changed outside the run ({}); approve this report with \
             approval_command, or restore the leader",
            o.status_paths.join(", ")
        ),
        (Blocked::LeaderHeadDrift { .. }, Some(o)) => format!(
            "the leader HEAD moved {} → {} in a way the run cannot accept; move it back or abort the run",
            short(&o.head.old),
            short(&o.head.new)
        ),
        (Blocked::RepoMetadataTampered, _) => {
            "repository metadata (refs/replace, alternates, shallow, config, hooks, info/attributes) \
             changed; restore it or abort the run"
                .to_owned()
        }
        (Blocked::RevisionCap, _) => {
            let state = af_core::next::fold(records);
            let count = state.revisions();
            if state.revision_ack_due().is_some() {
                format!(
                    "the run took {count} revisions (its cap): ask the user whether to take one more; \
                     once they agree in the chat, run approval_command — or abort the run"
                )
            } else {
                format!(
                    "the run took {count} revisions and its acks are used up: abort the run or start a \
                     new one"
                )
            }
        }
        (Blocked::ClaimMissing, _) => {
            "the integration workspace is gone or was replaced; abort the run".to_owned()
        }
        // INV-4: a branch rotation the fan-out defers until a worker launched
        // before the run's last revision has stopped.
        (Blocked::UnknownUnresolved, _) => {
            let deferred = af_core::next::fold(records).deferred_rotations();
            if deferred.is_empty() {
                return None;
            }
            let waits: Vec<String> = deferred
                .iter()
                .map(|(task, n)| {
                    format!("branch {task}: its new attempt waits until attempt {n} has stopped")
                })
                .collect();
            format!(
                "{} — that worker was launched before the run's last revision and still runs \
                 (INV-4: one running attempt per task); once its supervisor records the stop, \
                 `af continue --worktree {ws}` reserves the new attempt",
                waits.join("; ")
            )
        }
        _ => return None,
    })
}

fn short(oid: &str) -> String {
    oid.chars().take(12).collect()
}

fn report(records: &[Record], decision: &Decision) -> Value {
    match decision {
        Decision::Blocked(
            Blocked::LeaderStatusDrift
            | Blocked::LeaderHeadDrift { .. }
            | Blocked::RepoMetadataTampered,
        ) => records
            .iter()
            .rev()
            .find_map(|r| match &r.payload {
                Payload::LeaderObserved(o) => Some(json!({
                    "observation_seq": o.observation_seq,
                    "head": {"old": o.head.old, "new": o.head.new, "branch": o.head.branch},
                    "status_paths": o.status_paths,
                    "report_digest": o.report_digest,
                })),
                _ => None,
            })
            .unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

/// Opt-in admission limits; absent for every default-off run.
pub fn budget_enforcement(records: &[Record]) -> Option<Value> {
    af_core::next::fold(records)
        .policy()?
        .limits
        .controller_budget?;
    Some(json!({
        "coverage": "controller_spawned_only", "billing_hard_cap": false,
        "provider_cap_support": provider_cap_support(&af_host::launcher::WORKERS)
    }))
}

fn provider_cap_support(workers: &[af_host::launcher::ManagedLauncherSpec]) -> Value {
    workers
        .iter()
        .filter(|spec| spec.launchable())
        .map(|spec| {
            let flagged = matches!(
                spec.transport,
                af_host::launcher::ManagedTransport::CliArgs(cli) if cli.budget_flag.is_some()
            );
            let support = if flagged { "advisory_flag" } else { "none" };
            (spec.id.to_owned(), json!(support))
        })
        .collect::<serde_json::Map<String, Value>>()
        .into()
}

pub(crate) fn finish_pending(records: &[Record], decision: &Decision) -> bool {
    *decision == Decision::Done
        && !records
            .iter()
            .any(|r| matches!(r.payload, Payload::RunDone(_)))
}

pub(crate) fn shown(records: &[Record], decision: &Decision) -> Decision {
    if !finish_pending(records, decision) {
        return decision.clone();
    }
    Decision::Advance {
        node: af_core::next::fold(records)
            .active()
            .map(|i| i.path.clone())
            .unwrap_or_default(),
        key: "done".to_owned(),
        to: "done".to_owned(),
    }
}

pub(crate) fn finish_pending_detail(ws: &str) -> String {
    format!(
        "the run's last step is recorded but its finishing step (the leader fast-forward and run.done) has \
         not run — the run is not finished; run `af continue --worktree {ws}`"
    )
}

/// The v1 keys (§5), with opt-in controller admission limits only.
pub fn status_json(
    run: &str,
    ws: &str,
    records: &[Record],
    decision: &Decision,
    token: Option<&str>,
) -> Value {
    let pending = finish_pending(records, &af_core::next::fold(records).decide());
    let projected = shown(records, decision);
    let decision = &projected;
    let token = token.filter(|_| {
        !matches!(
            decision,
            Decision::Wait {
                on: af_core::WaitOn::UserDecisionPending
            }
        ) || af_core::next::fold(records).approval_due().is_some()
    });
    let mut body = json!({
        "status": status_word(decision),
        "run": run,
        "task": task(records),
        "current_phase": phase(records, decision),
        "reason": reason_word(decision),
        "detail": detail(run, ws, records, decision),
        "required_artifact": null,
        "report": report(records, decision),
        "next_command": next_command(run, ws, decision),
        "approval_command": approval_command(ws, decision, token),
    });
    if pending {
        body["reason"] = json!("finish_pending");
        body["detail"] = json!(finish_pending_detail(ws));
    }
    if let Some(limit) = budget_enforcement(records) {
        body["controller_launch_admission"] = limit;
    }
    body
}

/// The v1 lines after the report: `status_json:`, `next_command:` and,
/// when there is one, `approval_command:`.
pub fn v1_lines(status: &Value) -> String {
    let mut out = format!(
        "status_json: {}\n",
        serde_json::to_string(status).expect("serialises")
    );
    if let Some(next) = status["next_command"].as_str() {
        out.push_str(&format!("next_command: {next}\n"));
    }
    if let Some(approval) = status["approval_command"].as_str() {
        out.push_str(&format!("approval_command: {approval}\n"));
    }
    out
}

// --- the status row (G-P12·G-P14) ---------------------------------------------------

/// Seconds since the epoch of a ledger timestamp `YYYY-MM-DDTHH:MM:SSZ`.
pub fn epoch_seconds(ts: &str) -> Option<i64> {
    let b = ts.as_bytes();
    if b.len() != 20
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
        || b[19] != b'Z'
    {
        return None;
    }
    let num = |r: std::ops::Range<usize>| {
        let digits = ts.get(r)?;
        digits.bytes().all(|b| b.is_ascii_digit()).then_some(())?;
        digits.parse::<i64>().ok()
    };
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (hh, mm, ss) = (num(11..13)?, num(14..16)?, num(17..19)?);
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days_in_month = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 28 + i64::from(leap),
        _ => return None,
    };
    if !(1..=days_in_month).contains(&d) || hh > 23 || mm > 59 || ss > 59 {
        return None;
    }
    // Days from civil (Howard Hinnant).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hh * 3_600 + mm * 60 + ss)
}

/// The last progress fact (`edge.taken`·`approval.*`·`spec.delta_confirmed`·
/// `evidence.*`), else the run's creation.
pub fn last_progress_at(records: &[Record]) -> Option<String> {
    records
        .iter()
        .rev()
        .find(|r| {
            r.kind == "edge.taken"
                || r.kind.starts_with("approval.")
                || r.kind == "spec.delta_confirmed"
                || r.kind.starts_with("evidence.")
        })
        .or_else(|| records.first())
        .map(|r| r.ts.clone())
}

pub struct WaitingState {
    pub kind: &'static str,
    pub since: u64,
    pub retry_at: Option<u64>,
    pub retries: u64,
    pub argv: Option<Vec<String>>,
}

pub struct WaitingInput<'a> {
    pub run_id: &'a str,
    pub desired: &'a str,
    pub waiting_on: &'a str,
    pub records: Option<&'a [Record]>,
    pub has_active_members: bool,
    pub pr_opened_ts: Option<&'a str>,
    pub fallback_provider: Option<&'a str>,
}

pub fn counts_against_capacity(kind: &str) -> bool {
    !matches!(kind, "human" | "provider_backoff" | "ci")
}

pub(crate) fn parse_ts_secs(ts: &str) -> u64 {
    af_host::time::parse_rfc3339(ts)
        .and_then(|inst| u64::try_from(inst.secs).ok())
        .unwrap_or(0)
}

fn retries_since_last_turn_end(records: &[Record]) -> u64 {
    let mut count = 0u64;
    for r in records.iter().rev() {
        match &r.payload {
            Payload::WorkerTurnEnded(_) => break,
            Payload::ProviderError(_) => count += 1,
            _ => {}
        }
    }
    count
}

fn human_wait_since(records: &[Record], decision: &Decision) -> u64 {
    let found = match decision {
        Decision::Wait {
            on: af_core::WaitOn::SpecDeltaPending,
        } => records
            .iter()
            .rev()
            .find(|r| matches!(r.payload, Payload::SpecObserved(_))),
        Decision::Wait {
            on: af_core::WaitOn::UserDecisionPending,
        } => records.iter().rev().find(|r| {
            matches!(
                r.payload,
                Payload::DecisionOpened(_) | Payload::HandoffWritten(_)
            )
        }),
        Decision::Pause => records.iter().rev().find(|r| {
            matches!(
                r.payload,
                Payload::LeaderObserved(_) | Payload::NodeEntered(_)
            )
        }),
        Decision::Blocked(_) => records.iter().rev().find(|r| {
            matches!(
                r.payload,
                Payload::RunBlocked(_) | Payload::LeaderObserved(_)
            )
        }),
        _ => None,
    };
    found
        .or_else(|| records.last())
        .map_or(0, |r| parse_ts_secs(&r.ts))
}

fn is_ci_waiting(records: &[Record], state: &af_core::next::State, decision: &Decision) -> bool {
    if matches!(decision, Decision::Probe) {
        return true;
    }
    let Some(inv) = state.active() else {
        return false;
    };
    let graph_ci = state
        .graph()
        .and_then(|g| g.node(&inv.path).map(|n| n.kind))
        == Some(af_core::graph::Kind::CiWatch);
    if graph_ci {
        return matches!(
            decision,
            Decision::Wait {
                on: af_core::WaitOn::NoHandler
            } | Decision::Probe
        );
    }
    let entered_ci = records.iter().any(|r| {
        r.seq == inv.entered
            && matches!(&r.payload, Payload::NodeEntered(n) if n.kind == "ci_watch")
    });
    entered_ci
        && !records
            .iter()
            .any(|r| r.seq > inv.entered && matches!(r.payload, Payload::EvidenceCi(_)))
        && matches!(
            decision,
            Decision::Wait {
                on: af_core::WaitOn::NoHandler
            } | Decision::Blocked(Blocked::BundleInvalid)
        )
}

pub fn controller_step_argv(
    run_id: &str,
    records: &[Record],
    state: &af_core::next::State,
    decision: &Decision,
    fallback_provider: Option<&str>,
) -> Option<Vec<String>> {
    match decision {
        Decision::Verify { .. } | Decision::Review | Decision::Merge => Some(vec![
            "continue".to_owned(),
            "--run".to_owned(),
            run_id.to_owned(),
        ]),
        Decision::Advance { node, .. }
            if state
                .graph()
                .and_then(|g| g.node(node).map(|n| n.kind))
                .is_some_and(|kind| {
                    matches!(
                        kind,
                        af_core::graph::Kind::Verify
                            | af_core::graph::Kind::Review
                            | af_core::graph::Kind::SpecCheck
                            | af_core::graph::Kind::Integrate
                            | af_core::graph::Kind::TestFirst
                            | af_core::graph::Kind::Contract
                            | af_core::graph::Kind::Findings
                            | af_core::graph::Kind::FanOut
                    )
                }) =>
        {
            Some(vec![
                "continue".to_owned(),
                "--run".to_owned(),
                run_id.to_owned(),
            ])
        }
        Decision::Wait {
            on: af_core::WaitOn::NoHandler,
        } if state.test_first_job().is_some()
            || state.contract_job().is_some()
            || state.findings_job().is_some() =>
        {
            Some(vec![
                "continue".to_owned(),
                "--run".to_owned(),
                run_id.to_owned(),
            ])
        }
        Decision::Spawn => {
            let is_managed = records.iter().any(
                |r| matches!(&r.payload, Payload::RunCreated(c) if c.managed_worker == Some(true)),
            );
            let is_fan_out = !state.spawnable().is_empty();
            if is_managed || is_fan_out {
                let provider = crate::workers::provider_of_run(
                    &af_host::launcher::WORKERS,
                    records,
                    fallback_provider,
                );
                Some(vec![
                    "run-tasks".to_owned(),
                    "--run".to_owned(),
                    run_id.to_owned(),
                    "--provider".to_owned(),
                    provider,
                ])
            } else {
                None
            }
        }
        _ => None,
    }
}

fn stage_entered_since(records: &[Record], state: &af_core::next::State) -> u64 {
    if let Some(inv) = state.active()
        && let Some(rec) = records.iter().find(|r| r.seq == inv.entered)
    {
        return parse_ts_secs(&rec.ts);
    }
    records.last().map_or(0, |r| parse_ts_secs(&r.ts))
}

pub fn compute_waiting(input: &WaitingInput<'_>) -> WaitingState {
    let retries = input.records.map_or(0, retries_since_last_turn_end);
    if input.desired != "live" {
        return WaitingState {
            kind: "none",
            since: 0,
            retry_at: None,
            retries,
            argv: None,
        };
    }
    let Some(records) = input.records else {
        return WaitingState {
            kind: "none",
            since: 0,
            retry_at: None,
            retries,
            argv: None,
        };
    };
    let state = af_core::next::fold(records);
    let decision = state.decide();

    if input.waiting_on != "none" {
        return WaitingState {
            kind: "human",
            since: human_wait_since(records, &decision),
            retry_at: None,
            retries,
            argv: None,
        };
    }

    if let Some((err_idx, pe)) =
        records
            .iter()
            .enumerate()
            .rev()
            .find_map(|(idx, r)| match &r.payload {
                Payload::ProviderError(pe) => Some((idx, pe)),
                _ => None,
            })
    {
        let has_later_turn_start = records[err_idx + 1..]
            .iter()
            .any(|r| matches!(r.payload, Payload::WorkerTurnStarted(_)));
        if !has_later_turn_start {
            let since = parse_ts_secs(&records[err_idx].ts);
            let retry_at = pe.retry_after_s.map(|delta| since.saturating_add(delta));
            return WaitingState {
                kind: "provider_backoff",
                since,
                retry_at,
                retries,
                argv: None,
            };
        }
    }

    if is_ci_waiting(records, &state, &decision) {
        let since = input
            .pr_opened_ts
            .map(parse_ts_secs)
            .filter(|s| *s > 0)
            .unwrap_or_else(|| stage_entered_since(records, &state));
        return WaitingState {
            kind: "ci",
            since,
            retry_at: None,
            retries,
            argv: None,
        };
    }

    if !input.has_active_members
        && let Some(argv) = controller_step_argv(
            input.run_id,
            records,
            &state,
            &decision,
            input.fallback_provider,
        )
    {
        return WaitingState {
            kind: "controller",
            since: stage_entered_since(records, &state),
            retry_at: None,
            retries,
            argv: Some(argv),
        };
    }

    WaitingState {
        kind: "none",
        since: 0,
        retry_at: None,
        retries,
        argv: None,
    }
}

pub fn waiting_on(decision: &Decision) -> &'static str {
    match decision {
        Decision::Blocked(Blocked::ProviderUnavailable { .. }) => "provider",
        Decision::Blocked(Blocked::LeaderStatusDrift | Blocked::RevisionCap) | Decision::Pause => {
            "human_approval"
        }
        Decision::Wait {
            on: af_core::WaitOn::SpecDeltaPending,
        } => "human_delta",
        Decision::Wait {
            on: af_core::WaitOn::UserDecisionPending,
        } => "human_decision",
        Decision::Blocked(Blocked::Io | Blocked::GateUnavailable | Blocked::ExecUnavailable) => {
            "resources"
        }
        _ => "none",
    }
}

pub fn block_count(records: &[Record]) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    for record in records {
        if let Payload::RunBlocked(blocked) = &record.payload
            && let Some(reason) = serde_json::to_value(blocked)
                .ok()
                .and_then(|v| v.get("reason").and_then(Value::as_str).map(str::to_owned))
        {
            *out.entry(reason).or_insert(0) += 1;
        }
    }
    out
}

/// `<first line of the first SPEC requirement, 40 chars> · <composition>`.
pub fn label(records: &[Record]) -> Option<String> {
    let composition = records.iter().find_map(|r| match &r.payload {
        Payload::BundlePinned(b) => Some(b.graph.id.clone()),
        _ => None,
    })?;
    let task = records.iter().find_map(|r| match &r.payload {
        Payload::SpecBaselined(s) => s.items.first().map(|i| i.requirement.clone()),
        _ => None,
    });
    Some(match task {
        Some(text) => {
            let first: String = text.lines().next().unwrap_or("").chars().take(40).collect();
            format!("{first} · {composition}")
        }
        None => composition,
    })
}

pub fn stale_run_days(records: &[Record]) -> Option<u32> {
    records.iter().find_map(|r| match &r.payload {
        Payload::PolicyPinned(limits) => limits.stale_run_days,
        _ => None,
    })
}

/// `elapsed_wall = active_execution + human_wait + provider_wait +
/// resource_wait` from the ledger timestamps (product-gaps G-P12): each
/// interval between two records is attributed by the Decision after the
/// earlier one (`waiting_on`). A run wall-time cap applies to
/// `active_execution` only; the time to the last record is counted (the
/// projection reads no clock).
pub fn elapsed(records: &[Record]) -> Value {
    let column = af_core::column(records);
    let mut split: BTreeMap<&'static str, i64> = BTreeMap::new();
    for key in [
        "active_execution",
        "human_wait",
        "provider_wait",
        "resource_wait",
    ] {
        split.insert(key, 0);
    }
    for (i, pair) in records.windows(2).enumerate() {
        let (Some(a), Some(b)) = (epoch_seconds(&pair[0].ts), epoch_seconds(&pair[1].ts)) else {
            continue;
        };
        let span = (b - a).max(0);
        let key = match waiting_on(&column[i]) {
            "provider" => "provider_wait",
            "human_approval" | "human_delta" | "human_decision" => "human_wait",
            "resources" => "resource_wait",
            _ => "active_execution",
        };
        *split.get_mut(key).expect("listed") += span;
    }
    let wall: i64 = split.values().sum();
    json!({
        "elapsed_wall_s": wall,
        "active_execution_s": split["active_execution"],
        "human_wait_s": split["human_wait"],
        "provider_wait_s": split["provider_wait"],
        "resource_wait_s": split["resource_wait"],
    })
}

#[cfg(test)]
mod closed_tests {
    use super::with_closed;
    use af_core::taxonomy::ProviderCategory;

    fn closed() -> Vec<(String, u64, ProviderCategory)> {
        vec![("t1".to_owned(), 1, ProviderCategory::Overloaded)]
    }

    #[test]
    fn nothing_closed_leaves_the_detail_as_it_was() {
        assert_eq!(with_closed(None, &[]), None);
        assert_eq!(with_closed(Some("x".into()), &[]), Some("x".into()));
    }

    #[test]
    fn a_closed_branch_alone_says_what_releases_it_and_where_the_run_ends() {
        let alone = with_closed(None, &closed()).unwrap();
        assert!(
            alone.starts_with(
                "branch t1: its worker's provider error (overloaded) closed attempt 1 as unknown"
            ) && alone
                .contains("unless a SPEC or plan revision gives it a new attempt (or drops it)")
                && alone
                    .ends_with("the run ends at unknown_unresolved, where abort is the only exit"),
            "{alone}"
        );
    }

    #[test]
    fn the_blocks_own_advice_leads_and_is_never_replaced() {
        let both = with_closed(
            Some("approve it with `af continue --approve T`".into()),
            &closed(),
        )
        .unwrap();
        assert!(
            both.starts_with("approve it with `af continue --approve T`; also branch t1:"),
            "{both}"
        );
        assert!(!both.contains("cannot finish"), "{both}");
    }

    #[test]
    fn next_command_argv_roundtrip() {
        use af_core::{Blocked, Decision, WaitOn};

        let run = "0192f3a4-5b6c-7000-8000-000000000001";
        let ws = format!("int-{run}");
        assert!(super::next_command(run, &ws, &Decision::Done).is_none());
        assert!(super::next_command_argv(run, Some(&ws), &Decision::Done).is_none());
        for (decision, expected) in [
            (Decision::Blocked(Blocked::Budget), ["abort", "--run", run]),
            (
                Decision::Blocked(Blocked::BudgetUnknown),
                ["continue", "--worktree", ws.as_str()],
            ),
            (
                Decision::Wait {
                    on: WaitOn::UserDecisionPending,
                },
                ["status", "--worktree", ws.as_str()],
            ),
        ] {
            let argv = super::next_command_argv(run, Some(&ws), &decision).unwrap();
            let argv: Vec<_> = argv.iter().map(String::as_str).collect();
            let text = super::next_command(run, &ws, &decision).unwrap();
            let mut text = text.split_whitespace();
            assert_eq!(text.next(), Some("af"));
            for words in [argv, text.collect()] {
                assert_eq!(words, expected);
                let args = &words[1..];
                match words[0] {
                    "abort" => {
                        let parsed = crate::lifecycle::parse_abort(args).unwrap();
                        assert_eq!(parsed.select.run.as_deref(), Some(run));
                    }
                    "continue" => {
                        let parsed = crate::lifecycle::parse_continue(args).unwrap();
                        assert_eq!(parsed.select.worktree.as_deref(), Some(ws.as_str()));
                    }
                    "status" => {
                        let parsed = crate::lifecycle::parse_status(args).unwrap();
                        assert_eq!(parsed.select.worktree.as_deref(), Some(ws.as_str()));
                    }
                    command => panic!("unexpected command {command}"),
                }
            }
        }
    }

    #[test]
    fn compute_waiting_covers_precedence_retries_and_controller_argv() {
        use super::{WaitingInput, compute_waiting, counts_against_capacity};
        use serde_json::json;

        let run = "0194b8c0-1234-7000-8000-000000000014";
        let genesis = af_core::ledger::seal_genesis(
            run,
            json!({
                "schema": 1,
                "run": run,
                "ts": "2026-11-24T00:00:00Z",
                "actor": {"kind": "human"},
                "type": "run.created",
                "payload": {
                    "kit_version": "2.0.0-alpha.0",
                    "render_format": "1",
                    "pricing_digest": "0".repeat(64),
                    "prompt_protocol_digest": "0".repeat(64),
                    "providers": [{"role": "worker", "model": "codex:gpt-5.3-codex"}],
                    "host_compat": {"host": "claude", "registered": false, "roles": []},
                    "enforcement": "none",
                    "integration_base_oid": "0".repeat(40),
                    "cost": {"coverage": "controller_spawned_only"},
                    "managed_worker": true
                }
            })
            .as_object()
            .unwrap()
            .clone(),
        )
        .unwrap();
        let append = |buf: &mut Vec<u8>, ts: &str, kind: &str, payload: serde_json::Value| {
            let line = af_core::ledger::seal_next(
                buf,
                run,
                json!({
                    "schema": 1,
                    "run": run,
                    "ts": ts,
                    "actor": {"kind": "controller"},
                    "type": kind,
                    "payload": payload
                })
                .as_object()
                .unwrap()
                .clone(),
            )
            .unwrap();
            buf.extend_from_slice(&line);
        };

        let mut buf = genesis;
        append(
            &mut buf,
            "2026-11-24T00:01:00Z",
            "provider.error",
            json!({
                "call_id": "c1",
                "kind": "worker",
                "category": "rate_limit",
                "retry_after_s": 30,
                "observed_from": "result",
                "observed_at": "2026-11-24T00:01:00Z"
            }),
        );
        append(
            &mut buf,
            "2026-11-24T00:01:10Z",
            "worker.turn_ended",
            json!({"turn": 1, "tree_hash": "a".repeat(40)}),
        );
        append(
            &mut buf,
            "2026-11-24T00:02:00Z",
            "provider.error",
            json!({
                "call_id": "c2",
                "kind": "worker",
                "category": "rate_limit",
                "retry_after_s": 30,
                "observed_from": "result",
                "observed_at": "2026-11-24T00:02:00Z"
            }),
        );
        append(
            &mut buf,
            "2026-11-24T00:03:00Z",
            "provider.error",
            json!({
                "call_id": "c3",
                "kind": "worker",
                "category": "rate_limit",
                "retry_after_s": 30,
                "observed_from": "result",
                "observed_at": "2026-11-24T00:03:00Z"
            }),
        );
        let recs = af_core::read(&buf, run).ledger.records;
        let expected_ts = super::parse_ts_secs("2026-11-24T00:03:00Z");

        let human = compute_waiting(&WaitingInput {
            run_id: run,
            desired: "live",
            waiting_on: "human_decision",
            records: Some(&recs),
            has_active_members: false,
            pr_opened_ts: None,
            fallback_provider: None,
        });
        assert_eq!(human.kind, "human");
        assert_eq!(human.retries, 2);
        assert!(!counts_against_capacity(human.kind));

        let backoff = compute_waiting(&WaitingInput {
            run_id: run,
            desired: "live",
            waiting_on: "none",
            records: Some(&recs),
            has_active_members: false,
            pr_opened_ts: None,
            fallback_provider: None,
        });
        assert_eq!(backoff.kind, "provider_backoff");
        assert_eq!(backoff.since, expected_ts);
        assert_eq!(backoff.retry_at, Some(expected_ts + 30));
        assert_eq!(backoff.retries, 2);
        assert!(!counts_against_capacity(backoff.kind));

        append(
            &mut buf,
            "2026-11-24T00:04:00Z",
            "worker.turn_started",
            json!({"turn": 2}),
        );
        let recs2 = af_core::read(&buf, run).ledger.records;
        let after_turn = compute_waiting(&WaitingInput {
            run_id: run,
            desired: "live",
            waiting_on: "none",
            records: Some(&recs2),
            has_active_members: true,
            pr_opened_ts: None,
            fallback_provider: None,
        });
        assert_eq!(after_turn.kind, "none");
        assert!(counts_against_capacity(after_turn.kind));

        let mut ci_buf = af_core::ledger::seal_genesis(
            run,
            json!({
                "schema": 1,
                "run": run,
                "ts": "2026-11-24T00:00:00Z",
                "actor": {"kind": "human"},
                "type": "run.created",
                "payload": {
                    "kit_version": "2.0.0-alpha.0",
                    "render_format": "1",
                    "pricing_digest": "0".repeat(64),
                    "prompt_protocol_digest": "0".repeat(64),
                    "providers": [{"role": "worker", "model": "codex:gpt-5.3-codex"}],
                    "host_compat": {"host": "claude", "registered": false, "roles": []},
                    "enforcement": "none",
                    "integration_base_oid": "0".repeat(40),
                    "cost": {"coverage": "controller_spawned_only"},
                    "managed_worker": true
                }
            })
            .as_object()
            .unwrap()
            .clone(),
        )
        .unwrap();
        append(
            &mut ci_buf,
            "2026-11-24T00:00:02Z",
            "node.entered",
            json!({
                "invocation": "i1",
                "path": "ci",
                "kind": "ci_watch",
                "scope": "run",
                "cause": "start",
                "inputs": {}
            }),
        );
        let ci_recs = af_core::read(&ci_buf, run).ledger.records;
        let ci_wait = compute_waiting(&WaitingInput {
            run_id: run,
            desired: "live",
            waiting_on: "none",
            records: Some(&ci_recs),
            has_active_members: false,
            pr_opened_ts: Some("2026-11-24T00:05:00Z"),
            fallback_provider: None,
        });
        assert_eq!(ci_wait.kind, "ci");
        assert_eq!(ci_wait.since, super::parse_ts_secs("2026-11-24T00:05:00Z"));
        assert!(!counts_against_capacity(ci_wait.kind));

        let ci_state = af_core::next::fold(&ci_recs);
        assert_eq!(
            super::controller_step_argv(run, &ci_recs, &ci_state, &af_core::Decision::Render, None),
            None
        );
        assert_eq!(
            super::controller_step_argv(
                run,
                &ci_recs,
                &ci_state,
                &af_core::Decision::Advance {
                    node: "spec".to_owned(),
                    key: "baselined".to_owned(),
                    to: "plan".to_owned(),
                },
                None,
            ),
            None
        );
        assert_eq!(
            super::controller_step_argv(run, &ci_recs, &ci_state, &af_core::Decision::Review, None),
            Some(vec![
                "continue".to_owned(),
                "--run".to_owned(),
                run.to_owned(),
            ])
        );
        assert_eq!(
            super::controller_step_argv(run, &ci_recs, &ci_state, &af_core::Decision::Spawn, None),
            Some(vec![
                "run-tasks".to_owned(),
                "--run".to_owned(),
                run.to_owned(),
                "--provider".to_owned(),
                "codex".to_owned(),
            ])
        );
    }
}
