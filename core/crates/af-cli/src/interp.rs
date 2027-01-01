//! The interpreter's effects in `continue` (design §6 `continue` 전체, §10
//! `edge.taken`·`node.adopted`, §8.3 render, §16.2 cost lifecycle, G-P16
//! handoff checkpoints; §20.2 PR 11).
//!
//! `next()` is pure; this module carries out what its Decision asks, one
//! ledger record at a time under the caller's run lock and always against
//! the tail it read:
//!
//! - `advance` → `spec.checked` (a `spec_check` node), `node.adopted` for
//!   the receipts the node used, then the single `edge.taken`;
//! - `spawn` of the bound host session's `agent_step` → `attempt.reserved`
//!   and the `cost.call{kind: host, incomplete}` pre-record;
//! - `render` → the render file `runs/<run>/render/<invocation>-<attempt>.md`
//!   written durably, then `render.emitted` (once per invocation, attempt
//!   and role);
//! - `done` with its premise met → `node.adopted` and `run.done`.
//!
//! [`collect`] confirms every host `cost.call` pre-record whose attempt is
//! over (superseded or the run done) — from the owner session's transcript
//! when the host reported one, else `unobserved` with `null` usage, never
//! zero — and records the agent's advisory handoff checkpoints.

use std::path::Path;

use af_core::ledger::{Record, sha256_hex};
use af_core::next::{Effect, State, fold};
use af_core::record::{BundleState, CostKind, CostStatus, Payload};
use af_core::render::{self, Inputs, SkillBody};
use af_core::{Blocked, Decision};
use serde_json::{Map, Value, json};

use crate::store::RunDir;
use crate::{VERSION, start};

pub type Fail = (String, u8);

/// The run ledger as the caller holds it under the run lock.
pub trait Ledger {
    fn records(&self) -> &[Record];
    /// Append one record against the current tail; returns its seq.
    fn push(&mut self, record: Map<String, Value>) -> Result<u64, Fail>;
    /// Write `runs/<run>/<subdir>/<name>` durably (under the run lock).
    fn write(&self, subdir: &str, name: &str, bytes: &[u8]) -> Result<(), Fail>;
    /// Check `abort.intent` under `commit.gate` BEFORE running external git `leader_ff`,
    /// releasing `commit.gate` immediately so slow git work never triggers commit.gate
    /// eviction (`#51` B1, `#53` M1).
    fn check_done_intent_gate(&mut self) -> Result<(), Fail> {
        Ok(())
    }
    /// Acquire `commit.gate` right before `run.done` commit, returning `Ok(true)` if
    /// clear to commit or `Ok(false)` if `abort.intent` appeared while `leader_ff` ran
    /// (caller rolls back `leader_ff` BEFORE calling [`promote_done_intent`]).
    fn begin_done_commit_gate(&mut self) -> Result<bool, Fail> {
        Ok(true)
    }
    /// Promote any pending `abort.intent` (out of scope) and return the `run_not_live` error.
    fn promote_done_intent(&mut self) -> Fail {
        ("run_not_live: run has pending abort intent".to_owned(), 2)
    }
    /// Release `commit.gate` held by [`begin_done_commit_gate`].
    fn end_done_commit_gate(&mut self) {}
    /// Returns true if `run.done` is already present in the on-disk ledger under the run lock
    /// (for example when `renameat` succeeded before a directory `fsync` failure).
    fn run_done_committed(&mut self) -> bool {
        false
    }
}

fn rec(kind: &str, payload: Value, task: Option<&str>, attempt: Option<u64>) -> Map<String, Value> {
    start::record(kind, payload, start::controller_actor(), task, attempt)
}

/// The host pre-record of attempt `attempt` (§16.2: confirmed later).
pub fn host_call(attempt: u64, invocation: Option<&str>) -> std::io::Result<Value> {
    let mut call = start::host_cost_call(attempt)?;
    if let Some(inv) = invocation {
        call["node_invocation"] = json!(inv);
    }
    Ok(call)
}

/// The pre-records of `cost.call` still open: `(call_id, kind, task,
/// attempt, node_invocation)`.
type OpenCall = (
    String,
    CostKind,
    Option<String>,
    Option<u64>,
    Option<String>,
);

fn open_calls(records: &[Record]) -> Vec<OpenCall> {
    let mut open: Vec<OpenCall> = Vec::new();
    for r in records {
        if let Payload::CostCall(c) = &r.payload {
            if c.status == CostStatus::Incomplete {
                if !open.iter().any(|o| o.0 == c.call_id) {
                    open.push((
                        c.call_id.clone(),
                        c.kind,
                        r.task.clone(),
                        c.attempt.or(r.attempt),
                        c.node_invocation.clone(),
                    ));
                }
            } else {
                open.retain(|o| o.0 != c.call_id);
            }
        }
    }
    open
}

fn latest_attempt(records: &[Record], task: &str) -> u64 {
    records
        .iter()
        .filter_map(|r| match &r.payload {
            Payload::AttemptReserved(a) if a.task == task => Some(a.attempt),
            _ => None,
        })
        .max()
        .unwrap_or(0)
}

/// The usage of a finished host attempt (§16.2, v2.10.14): read from the
/// transcript its owner binding carries, inside `[attempt.reserved ts,
/// now)`; `None` when there is no path or nothing could be read.
fn host_usage(
    records: &[Record],
    root: &Path,
    attempt: Option<u64>,
) -> Option<af_host::usage::HostUsage> {
    let attempt = attempt?;
    let run = root.file_name()?.to_str()?;
    let common = root.ancestors().nth(3)?;
    let all = af_boundary::binding::read_run(common, run);
    let ws = af_boundary::binding::first_ws(&all, run, attempt)?;
    let owners: Vec<_> = af_boundary::binding::owners(&all, run, &ws, attempt)
        .into_iter()
        .filter(|b| b.transcript_path.is_some())
        .collect();
    let first = owners.first()?;
    if owners.iter().any(|b| b.host != first.host) {
        return None;
    }
    let host = af_host::Host::parse(&first.host)?;
    let since = records.iter().find_map(|r| match &r.payload {
        Payload::AttemptReserved(a) if a.attempt == attempt => Some(r.ts.clone()),
        _ => None,
    })?;
    let until = crate::seams::clock_now_or_wall();
    let window = af_host::usage::Window::parse(&since, &until)?;
    let mut paths: Vec<&str> = Vec::new();
    for path in owners.iter().filter_map(|b| b.transcript_path.as_deref()) {
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    let mut bytes = Vec::new();
    for path in paths {
        bytes.extend(crate::host::transcript_bytes(path)?.ok()?);
        bytes.push(b'\n');
    }
    let pricing = crate::host::pricing().ok()?;
    let view = af_host::usage::collect_usage(host, &bytes, window, &pricing);
    (view.usage.status == CostStatus::ObservedFromTranscript).then_some(view.usage)
}

/// Confirm the open host calls of finished attempts (`all`: the run is
/// ending): from the owner binding's transcript when the host reported one
/// (`observed_from_transcript`), else `unobserved` with `null` usage —
/// never zero (§16.2, v2.10.14).
fn confirm_host_calls(l: &mut impl Ledger, root: &Path, all: bool) -> Result<usize, Fail> {
    let open = open_calls(l.records());
    let mut n = 0;
    for (call_id, kind, task, attempt, invocation) in open {
        if kind != CostKind::Host {
            continue;
        }
        let over = all
            || task
                .as_deref()
                .is_some_and(|t| attempt.is_some_and(|a| a < latest_attempt(l.records(), t)));
        if !over {
            continue;
        }
        let mut payload = match host_usage(l.records(), root, attempt) {
            Some(u) => json!({
                "call_id": call_id, "kind": "host", "model_requested": null,
                "model_observed": u.model_observed, "fallback": null, "kit_version": VERSION,
                "effort": null, "input_tokens": u.input_tokens,
                "cache_creation_input_tokens": u.cache_creation_input_tokens,
                "cache_read_input_tokens": u.cache_read_input_tokens,
                "output_tokens": u.output_tokens, "usd": u.usd, "status": "observed_from_transcript",
                "attempt": attempt, "node_invocation": invocation,
            }),
            None => json!({
                "call_id": call_id, "kind": "host", "model_requested": null, "model_observed": null,
                "fallback": null, "kit_version": VERSION, "effort": null, "input_tokens": null,
                "cache_creation_input_tokens": null, "cache_read_input_tokens": null,
                "output_tokens": null, "usd": null, "status": "unobserved", "attempt": attempt,
                "node_invocation": invocation,
            }),
        };
        crate::cost::stamp_v2(&mut payload, None, None, None);
        l.push(rec("cost.call", payload, task.as_deref(), attempt))?;
        n += 1;
    }
    Ok(n)
}

// --- handoff checkpoints (G-P5·G-P16) ------------------------------------------------------

/// Largest handoff file collect reads (§8.3: 16 KiB).
const HANDOFF_MAX: usize = 16 * 1024;
/// §8.3 G-P6 field caps: decision text ≤ 512 B, ≤ 32 decisions, ≤ 8 refs.
const DECISION_TEXT_MAX: usize = 512;
const DECISIONS_MAX: usize = 32;
const LIST_MAX: usize = 32;
const LINE_MAX: usize = 500;
const OBJECTIVE_MAX: usize = 2000;
const REFS_MAX: usize = 8;

fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn all_strings<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
    match v {
        Value::String(s) => out.push(s),
        Value::Array(items) => items.iter().for_each(|i| all_strings(i, out)),
        Value::Object(map) => map.iter().for_each(|(k, v)| {
            out.push(k);
            all_strings(v, out);
        }),
        _ => {}
    }
}

/// The schema check of a parsed handoff (§8.3, `assets/schemas/handoff.schema.json`):
/// `Some(reason)` when invalid.
fn handoff_schema(map: &Map<String, Value>) -> Option<&'static str> {
    const ALLOWED: [&str; 12] = [
        "open_decisions",
        "rebuttals",
        "schema",
        "binding",
        "objective",
        "non_goals",
        "decisions",
        "remaining_criteria",
        "blockers",
        "evidence_refs",
        "uncommitted_diff_digest",
        "final",
    ];
    if map.keys().any(|k| !ALLOWED.contains(&k.as_str())) || map.get("schema") != Some(&json!(1)) {
        return Some("schema_invalid");
    }
    let Some(binding) = map.get("binding").and_then(Value::as_object) else {
        return Some("schema_invalid");
    };
    let rev = |key: &str| {
        binding
            .get(key)
            .is_some_and(|v| v.is_null() || v.as_u64().is_some())
    };
    if binding.len() != 5
        || !binding
            .get("invocation")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty() && s.len() <= 64)
        || binding.get("attempt").and_then(Value::as_u64).is_none()
        || !rev("spec_rev")
        || !rev("plan_rev")
        || !binding
            .get("sha")
            .and_then(Value::as_str)
            .is_some_and(|s| is_hex(s, 40) || is_hex(s, 64))
    {
        return Some("schema_invalid");
    }
    match map.get("objective").and_then(Value::as_str) {
        Some(s) if !s.is_empty() && s.len() <= OBJECTIVE_MAX => {}
        Some(s) if s.len() > OBJECTIVE_MAX => return Some("too_large"),
        _ => return Some("schema_invalid"),
    }
    for key in ["non_goals", "remaining_criteria", "blockers"] {
        match map.get(key) {
            None => {}
            Some(Value::Array(items)) => {
                if items.len() > LIST_MAX {
                    return Some("too_large");
                }
                for item in items {
                    match item.as_str() {
                        Some(s) if !s.is_empty() && s.len() <= LINE_MAX => {}
                        Some(s) if s.len() > LINE_MAX => return Some("too_large"),
                        _ => return Some("schema_invalid"),
                    }
                }
            }
            Some(_) => return Some("schema_invalid"),
        }
    }
    if let Some(decisions) = map.get("decisions") {
        let Some(items) = decisions.as_array() else {
            return Some("schema_invalid");
        };
        if items.len() > DECISIONS_MAX {
            return Some("too_large");
        }
        for item in items {
            let Some(d) = item.as_object() else {
                return Some("schema_invalid");
            };
            if d.keys().any(|k| k != "text" && k != "status")
                || !matches!(
                    d.get("status").and_then(Value::as_str),
                    Some("accepted" | "rejected" | "superseded")
                )
            {
                return Some("schema_invalid");
            }
            match d.get("text").and_then(Value::as_str) {
                Some(t) if !t.is_empty() && t.len() <= DECISION_TEXT_MAX => {}
                Some(t) if t.len() > DECISION_TEXT_MAX => return Some("too_large"),
                _ => return Some("schema_invalid"),
            }
        }
    }
    if let Some(refs) = map.get("evidence_refs") {
        let Some(items) = refs.as_array() else {
            return Some("schema_invalid");
        };
        if items.len() > REFS_MAX {
            return Some("too_large");
        }
        for item in items {
            let ok = item.as_object().is_some_and(|r| {
                r.len() == 2
                    && r.get("type")
                        .and_then(Value::as_str)
                        .is_some_and(|s| !s.is_empty() && s.len() <= 64)
                    && r.get("sha256")
                        .and_then(Value::as_str)
                        .is_some_and(|s| is_hex(s, 64))
            });
            if !ok {
                return Some("schema_invalid");
            }
        }
    }
    match map.get("uncommitted_diff_digest") {
        None | Some(Value::Null) => {}
        Some(Value::String(s)) if is_hex(s, 64) => {}
        Some(_) => return Some("schema_invalid"),
    }
    if map.get("final").is_some_and(|f| !f.is_boolean()) {
        return Some("schema_invalid");
    }
    if let Some(reason) = decisions_schema(map) {
        return Some(reason);
    }
    None
}

/// §35 3: `open_decisions[]` and `rebuttals[]` (both optional).
fn decisions_schema(map: &Map<String, Value>) -> Option<&'static str> {
    use af_core::decisions as d;
    let text = |v: Option<&Value>, max: usize| match v.and_then(Value::as_str) {
        Some(t) if !t.is_empty() && t.len() <= max => None,
        Some(t) if t.len() > max => Some("too_large"),
        _ => Some("schema_invalid"),
    };
    if let Some(items) = map.get("open_decisions") {
        let Some(items) = items.as_array() else {
            return Some("schema_invalid");
        };
        if items.len() > d::OPEN_DECISIONS_MAX {
            return Some("too_large");
        }
        let mut ids: Vec<&str> = Vec::new();
        for item in items {
            let Some(o) = item.as_object() else {
                return Some("schema_invalid");
            };
            if o.keys()
                .any(|k| !["id", "question", "options", "blocking"].contains(&k.as_str()))
                || !o.get("blocking").is_some_and(Value::is_boolean)
            {
                return Some("schema_invalid");
            }
            match o.get("id").and_then(Value::as_str) {
                Some(id) if d::valid_id(id) && !ids.contains(&id) => ids.push(id),
                _ => return Some("schema_invalid"),
            }
            if let Some(r) = text(o.get("question"), d::QUESTION_MAX) {
                return Some(r);
            }
            if let Some(options) = o.get("options") {
                let Some(options) = options.as_array() else {
                    return Some("schema_invalid");
                };
                if options.len() > d::OPTIONS_MAX {
                    return Some("too_large");
                }
                for option in options {
                    if let Some(r) = text(Some(option), d::OPTION_MAX) {
                        return Some(r);
                    }
                }
            }
        }
    }
    if let Some(items) = map.get("rebuttals") {
        let Some(items) = items.as_array() else {
            return Some("schema_invalid");
        };
        if items.len() > d::REBUTTALS_MAX {
            return Some("too_large");
        }
        for item in items {
            let Some(o) = item.as_object() else {
                return Some("schema_invalid");
            };
            if o.len() != 3
                || !o
                    .get("review_seq")
                    .and_then(Value::as_u64)
                    .is_some_and(|n| n >= 1)
                || !o
                    .get("finding_ref")
                    .and_then(Value::as_str)
                    .is_some_and(d::valid_finding_ref)
            {
                return Some("schema_invalid");
            }
            if let Some(r) = text(o.get("reason"), d::REASON_MAX) {
                return Some(r);
            }
        }
    }
    None
}

/// §35 3·4: the checks that need the ledger — the bound sha (the current
/// one, or an earlier clean tree of the same invocation), every rebuttal's
/// `review_seq` a `request-changes` review of this run, and the blocking
/// decisions open at once within `max_open`. `Ok(bound sha)` when valid.
fn ledger_checks(
    records: &[Record],
    map: &Map<String, Value>,
    binding: &Value,
) -> Result<Option<String>, &'static str> {
    let given = map.get("binding").cloned().unwrap_or(Value::Null);
    let mut without_sha = given.clone();
    let mut current = binding.clone();
    if let (Some(a), Some(b)) = (without_sha.as_object_mut(), current.as_object_mut()) {
        a.remove("sha");
        b.remove("sha");
    }
    if without_sha != current {
        return Err("stale_binding");
    }
    let sha = given["sha"].as_str().map(str::to_owned);
    if given["sha"] != binding["sha"] {
        // An earlier clean tree recorded in the active invocation.
        let state = fold(records);
        let entered = state.active().map_or(u64::MAX, |i| i.entered);
        let earlier = records.iter().any(|r| {
            r.seq > entered
                && matches!(&r.payload, Payload::EvidenceTree(t)
                    if t.clean && Some(t.sha.as_str()) == sha.as_deref())
        });
        if !earlier {
            return Err("stale_binding");
        }
    }
    for item in map
        .get("rebuttals")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let seq = item["review_seq"].as_u64().unwrap_or(0);
        let requesting = records.iter().any(|r| {
            r.seq == seq
                && matches!(&r.payload, Payload::EvidenceReview(v)
                    if v.verdict == af_core::record::ReviewVerdict::RequestChanges)
        });
        if !requesting {
            return Err("unknown_review_seq");
        }
    }
    let max_open = fold(records)
        .policy()
        .and_then(|p| p.limits.decisions)
        .map(|d| d.max_open as usize);
    if let Some(max_open) = max_open {
        let known: Vec<&str> = af_core::decisions::opened(records)
            .iter()
            .map(|(_, d)| d.id.as_str())
            .collect();
        let new_blocking = map
            .get("open_decisions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|d| d["blocking"] == json!(true))
            .filter(|d| !d["id"].as_str().is_some_and(|id| known.contains(&id)))
            .count();
        if af_core::decisions::open_blocking(records).len() + new_blocking > max_open {
            return Err("too_many_open_decisions");
        }
    }
    Ok(sha)
}

/// The binding a handoff written now must name (§8.3 G-P16):
/// `{invocation, attempt, spec_rev, plan_rev, sha}` of the active
/// invocation, the latest attempt, the latest spec and plan revs and the
/// latest clean tree (the integration base before any commit).
fn current_binding(records: &[Record], attempt: u64) -> Value {
    let state = fold(records);
    let invocation = state.active().map(|i| i.id.clone());
    let spec_rev = af_core::next::spec_latest(records).map(|(rev, _)| rev);
    let plan_rev = records.iter().rev().find_map(|r| match &r.payload {
        Payload::PlanValidated(p) => Some(p.rev),
        _ => None,
    });
    let base = records.iter().find_map(|r| match &r.payload {
        Payload::RunCreated(c) => Some(c.integration_base_oid.clone()),
        _ => None,
    });
    let sha = records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::EvidenceTree(t) => Some(t),
            _ => None,
        })
        .filter(|t| t.clean && t.sha == t.diff.target_oid && t.diff.target_oid != t.diff.base_oid)
        .map(|t| t.sha.clone())
        .or(base);
    json!({"invocation": invocation, "attempt": attempt, "spec_rev": spec_rev,
           "plan_rev": plan_rev, "sha": sha})
}

/// Why a handoff is invalid (closed words: `handoff.written.reason` is
/// checked like every free string, and these carry no agent text); when
/// valid, the clean tree sha it is bound to.
pub(crate) fn handoff_invalid(
    records: &[Record],
    bytes: &[u8],
    binding: &Value,
) -> Result<Option<String>, &'static str> {
    match handoff_shape(bytes) {
        Some(reason) => Err(reason),
        None => {
            let value: Value = serde_json::from_slice(bytes).map_err(|_| "schema_invalid")?;
            let map = value.as_object().ok_or("schema_invalid")?;
            ledger_checks(records, map, binding)
        }
    }
}

/// The ledger-free checks of a handoff's bytes.
pub(crate) fn handoff_shape(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() > HANDOFF_MAX {
        return Some("too_large");
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Some("schema_invalid");
    };
    if af_core::secret::secret_shaped(text).is_some() {
        return Some("secret_shaped");
    }
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Some("schema_invalid");
    };
    // The parsed strings too: an escaped secret is still a secret (L2).
    let mut strings = Vec::new();
    all_strings(&value, &mut strings);
    if strings
        .iter()
        .any(|s| af_core::secret::secret_shaped(s).is_some())
    {
        return Some("secret_shaped");
    }
    let Some(map) = value.as_object() else {
        return Some("schema_invalid");
    };
    if let Some(reason) = handoff_schema(map) {
        return Some(reason);
    }
    None
}

/// Record a new checkpoint of `<ws>/.agent-flow-scratch/handoff.json` when
/// its bytes changed since the last `handoff.written`; a valid one is
/// copied to `runs/<run>/handoff/<sha256>.json` (the render input, §8.3
/// v2.10.14 — the worktree file is never read at render time).
fn collect_handoff(l: &mut impl Ledger, ws: &Path) -> Result<Option<Value>, Fail> {
    let path = ws.join(".agent-flow-scratch").join("handoff.json");
    let bytes = match af_install::fsutil::read_regular(&path) {
        Ok(Some(bytes)) => bytes,
        _ => return Ok(None),
    };
    // The handoff of the integration workspace is the run's host session's:
    // its own attempt, never a slice's reservation made after it (INV-7,
    // proposal orchestrate-mode §2, unit brief O9).
    let Some((task, attempt)) =
        af_core::next::session_reserved(l.records()).map(|a| (a.task.clone(), a.attempt))
    else {
        return Ok(None);
    };
    collect_handoff_bytes(l, bytes, &task, attempt)
}

pub(crate) fn collect_handoff_bytes(
    l: &mut impl Ledger,
    bytes: Vec<u8>,
    task: &str,
    attempt: u64,
) -> Result<Option<Value>, Fail> {
    let digest = sha256_hex(&bytes);
    let mine: Vec<&Record> = l
        .records()
        .iter()
        .filter(|r| matches!(r.payload, Payload::HandoffWritten(_)) && r.attempt == Some(attempt))
        .collect();
    // Unchanged since the last checkpoint (of any attempt: a file an earlier
    // attempt left is that attempt's handoff, not a new one).
    let latest = l.records().iter().rev().find_map(|r| match &r.payload {
        Payload::HandoffWritten(h) => Some(h.sha256.clone()),
        _ => None,
    });
    if latest.as_deref() == Some(digest.as_str()) {
        return Ok(None);
    }
    let binding = current_binding(l.records(), attempt);
    let checked = handoff_invalid(l.records(), &bytes, &binding);
    let reason = checked.as_ref().err().copied();
    let bound = checked.ok().flatten();
    let parsed: Option<Value> = reason
        .is_none()
        .then(|| serde_json::from_slice(&bytes).ok())
        .flatten();
    let is_final = reason.is_none()
        && serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|v| v.get("final").and_then(Value::as_bool))
            .unwrap_or(false);
    if reason.is_none() {
        l.write("handoff", &format!("{digest}.json"), &bytes)?;
    }
    let decisions_on = fold(l.records())
        .policy()
        .is_some_and(|p| p.limits.decisions.is_some());
    let mut payload = json!({
        "path": ".agent-flow-scratch/handoff.json", "sha256": digest,
        "checkpoint_seq": mine.len() + 1, "final": is_final, "valid": reason.is_none(), "reason": reason,
    });
    // §35 4: what a valid handoff binds and states (the exit attestation).
    if decisions_on && let Some(sha) = &bound {
        payload["binding_sha"] = json!(sha);
        if let Some(n) = parsed
            .as_ref()
            .and_then(|v| v.get("open_decisions"))
            .and_then(Value::as_array)
            .map(Vec::len)
        {
            payload["open_decisions"] = json!(n);
        }
    }
    let seq = l.push(rec(
        "handoff.written",
        payload.clone(),
        Some(task),
        Some(attempt),
    ))?;
    // §35 5: each new decision id once (the first record is the answer's target).
    let mut ignored = Vec::new();
    if decisions_on && let Some(value) = &parsed {
        let mut non_blocking = af_core::decisions::opened(l.records())
            .iter()
            .filter(|(_, d)| !d.blocking)
            .count();
        for d in value["open_decisions"].as_array().into_iter().flatten() {
            let id = d["id"].as_str().unwrap_or_default().to_owned();
            if af_core::decisions::opened(l.records())
                .iter()
                .any(|(_, o)| o.id == id)
            {
                ignored.push(id);
                continue;
            }
            let blocking = d["blocking"] == json!(true);
            if !blocking {
                if non_blocking >= af_core::decisions::NON_BLOCKING_PER_RUN_MAX {
                    ignored.push(id);
                    continue;
                }
                non_blocking += 1;
            }
            l.push(rec(
                "decision.opened",
                json!({"id": id, "question": d["question"], "options": d.get("options").cloned().unwrap_or(json!([])),
                       "blocking": blocking, "handoff_seq": seq}),
                Some(task),
                Some(attempt),
            ))?;
        }
    }
    if !ignored.is_empty() {
        payload["decisions_ignored"] = json!(ignored);
    }
    Ok(Some(payload))
}

/// Move the hook spool `<ws>/.agent-flow-scratch/renders.jsonl` into facts
/// (§33.1·§33.10): a SessionStart line is a `session.generation` (the
/// session's previous generation + 1), and any line naming a recorded
/// `render.emitted` of its attempt is a `render.submitted` stamped with the
/// session's generation at that point. Lines are untrusted routing data;
/// each is taken once (`line` on both facts is the
/// watermark — every fact records its spool line index).
fn tail_snapshot(records: &[Record]) -> Option<(u64, String)> {
    records.last().map(|r| (r.seq, r.hash.clone()))
}

struct CollectorIds {
    task: Option<String>,
    attempt: Option<u64>,
    invocation: Option<String>,
    session_id: Option<String>,
    generation: Option<u64>,
}

impl CollectorIds {
    const fn empty() -> Self {
        Self {
            task: None,
            attempt: None,
            invocation: None,
            session_id: None,
            generation: None,
        }
    }

    fn with_session(session_id: Option<String>) -> Self {
        Self {
            session_id,
            ..Self::empty()
        }
    }
}

fn push_collector_diag(
    diag_out: &mut Option<&mut Vec<crate::diag::CollectorDraft>>,
    run: Option<&str>,
    fact_kind: &str,
    spool_line: Option<u64>,
    verdict_category: crate::diag::VerdictCategory,
    reason_code: crate::diag::ReasonCode,
    records: &[Record],
) {
    push_collector_diag_full(
        diag_out,
        run,
        (fact_kind, spool_line),
        verdict_category,
        reason_code,
        CollectorIds::empty(),
        records,
    );
}

fn push_collector_diag_full(
    diag_out: &mut Option<&mut Vec<crate::diag::CollectorDraft>>,
    run: Option<&str>,
    target: (&str, Option<u64>),
    verdict_category: crate::diag::VerdictCategory,
    reason_code: crate::diag::ReasonCode,
    ids: CollectorIds,
    records: &[Record],
) {
    let Some(out) = diag_out.as_deref_mut() else {
        return;
    };
    let Some(run) = run.filter(|r| !r.is_empty()) else {
        return;
    };
    out.push(crate::diag::CollectorDraft {
        run: run.to_owned(),
        fact_kind: target.0.to_owned(),
        spool_line: target.1,
        verdict_category,
        reason_code,
        task: ids.task,
        attempt: ids.attempt,
        invocation: ids.invocation,
        session_id: ids.session_id,
        generation: ids.generation,
        seq_hash: tail_snapshot(records),
    });
}

fn is_generation_only_no_render(v: &Value, start: bool) -> bool {
    start
        && v.as_object().is_some_and(|m| {
            m.get("invocation") == Some(&Value::Null)
                && m.get("attempt") == Some(&Value::Null)
                && m.get("bytes") == Some(&Value::Null)
                && m.get("sha256") == Some(&Value::Null)
        })
}

fn generation_count(records: &[Record], session: Option<&str>) -> u64 {
    session.map_or(0, |id| {
        records
            .iter()
            .filter(|r| matches!(&r.payload, Payload::SessionGeneration(g) if g.session_id == id))
            .count() as u64
    })
}

struct PreCompactCtx<'a> {
    v: &'a Value,
    index: u64,
    next_compacting: u64,
    session: Option<&'a str>,
    raw_session: Option<String>,
    run_name: Option<&'a str>,
}

fn collect_pre_compact_line(
    l: &mut impl Ledger,
    ctx: PreCompactCtx<'_>,
    diag_out: &mut Option<&mut Vec<crate::diag::CollectorDraft>>,
) -> Result<bool, Fail> {
    use crate::diag::{ReasonCode, VerdictCategory};

    if ctx.index < ctx.next_compacting {
        push_collector_diag_full(
            diag_out,
            ctx.run_name,
            ("session.compacting", Some(ctx.index)),
            VerdictCategory::CollectionSkipped,
            ReasonCode::CompactingWatermarkSkipped,
            CollectorIds::with_session(ctx.raw_session),
            l.records(),
        );
        return Ok(false);
    }
    let Some(id) = ctx.session else {
        push_collector_diag_full(
            diag_out,
            ctx.run_name,
            ("session.compacting", Some(ctx.index)),
            VerdictCategory::CollectionSkipped,
            ReasonCode::CompactingUnboundOrSecret,
            CollectorIds::with_session(ctx.raw_session),
            l.records(),
        );
        return Ok(false);
    };
    let Some(trigger) = ctx.v["trigger"]
        .as_str()
        .filter(|t| matches!(*t, "manual" | "auto"))
    else {
        push_collector_diag_full(
            diag_out,
            ctx.run_name,
            ("session.compacting", Some(ctx.index)),
            VerdictCategory::CollectionSkipped,
            ReasonCode::InvalidCompactTrigger,
            CollectorIds::with_session(Some(id.to_owned())),
            l.records(),
        );
        return Ok(false);
    };
    if let Err(err) = l.push(rec(
        "session.compacting",
        json!({"session_id": id, "trigger": trigger, "line": ctx.index}),
        None,
        None,
    )) {
        push_collector_diag_full(
            diag_out,
            ctx.run_name,
            ("common", Some(ctx.index)),
            VerdictCategory::HookError,
            ReasonCode::LedgerAppendFailed,
            CollectorIds::with_session(Some(id.to_owned())),
            l.records(),
        );
        return Err(err);
    }
    push_collector_diag_full(
        diag_out,
        ctx.run_name,
        ("session.compacting", Some(ctx.index)),
        VerdictCategory::Observed,
        ReasonCode::CollectedToLedger,
        CollectorIds::with_session(Some(id.to_owned())),
        l.records(),
    );
    Ok(true)
}

fn collect_submissions_with_diag(
    l: &mut impl Ledger,
    root: &Path,
    ws: &Path,
    mut diag_out: Option<&mut Vec<crate::diag::CollectorDraft>>,
) -> Result<usize, Fail> {
    use crate::diag::{ReasonCode, VerdictCategory};

    let run_name = root.file_name().and_then(|n| n.to_str());
    let path = ws.join(".agent-flow-scratch").join("renders.jsonl");
    let bytes = match af_install::fsutil::read_regular(&path) {
        Ok(Some(bytes)) => bytes,
        _ => {
            push_collector_diag(
                &mut diag_out,
                run_name,
                "common",
                None,
                VerdictCategory::CollectionSkipped,
                ReasonCode::SpoolReadFailed,
                l.records(),
            );
            return Ok(0);
        }
    };
    // One watermark per fact kind (Codex review P2): a line that yields a
    // generation and a submission resumes the missing one after a crash
    // between the two appends, without a second generation.
    let next_generation = spool_watermark(l.records(), |p| match p {
        Payload::SessionGeneration(g) => Some(g.line),
        _ => None,
    });
    let next_submission = spool_watermark(l.records(), |p| match p {
        Payload::RenderSubmitted(s) => Some(s.line),
        _ => None,
    });
    let next_compacting = spool_watermark(l.records(), |p| match p {
        Payload::SessionCompacting(c) => Some(c.line),
        _ => None,
    });
    let next_line = next_generation.min(next_submission).min(next_compacting);
    // A spool session id is untrusted: only an id of this run's binding log
    // that is not secret-shaped is ever written (AGENTS.md, Codex review P1).
    let bound: Vec<String> = match (
        root.parent().and_then(Path::parent).and_then(Path::parent),
        run_name,
    ) {
        (Some(common), Some(run)) => af_boundary::binding::read_run(common, run)
            .into_iter()
            .map(|b| b.session_id)
            .collect(),
        _ => Vec::new(),
    };
    let mut added = 0;
    let lines: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
    let trailing_eof_empty = bytes.ends_with(b"\n");
    for (raw_idx, text) in lines.iter().enumerate() {
        if trailing_eof_empty && raw_idx + 1 == lines.len() && text.is_empty() {
            continue;
        }
        let index = raw_idx as u64;
        if index < next_line {
            push_collector_diag(
                &mut diag_out,
                run_name,
                "common",
                Some(index),
                VerdictCategory::CollectionSkipped,
                ReasonCode::CommonPreWatermarkSkipped,
                l.records(),
            );
            continue;
        }
        if text.is_empty() {
            push_collector_diag(
                &mut diag_out,
                run_name,
                "common",
                Some(index),
                VerdictCategory::CollectionSkipped,
                ReasonCode::EmptyLineSkipped,
                l.records(),
            );
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(text) else {
            push_collector_diag(
                &mut diag_out,
                run_name,
                "common",
                Some(index),
                VerdictCategory::CollectionSkipped,
                ReasonCode::JsonParseError,
                l.records(),
            );
            continue;
        };
        if v["schema"] != 1 {
            push_collector_diag(
                &mut diag_out,
                run_name,
                "common",
                Some(index),
                VerdictCategory::CollectionSkipped,
                ReasonCode::SchemaMismatch,
                l.records(),
            );
            continue;
        }
        let raw_session = v["session_id"].as_str().map(str::to_owned);
        let session = v["session_id"].as_str().filter(|s| {
            bound.iter().any(|b| b == s) && af_core::secret::secret_shaped(s).is_none()
        });
        if v["event"] == "pre_compact" {
            if collect_pre_compact_line(
                l,
                PreCompactCtx {
                    v: &v,
                    index,
                    next_compacting,
                    session,
                    raw_session,
                    run_name,
                },
                &mut diag_out,
            )? {
                added += 1;
            }
            continue;
        }
        let (channel, start) = match (v["event"].as_str(), v["channel"].as_str()) {
            (None | Some("bind"), Some("continue_context")) => ("continue_context", false),
            (Some("session_start"), Some("session_render")) => ("session_render", true),
            _ => {
                push_collector_diag_full(
                    &mut diag_out,
                    run_name,
                    ("common", Some(index)),
                    VerdictCategory::CollectionSkipped,
                    ReasonCode::UnsupportedEventOrChannelSkipped,
                    CollectorIds::with_session(raw_session),
                    l.records(),
                );
                continue;
            }
        };
        if start && index < next_generation {
            push_collector_diag_full(
                &mut diag_out,
                run_name,
                ("session.generation", Some(index)),
                VerdictCategory::CollectionSkipped,
                ReasonCode::GenerationWatermarkSkipped,
                CollectorIds::with_session(raw_session.clone()),
                l.records(),
            );
        } else if start && index >= next_generation {
            let Some(id) = session else {
                push_collector_diag_full(
                    &mut diag_out,
                    run_name,
                    ("session.generation", Some(index)),
                    VerdictCategory::CollectionSkipped,
                    ReasonCode::GenerationUnboundOrSecret,
                    CollectorIds::with_session(raw_session),
                    l.records(),
                );
                continue;
            };
            let Some(cause) = v["cause"]
                .as_str()
                .filter(|c| matches!(*c, "compact" | "resume"))
            else {
                push_collector_diag_full(
                    &mut diag_out,
                    run_name,
                    ("session.generation", Some(index)),
                    VerdictCategory::CollectionSkipped,
                    ReasonCode::InvalidGenerationCause,
                    CollectorIds::with_session(Some(id.to_owned())),
                    l.records(),
                );
                continue;
            };
            let generation = generation_count(l.records(), Some(id)) + 1;
            if let Err(err) = l.push(rec(
                "session.generation",
                json!({"session_id": id, "generation": generation, "cause": cause, "source": "hook",
                       "line": index}),
                None,
                None,
            )) {
                push_collector_diag_full(
                    &mut diag_out,
                    run_name,
                    ("common", Some(index)),
                    VerdictCategory::HookError,
                    ReasonCode::LedgerAppendFailed,
                    CollectorIds {
                        session_id: Some(id.to_owned()),
                        generation: Some(generation),
                        ..CollectorIds::empty()
                    },
                    l.records(),
                );
                return Err(err);
            }
            added += 1;
            push_collector_diag_full(
                &mut diag_out,
                run_name,
                ("session.generation", Some(index)),
                VerdictCategory::Observed,
                ReasonCode::CollectedToLedger,
                CollectorIds {
                    session_id: Some(id.to_owned()),
                    generation: Some(generation),
                    ..CollectorIds::empty()
                },
                l.records(),
            );
        }
        let (Some(invocation), Some(attempt), Some(size), Some(sha)) = (
            v["invocation"].as_str(),
            v["attempt"].as_u64(),
            v["bytes"].as_u64(),
            v["sha256"].as_str(),
        ) else {
            let (cat, reason) = if is_generation_only_no_render(&v, start) {
                (
                    VerdictCategory::NormalExcluded,
                    ReasonCode::GenerationOnlyNoRender,
                )
            } else {
                (
                    VerdictCategory::CollectionRejected,
                    ReasonCode::MalformedSubmission,
                )
            };
            push_collector_diag_full(
                &mut diag_out,
                run_name,
                ("render.submitted", Some(index)),
                cat,
                reason,
                CollectorIds {
                    attempt: v["attempt"].as_u64(),
                    invocation: v["invocation"].as_str().map(str::to_owned),
                    session_id: raw_session,
                    ..CollectorIds::empty()
                },
                l.records(),
            );
            continue;
        };
        if index < next_submission {
            push_collector_diag_full(
                &mut diag_out,
                run_name,
                ("render.submitted", Some(index)),
                VerdictCategory::CollectionSkipped,
                ReasonCode::SubmissionWatermarkSkipped,
                CollectorIds {
                    attempt: Some(attempt),
                    invocation: Some(invocation.to_owned()),
                    session_id: raw_session,
                    ..CollectorIds::empty()
                },
                l.records(),
            );
            continue;
        }
        if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            push_collector_diag_full(
                &mut diag_out,
                run_name,
                ("render.submitted", Some(index)),
                VerdictCategory::CollectionRejected,
                ReasonCode::InvalidSha256,
                CollectorIds {
                    attempt: Some(attempt),
                    invocation: Some(invocation.to_owned()),
                    session_id: raw_session,
                    ..CollectorIds::empty()
                },
                l.records(),
            );
            continue;
        }
        let task = l.records().iter().find_map(|r| match &r.payload {
            Payload::RenderEmitted(e)
                if e.invocation == invocation && e.attempt == Some(attempt) =>
            {
                r.task.clone()
            }
            _ => None,
        });
        let Some(task) = task else {
            push_collector_diag_full(
                &mut diag_out,
                run_name,
                ("render.submitted", Some(index)),
                VerdictCategory::CollectionRejected,
                ReasonCode::NoMatchingRenderEmitted,
                CollectorIds {
                    attempt: Some(attempt),
                    invocation: Some(invocation.to_owned()),
                    session_id: raw_session,
                    ..CollectorIds::empty()
                },
                l.records(),
            );
            continue;
        };
        // An unknown scope is not widened to `full` (§33.13).
        let scope = match v.get("scope") {
            None => "full",
            Some(s) => match s.as_str() {
                Some(
                    s @ ("full" | "reasons_elided" | "spec_elided" | "suffix" | "pointer"
                    | "reference"),
                ) => s,
                _ => {
                    push_collector_diag_full(
                        &mut diag_out,
                        run_name,
                        ("render.submitted", Some(index)),
                        VerdictCategory::CollectionRejected,
                        ReasonCode::InvalidSubmitScope,
                        CollectorIds {
                            task: Some(task),
                            attempt: Some(attempt),
                            invocation: Some(invocation.to_owned()),
                            session_id: raw_session,
                            ..CollectorIds::empty()
                        },
                        l.records(),
                    );
                    continue;
                }
            },
        };
        let generation = generation_count(l.records(), session);
        if let Err(err) = l.push(rec(
            "render.submitted",
            json!({"invocation": invocation, "attempt": attempt, "channel": channel,
                   "bytes": size, "sha256": sha, "generation": generation, "scope": scope,
                   "line": index}),
            Some(&task),
            Some(attempt),
        )) {
            push_collector_diag_full(
                &mut diag_out,
                run_name,
                ("common", Some(index)),
                VerdictCategory::HookError,
                ReasonCode::LedgerAppendFailed,
                CollectorIds {
                    task: Some(task),
                    attempt: Some(attempt),
                    invocation: Some(invocation.to_owned()),
                    session_id: raw_session,
                    generation: Some(generation),
                },
                l.records(),
            );
            return Err(err);
        }
        added += 1;
        push_collector_diag_full(
            &mut diag_out,
            run_name,
            ("render.submitted", Some(index)),
            VerdictCategory::Observed,
            ReasonCode::CollectedToLedger,
            CollectorIds {
                task: Some(task),
                attempt: Some(attempt),
                invocation: Some(invocation.to_owned()),
                session_id: raw_session,
                generation: Some(generation),
            },
            l.records(),
        );
    }
    Ok(added)
}

/// Move the read spool `<ws>/.agent-flow-scratch/reads.jsonl` into
/// `skill.read` facts (§32.x `feat/1b-skill-index`): a line names a file of
/// an index node's pinned skill copy; it is kept only from a session of this
/// run's binding log, for a recorded attempt, and for a pinned file (its
/// digest is the pin's). Untrusted routing data; each line is taken once.
fn collect_reads(l: &mut impl Ledger, root: &Path, ws: &Path) -> Result<usize, Fail> {
    let path = ws
        .join(".agent-flow-scratch")
        .join(af_boundary::spool::READS);
    let bytes = match af_install::fsutil::read_regular(&path) {
        Ok(Some(bytes)) => bytes,
        _ => return Ok(0),
    };
    let next_line = spool_watermark(l.records(), |p| match p {
        Payload::SkillRead(r) => Some(r.line),
        _ => None,
    });
    let Some(bundle) = l.records().iter().find_map(|r| match &r.payload {
        Payload::BundlePinned(b) => Some(b.clone()),
        _ => None,
    }) else {
        return Ok(0);
    };
    let (Some(common), Some(run)) = (
        root.parent().and_then(Path::parent).and_then(Path::parent),
        root.file_name().and_then(|n| n.to_str()),
    ) else {
        return Ok(0);
    };
    let bound: Vec<String> = af_boundary::binding::read_run(common, run)
        .into_iter()
        .map(|b| b.session_id)
        .collect();
    let Ok(dir) = RunDir::open(common, run) else {
        return Ok(0);
    };
    let mut added = 0;
    for (index, text) in bytes.split(|b| *b == b'\n').enumerate() {
        let index = index as u64;
        if index < next_line || text.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(text) else {
            continue;
        };
        let session_ok = v["session_id"].as_str().is_some_and(|s| {
            bound.iter().any(|b| b == s) && af_core::secret::secret_shaped(s).is_none()
        });
        let (true, 1, Some(attempt), Some(file)) = (
            session_ok,
            v["schema"].as_u64().unwrap_or(0),
            v["attempt_hint"].as_u64(),
            v["file"].as_str(),
        ) else {
            continue;
        };
        let Some((skill, rel)) = file.split_once('/') else {
            continue;
        };
        let Some(pin) = bundle.skills.get(skill) else {
            continue;
        };
        let want = if rel == "SKILL.md" {
            Some(pin.sha256.clone())
        } else {
            pin.inject
                .iter()
                .chain(&pin.files)
                .find(|f| f.path == rel)
                .map(|f| f.sha256.clone())
        };
        let Some(sha) = want else {
            continue;
        };
        let Some(_copy) = read_tree_copy(&dir, skill, rel)
            .ok()
            .flatten()
            .filter(|b| sha256_hex(b) == sha)
        else {
            continue;
        };
        let (invocation, task) = match l.records().iter().rev().find_map(|r| match &r.payload {
            Payload::RenderEmitted(e)
                if e.attempt == Some(attempt) && e.role == af_core::record::RenderRole::Worker =>
            {
                Some((e.invocation.clone(), r.task.clone()))
            }
            _ => None,
        }) {
            Some((inv, Some(task))) => (inv, task),
            _ => continue,
        };
        let offset = v["offset"].as_u64();
        let limit = v["limit"].as_u64();
        // The request and local copy cannot establish what the host returned.
        // Require both an explicit complete range and matching returned bytes;
        // missing metadata stays conservatively non-full (§32.x, #181).
        let reported = match (
            v["start_line"].as_u64(),
            v["num_lines"].as_u64(),
            v["total_lines"].as_u64(),
        ) {
            (Some(start), Some(n), Some(total)) => Some(start == 1 && total > 0 && n == total),
            _ => None,
        };
        let same_bytes = v["content_sha256"].as_str().map(|d| d == sha);
        let whole = reported == Some(true) && same_bytes == Some(true);
        let coverage = if whole { "full" } else { "partial" };
        l.push(rec(
            "skill.read",
            json!({"invocation": invocation, "attempt": attempt, "skill": skill, "file": rel,
                   "sha256": sha, "offset": offset, "limit": limit, "coverage": coverage,
                   "line": index}),
            Some(&task),
            Some(attempt),
        ))?;
        added += 1;
    }
    Ok(added)
}

/// One past the highest spool line a fact kind recorded (0 when none):
/// one watermark per fact kind, so a line that yields several facts resumes
/// the missing ones after a crash between appends (Codex review P2).
fn spool_watermark(records: &[Record], line: impl Fn(&Payload) -> Option<u64>) -> u64 {
    records
        .iter()
        .filter_map(|r| line(&r.payload).map(|n| n + 1))
        .max()
        .unwrap_or(0)
}

type Excerpt = render::HandoffExcerpt;

/// The latest valid handoff from its run-dir snapshot: `(attempt,
/// objective, [(label, text)])` — remaining criteria and accepted decisions.
/// A snapshot that is gone or broke its digest is `(attempt, why)` (#111 P4):
/// named in S5, never silently dropped and never carried.
fn handoff_excerpt(
    records: &[Record],
    dir: &RunDir,
) -> Option<Result<Excerpt, (u64, &'static str)>> {
    let (attempt, digest) = records.iter().rev().find_map(|r| match &r.payload {
        Payload::HandoffWritten(h) if h.valid => Some((r.attempt?, h.sha256.clone())),
        _ => None,
    })?;
    let bytes = match dir.read_in("handoff", &format!("{digest}.json")) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Some(Err((attempt, "missing"))),
        Err(_) => return Some(Err((attempt, "unreadable"))),
    };
    if sha256_hex(&bytes) != digest {
        return Some(Err((attempt, "changed")));
    }
    Some(handoff_lines(attempt, &bytes).ok_or((attempt, "unreadable")))
}

fn handoff_lines(attempt: u64, bytes: &[u8]) -> Option<Excerpt> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    let objective = value["objective"].as_str()?.to_owned();
    let mut lines = Vec::new();
    for item in value["remaining_criteria"].as_array().into_iter().flatten() {
        if let Some(s) = item.as_str() {
            lines.push(("remaining", s.to_owned()));
        }
    }
    for d in value["decisions"].as_array().into_iter().flatten() {
        if d["status"] == "accepted"
            && let Some(s) = d["text"].as_str()
        {
            lines.push(("decision", s.to_owned()));
        }
    }
    Some((attempt, objective, lines))
}

/// The observation half: cost confirmations and handoff checkpoints.
pub fn collect(
    l: &mut impl Ledger,
    root: &Path,
    ws: Option<&Path>,
    observed: &mut Map<String, Value>,
) -> Result<(), Fail> {
    collect_with_diag(l, root, ws, observed, None)
}

pub(crate) fn collect_with_diag(
    l: &mut impl Ledger,
    root: &Path,
    ws: Option<&Path>,
    observed: &mut Map<String, Value>,
    diag_out: Option<&mut Vec<crate::diag::CollectorDraft>>,
) -> Result<(), Fail> {
    let confirmed = confirm_host_calls(l, root, false)?;
    if confirmed > 0 {
        observed.insert("cost_confirmed".into(), json!(confirmed));
    }
    if let Some(ws) = ws {
        let submitted = collect_submissions_with_diag(l, root, ws, diag_out)?;
        if submitted > 0 {
            observed.insert("render_submitted".into(), json!(submitted));
        }
        let read = collect_reads(l, root, ws)?;
        if read > 0 {
            observed.insert("skill_read".into(), json!(read));
        }
    }
    if let Some(ws) = ws
        && let Some(h) = collect_handoff(l, ws)?
    {
        let mut seen = json!({"valid": h["valid"], "checkpoint_seq": h["checkpoint_seq"]});
        // §35 3: why a handoff was not taken, and the ids it re-declared.
        if !h["reason"].is_null() {
            seen["reason"] = h["reason"].clone();
        }
        if let Some(ignored) = h.get("decisions_ignored") {
            seen["decisions_ignored"] = ignored.clone();
        }
        observed.insert("handoff".into(), seen);
    }
    Ok(())
}

// --- render -------------------------------------------------------------------------------

/// How a bundle member read compares to its pin (§33.3, 2026-10-28):
/// `same`, `mismatch` (other bytes, or a non-regular file / symlink in its
/// place), `missing`, or `unreadable` (the read itself failed — EIO,
/// permission — the re-evaluable `io`, never a new digest).
pub fn member_state(read: std::io::Result<Option<Vec<u8>>>, pinned: &str) -> BundleState {
    match read {
        Ok(Some(bytes)) if sha256_hex(&bytes) == pinned => BundleState::Same,
        Ok(Some(_)) => BundleState::Mismatch,
        Ok(None) => BundleState::Missing,
        Err(e) => match e.raw_os_error() {
            Some(code)
                if code == rustix::io::Errno::LOOP.raw_os_error()
                    || code == rustix::io::Errno::NOTDIR.raw_os_error()
                    || code == rustix::io::Errno::ISDIR.raw_os_error() =>
            {
                BundleState::Mismatch
            }
            Some(_) => BundleState::Unreadable,
            None => BundleState::Mismatch,
        },
    }
}

/// The worse of two member states: a changed member makes the bundle
/// invalid whatever else could not be read.
pub fn worse(a: BundleState, b: BundleState) -> BundleState {
    let rank = |s: BundleState| match s {
        BundleState::Same => 0,
        BundleState::Unreadable => 1,
        BundleState::Missing => 2,
        BundleState::Mismatch => 3,
    };
    if rank(b) > rank(a) { b } else { a }
}

/// The attached skills' bundle copies against their pins (v2.10.14 PR #25
/// review): attached copies are bundle members (`bundle_invalid`).
pub fn skill_copies_state(dir: &RunDir, records: &[Record]) -> BundleState {
    let Some(bundle) = records.iter().find_map(|r| match &r.payload {
        Payload::BundlePinned(b) => Some(b),
        _ => None,
    }) else {
        return BundleState::Same;
    };
    let mut state = BundleState::Same;
    for placed in bundle.skills_placements.values() {
        for (name, sha, _, _) in placed {
            let read = dir.read_in("bundle", &format!("skill-{name}.md"));
            state = worse(state, member_state(read, sha));
            let files = bundle
                .skills
                .get(name)
                .map(|p| p.inject.as_slice())
                .unwrap_or_default();
            for (k, file) in files.iter().enumerate() {
                let read = dir.read_in("bundle", &inject_copy(name, k));
                state = worse(state, member_state(read, &file.sha256));
            }
        }
    }
    // §32.x `feat/1b-skill-index`: an index node's directory copies too.
    for (node, form) in &bundle.skills_form {
        if form != "index" {
            continue;
        }
        for (name, sha, _, _) in bundle.skills_placements.get(node).into_iter().flatten() {
            let Some(pin) = bundle.skills.get(name) else {
                continue;
            };
            let files = std::iter::once(("SKILL.md", sha.as_str()))
                .chain(
                    pin.inject
                        .iter()
                        .map(|f| (f.path.as_str(), f.sha256.as_str())),
                )
                .chain(
                    pin.files
                        .iter()
                        .map(|f| (f.path.as_str(), f.sha256.as_str())),
                );
            for (path, want) in files {
                state = worse(state, member_state(read_tree_copy(dir, name, path), want));
            }
        }
    }
    state
}

/// `bundle/skills/<name>/<path>` (§32.x `feat/1b-skill-index`).
fn tree_copy_target<'a>(name: &str, path: &'a str) -> (String, &'a str) {
    let sub = format!("bundle/skills/{name}");
    match path.rsplit_once('/') {
        Some((d, f)) => (format!("{sub}/{d}"), f),
        None => (sub, path),
    }
}

pub fn read_tree_copy(dir: &RunDir, name: &str, path: &str) -> std::io::Result<Option<Vec<u8>>> {
    let (sub, file) = tree_copy_target(name, path);
    dir.read_in(&sub, file)
}

fn read_tree_copy_bounded(
    dir: &RunDir,
    name: &str,
    path: &str,
    max_bytes: usize,
) -> std::io::Result<Option<Vec<u8>>> {
    let (sub, file) = tree_copy_target(name, path);
    dir.read_in_bounded(&sub, file, max_bytes)
}

/// The bundle copy of the `k`-th (0-based) inject file of skill `name`
/// (§33.9: `skill-<name>.inject-<k+1>.md`).
pub fn inject_copy(name: &str, k: usize) -> String {
    format!("skill-{name}.inject-{}.md", k + 1)
}

/// The node prompt copies against `bundle.graph.prompts` (§33.3,
/// 2026-10-28): a prompt copy is a bundle member like a skill copy.
pub fn prompt_copies_state(dir: &RunDir, records: &[Record]) -> BundleState {
    let Some(bundle) = records.iter().find_map(|r| match &r.payload {
        Payload::BundlePinned(b) => Some(b),
        _ => None,
    }) else {
        return BundleState::Same;
    };
    let mut state = BundleState::Same;
    for (reference, sha) in &bundle.graph.prompts {
        state = worse(state, member_state(read_prompt(dir, reference), sha));
    }
    state
}

/// `bundle/<prompt_ref>` (`prompts/work.md` → `bundle/prompts/work.md`).
fn read_prompt(dir: &RunDir, reference: &str) -> std::io::Result<Option<Vec<u8>>> {
    let (sub, name) = reference.rsplit_once('/').unwrap_or(("", reference));
    let subdir = if sub.is_empty() {
        "bundle".to_owned()
    } else {
        format!("bundle/{sub}")
    };
    dir.read_in(&subdir, name)
}

/// What the run directory holds for each review copy the render names
/// (`render/review-<sha256>.txt`, §34 r1 3·4): read, never trusted — the
/// render compares the digest. Only the copy itself: its text is carried only
/// when the `copy:` path the render names holds it (#111 P5 restores it first,
/// under the lock, in [`restore_review_copies`]).
fn review_copies(dir: &RunDir, state: &State) -> Vec<(String, render::CopyRead)> {
    let Some(src) = render::rework_sources(state) else {
        return Vec::new();
    };
    let mut out: Vec<(String, render::CopyRead)> = src
        .copies()
        .into_iter()
        .map(|sha| {
            let read = read_review_copy(dir, &sha, std::iter::empty());
            (sha, read)
        })
        .collect();
    // A reject reason (proposal figure-out-graph §3.4): its copy by digest.
    if let Some(sha) = src.reason().filter(|s| is_hex(s, 64)) {
        let read = match dir.read_in("render", &render::reason_copy_name(&sha)) {
            Ok(Some(bytes)) => render::CopyRead::Bytes(bytes),
            Ok(None) => render::CopyRead::Missing,
            Err(_) => render::CopyRead::Unreadable,
        };
        out.push((sha, read));
    }
    out
}

/// `(seq, sha256)` of every recorded review output a rework render names.
fn review_seqs(src: &render::ReworkSources) -> Vec<(u64, String)> {
    src.reviews
        .iter()
        .chain(&src.approvals)
        .filter_map(|(seq, _, output)| output.as_ref().map(|o| (*seq, o.sha256.clone())))
        .collect()
}

fn seqs_of<'a>(seqs: &'a [(u64, String)], sha: &'a str) -> impl Iterator<Item = u64> + 'a {
    seqs.iter()
        .filter(move |(_, s)| s == sha)
        .map(|(seq, _)| *seq)
}

/// The review copy of `sha256` (§34 r1 3): the content-addressed copy when it
/// holds those bytes, else the first diagnostic copy `review/<seq>.txt` of a
/// review that recorded this digest and holds exactly those bytes (#111 P5:
/// the same reviewer output is kept twice, #234), else what the copy read
/// gave (the render names it unavailable). Never bytes of another digest.
pub fn read_review_copy(
    dir: &RunDir,
    sha256: &str,
    seqs: impl IntoIterator<Item = u64>,
) -> render::CopyRead {
    // A name is only ever a digest (never a path).
    if !is_hex(sha256, 64) {
        return render::CopyRead::Unreadable;
    }
    let copy = match dir.read_in("render", &review_copy_name(sha256)) {
        Ok(Some(bytes)) if sha256_hex(&bytes) == sha256 => return render::CopyRead::Bytes(bytes),
        Ok(Some(bytes)) => render::CopyRead::Bytes(bytes),
        Ok(None) => render::CopyRead::Missing,
        Err(_) => render::CopyRead::Unreadable,
    };
    for seq in seqs {
        if let Ok(Some(bytes)) = dir.read_in("review", &format!("{seq}.txt"))
            && sha256_hex(&bytes) == sha256
        {
            return render::CopyRead::Bytes(bytes);
        }
    }
    copy
}

/// #111 P5: before a rework render is built (under the run lock), rewrite
/// each named review copy that is not its recorded bytes from a digest-exact
/// diagnostic copy, so the render's `copy:` path names the right bytes. A copy
/// that cannot be restored stays as it is (the render names it unavailable);
/// a failed write changes no fact (#234).
fn restore_review_copies(l: &impl Ledger, dir: &RunDir, state: &State) {
    let Some(src) = render::rework_sources(state) else {
        return;
    };
    let seqs = review_seqs(&src);
    for sha in src.copies() {
        if !is_hex(&sha, 64) {
            continue;
        }
        let intact = matches!(dir.read_in("render", &review_copy_name(&sha)),
            Ok(Some(bytes)) if sha256_hex(&bytes) == sha);
        if intact {
            continue;
        }
        if let render::CopyRead::Bytes(bytes) = read_review_copy(dir, &sha, seqs_of(&seqs, &sha))
            && sha256_hex(&bytes) == sha
        {
            let _ = l.write("render", &review_copy_name(&sha), &bytes);
        }
    }
}

/// The receipts `verify/<seq>.json` of the failing verify facts the rework
/// reasons name (§35 11) — only those whose fact pins a receipt digest.
fn verify_receipts(dir: &RunDir, state: &State) -> Vec<(u64, render::CopyRead)> {
    let Some(src) = render::rework_sources(state) else {
        return Vec::new();
    };
    src.verify
        .iter()
        .filter(|(_, v)| v.receipt.is_some())
        .map(|(seq, _)| {
            let read = match dir.read_in("verify", &format!("{seq}.json")) {
                Ok(Some(bytes)) => render::CopyRead::Bytes(bytes),
                Ok(None) => render::CopyRead::Missing,
                Err(_) => render::CopyRead::Unreadable,
            };
            (*seq, read)
        })
        .collect()
}

/// The content-addressed name of a review copy under `render/` (§34 r1 3).
pub fn review_copy_name(sha256: &str) -> String {
    format!("review-{sha256}.txt")
}

/// The absolute directory the review copies are named by in a render: the
/// run directory `root` (`<common>/agent-flow/runs/<run>`) resolved, then
/// `render` (§34 r1 8: the path a bound worker reads under the hook).
fn copy_dir(root: &Path) -> String {
    std::fs::canonicalize(root)
        .unwrap_or_else(|_| root.to_path_buf())
        .join("render")
        .to_string_lossy()
        .into_owned()
}

pub fn b_off_enabled() -> bool {
    b_off_enabled_values(
        std::env::var("AFDESK_B_OFF").ok().as_deref(),
        std::env::var("AF_B_OFF").ok().as_deref(),
    )
}

fn b_off_enabled_values(afdesk: Option<&str>, af: Option<&str>) -> bool {
    af_core::render::b_off_values(afdesk, af)
}

/// The render bytes of the active invocation from the bundle copy; `root`
/// is the run directory (`<common>/agent-flow/runs/<run>`).
pub fn render_now(dir: &RunDir, run: &str, state: &State, root: &Path) -> Option<render::Render> {
    render_now_with_mode(dir, run, state, root, false)
}

pub fn render_now_with_mode(
    dir: &RunDir,
    run: &str,
    state: &State,
    root: &Path,
    mcp_capable: bool,
) -> Option<render::Render> {
    let use_mcp = mcp_capable && !b_off_enabled();
    let exp = state.graph()?;
    let inv = state.active()?;
    let node = exp.node(&inv.path)?;
    let bundle = state.records().iter().find_map(|r| match &r.payload {
        Payload::BundlePinned(b) => Some(b.clone()),
        _ => None,
    })?;
    let prompt_ref = node.param_str("prompt_ref").map(str::to_owned);
    // Never a render without its pinned prompt, nor with other bytes under
    // the pin (§33.3): a missing or changed copy renders nothing.
    let prompt = match &prompt_ref {
        None => None,
        Some(reference) => {
            let pinned = bundle.graph.prompts.get(reference)?;
            let bytes = read_prompt(dir, reference).ok().flatten()?;
            if sha256_hex(&bytes) != *pinned {
                return None;
            }
            Some(bytes)
        }
    };
    let placed = bundle
        .skills_placements
        .get(&inv.path)
        .cloned()
        .unwrap_or_default();
    type Inject = Vec<(String, String, Vec<u8>)>;
    let mut bodies: Vec<(String, String, Vec<u8>, String, String, Inject)> = Vec::new();
    let mut indexed: Vec<(String, Vec<af_core::record::InjectFile>)> = Vec::new();
    let mut mcp_indexed: Vec<(String, String, Vec<af_core::record::InjectFile>)> = Vec::new();
    let mut required_read_names: std::collections::BTreeSet<String> =
        std::collections::BTreeSet::new();
    for (name, sha, _, _) in &placed {
        if use_mcp && (!af_decl::schema::is_name(name) || !crate::skill_mcp::is_hex_sha256(sha)) {
            return None;
        }
        let body = if use_mcp {
            dir.read_in_bounded(
                "bundle",
                &format!("skill-{name}.md"),
                crate::skill_mcp::SKILL_TOTAL_MAX_BYTES,
            )
            .ok()
            .flatten()
            .filter(|b| sha256_hex(b) == *sha)?
        } else {
            dir.read_in("bundle", &format!("skill-{name}.md"))
                .ok()
                .flatten()
                .filter(|b| sha256_hex(b) == *sha)?
        };
        let pin = bundle.skills.get(name);
        if use_mcp {
            let p = pin?;
            if p.sha256 != *sha || body.len() as u64 != p.bytes {
                return None;
            }
        }
        let mandatory = pin.is_some_and(|p| p.required_read || p.locked);
        let cause = pin
            .and_then(|p| {
                p.attached_to
                    .iter()
                    .find(|a| a.path == inv.path)
                    .map(|a| a.cause.clone())
            })
            .unwrap_or_else(|| "graph".to_owned());
        let tier = pin.map_or_else(|| "kit".to_owned(), |p| p.tier.clone());
        // §33.9: every pinned inject file, from its bundle copy, under its pin.
        let mut inject = Vec::new();
        let mut seen_paths = std::collections::BTreeSet::new();
        seen_paths.insert("SKILL.md".to_owned());
        for (k, file) in pin
            .map(|p| p.inject.as_slice())
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            if use_mcp
                && (crate::skill_mcp::validate_rel_path(&file.path).is_err()
                    || !seen_paths.insert(file.path.clone())
                    || !crate::skill_mcp::is_hex_sha256(&file.sha256))
            {
                return None;
            }
            let bytes = if use_mcp {
                dir.read_in_bounded(
                    "bundle",
                    &inject_copy(name, k),
                    crate::skill_mcp::SKILL_TOTAL_MAX_BYTES,
                )
                .ok()
                .flatten()
                .filter(|b| sha256_hex(b) == file.sha256 && b.len() as u64 == file.bytes)?
            } else {
                dir.read_in("bundle", &inject_copy(name, k))
                    .ok()
                    .flatten()
                    .filter(|b| sha256_hex(b) == file.sha256)?
            };
            inject.push((file.path.clone(), file.sha256.clone(), bytes));
        }
        let is_index_node = bundle.skills_form.get(&inv.path).map(String::as_str) == Some("index");
        if is_index_node {
            let same = |rel: &str, want: &str, want_bytes: Option<u64>| {
                let read = if use_mcp {
                    if crate::skill_mcp::validate_rel_path(rel).is_err()
                        || !crate::skill_mcp::is_hex_sha256(want)
                    {
                        return false;
                    }
                    read_tree_copy_bounded(dir, name, rel, crate::skill_mcp::SKILL_TOTAL_MAX_BYTES)
                } else {
                    read_tree_copy(dir, name, rel)
                };
                read.ok().flatten().is_some_and(|b| {
                    sha256_hex(&b) == want && want_bytes.is_none_or(|n| b.len() as u64 == n)
                })
            };
            if !same("SKILL.md", sha, use_mcp.then_some(body.len() as u64))
                || inject
                    .iter()
                    .any(|(p, sha, bytes)| !same(p, sha, use_mcp.then_some(bytes.len() as u64)))
            {
                return None;
            }
            let companions = pin.map(|p| p.files.clone()).unwrap_or_default();
            if companions
                .iter()
                .any(|f| !same(&f.path, &f.sha256, use_mcp.then_some(f.bytes)))
            {
                return None;
            }
            if !use_mcp {
                if let Some((_, slot)) = indexed.iter_mut().find(|(k, _)| k == name) {
                    *slot = companions;
                } else {
                    indexed.push((name.clone(), companions));
                }
            } else if mandatory {
                required_read_names.insert(name.clone());
            }
        }
        if use_mcp && !mandatory {
            let desc = crate::skill_mcp::verified_skill_description(&body, name).ok()?;
            let mut companions = Vec::new();
            let mut total_bytes = body.len() as u64;
            for (_, _, b) in &inject {
                total_bytes = total_bytes.saturating_add(b.len() as u64);
            }
            for f in pin.map(|p| p.files.as_slice()).unwrap_or_default() {
                if crate::skill_mcp::validate_rel_path(&f.path).is_err()
                    || !crate::skill_mcp::is_hex_sha256(&f.sha256)
                {
                    return None;
                }
                if seen_paths.insert(f.path.clone()) {
                    total_bytes = total_bytes.saturating_add(f.bytes);
                    companions.push(f.clone());
                }
            }
            if seen_paths.len() > crate::skill_mcp::SKILL_MAX_FILES
                || total_bytes > crate::skill_mcp::SKILL_TOTAL_MAX_BYTES as u64
            {
                return None;
            }
            if let Some((_, dslot, fslot)) = mcp_indexed.iter_mut().find(|(k, _, _)| k == name) {
                *dslot = desc;
                *fslot = companions;
            } else {
                mcp_indexed.push((name.clone(), desc, companions));
            }
        }
        bodies.push((name.clone(), sha.clone(), body, cause, tier, inject));
    }
    let skills_dir = root
        .join("bundle")
        .join("skills")
        .to_string_lossy()
        .into_owned();
    let skills =
        bodies
            .iter()
            .map(|(name, sha, body, cause, tier, inject)| SkillBody {
                name,
                sha256: sha,
                body,
                cause,
                tier,
                inject: inject
                    .iter()
                    .map(|(path, sha, bytes)| (path.as_str(), sha.as_str(), bytes.as_slice()))
                    .collect(),
                index: indexed.iter().find(|(k, _)| k == name).map(|(_, files)| {
                    render::SkillIndex {
                        dir: skills_dir.as_str(),
                        files: files
                            .iter()
                            .map(|f| (f.path.as_str(), f.sha256.as_str(), f.bytes))
                            .collect(),
                    }
                }),
                mcp_index: mcp_indexed.iter().find(|(k, _, _)| k == name).map(
                    |(_, desc, files)| render::SkillMcpIndex {
                        description: desc.as_str(),
                        files: files
                            .iter()
                            .map(|f| (f.path.as_str(), f.sha256.as_str(), f.bytes))
                            .collect(),
                    },
                ),
                required_read_dir: required_read_names
                    .contains(name)
                    .then_some(skills_dir.as_str()),
            })
            .collect();
    let mut exp_files: Vec<(String, String, Option<u64>)> = Vec::new();
    let exp_dir = root.join("bundle").join("experience");
    if let Ok(entries) = std::fs::read_dir(&exp_dir) {
        let mut domains: Vec<String> = entries
            .flatten()
            .filter_map(|e| {
                let meta = std::fs::symlink_metadata(e.path()).ok()?;
                meta.file_type()
                    .is_dir()
                    .then(|| e.file_name().to_str().map(str::to_owned))
                    .flatten()
            })
            .collect();
        af_core::sort::ord(&mut domains);
        for domain in domains {
            for rel in ["INDEX.md", "EXPERIENCE.md"] {
                if let Ok(Some(bytes)) = dir.read_in(&format!("bundle/experience/{domain}"), rel) {
                    let abs = exp_dir.join(&domain).join(rel);
                    exp_files.push((
                        abs.to_string_lossy().into_owned(),
                        sha256_hex(&bytes),
                        Some(bytes.len() as u64),
                    ));
                }
            }
        }
    }
    let inputs = Inputs {
        run,
        prompt: match (&prompt_ref, &prompt) {
            (Some(r), Some(b)) => Some((r.as_str(), b.as_slice())),
            _ => None,
        },
        skills,
        gates: crate::verify::gate_lines(dir, state.records()),
        files: exp_files,
        plan: plan_copy(state.records(), dir, root),
        handoff: handoff_excerpt(state.records(), dir),
        delivery: "offered",
        copy_dir: &copy_dir(root),
        copies: review_copies(dir, state),
        receipts: verify_receipts(dir, state),
    };
    render::render(state, &inputs)
}

/// #111 P3: the latest validated plan read from `runs/<run>/plan/<rev>.json`
/// against the digest its `plan.proposed` recorded (the record right before
/// that `plan.validated`), with the write_scope verify enforces. `None`: no
/// plan validated yet.
fn plan_copy(records: &[Record], dir: &RunDir, root: &Path) -> Option<render::PlanInput> {
    let at = records
        .iter()
        .rposition(|r| matches!(r.payload, Payload::PlanValidated(_)))?;
    let Payload::PlanValidated(validated) = &records[at].payload else {
        return None;
    };
    let rev = validated.rev;
    let digest = records[..at].iter().rev().find_map(|r| match &r.payload {
        Payload::PlanProposed(p) => Some(p.plan_digest.clone()),
        _ => None,
    });
    let Some(digest) = digest else {
        return Some(Err((rev, "missing")));
    };
    let bytes = match dir.read_in("plan", &format!("{rev}.json")) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Some(Err((rev, "missing"))),
        Err(_) => return Some(Err((rev, "unreadable"))),
    };
    if sha256_hex(&bytes) != digest {
        return Some(Err((rev, "changed")));
    }
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return Some(Err((rev, "unreadable")));
    };
    // What verify enforces (`verify.rs` write_scope check): the union of every
    // task's entries — the execution task is not bound to a plan task.
    let mut scope: Vec<String> = Vec::new();
    for task in value["tasks"].as_array().into_iter().flatten() {
        for entry in task["write_scope"].as_array().into_iter().flatten() {
            if let Some(entry) = entry.as_str()
                && !scope.iter().any(|seen| seen == entry)
            {
                scope.push(entry.to_owned());
            }
        }
    }
    let path = std::fs::canonicalize(root)
        .unwrap_or_else(|_| root.to_path_buf())
        .join("plan")
        .join(format!("{rev}.json"));
    Some(Ok(render::PlanCopy {
        rev,
        path: path.to_string_lossy().into_owned(),
        sha256: digest,
        bytes: bytes.len() as u64,
        scope,
    }))
}

fn render_name(invocation: &str, attempt: Option<u64>) -> String {
    format!("{invocation}-{}.md", attempt.unwrap_or(0))
}

/// The render summary `continue` prints (≤ 2 KiB of the variable layer).
fn summary(text: &str) -> String {
    let mut end = text.len().min(2048);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

fn emit_render(
    l: &mut impl Ledger,
    dir: &RunDir,
    root: &Path,
    run: &str,
    invocation: &str,
    attempt: Option<(&str, u64)>,
) -> Result<Emitted, Fail> {
    // The record names the task of the attempt it was rendered for (in a
    // graph with a fan_out the session's `_run`, never the slice reserved
    // last; unit brief O9).
    let (task, attempt) = (attempt.map(|a| a.0.to_owned()), attempt.map(|a| a.1));
    let state = fold(l.records());
    let latest = l.records().iter().rev().find_map(|r| match &r.payload {
        Payload::RenderEmitted(e) if e.invocation == invocation && e.attempt == attempt => {
            Some((r.seq, e.clone()))
        }
        _ => None,
    });
    // §35 8: a decision declared or answered after the attempt's render
    // makes a new render (the answer has to reach the worker).
    let decided_since = latest.as_ref().is_some_and(|(seq, _)| {
        l.records().iter().any(|r| {
            r.seq > *seq
                && matches!(
                    r.payload,
                    Payload::DecisionOpened(_) | Payload::ApprovalUserDecision(_)
                )
        })
    });
    let already = latest.filter(|_| !decided_since);
    if let Some((seq, e)) = already {
        let bytes = match recorded_copy(l, dir, root, run, seq, &e) {
            Ok(bytes) => bytes,
            Err(blocked) => return Ok(Emitted::Unavailable(blocked)),
        };
        let text = String::from_utf8_lossy(&bytes);
        let path = dir_path(root, &e.render_ref.path);
        return Ok(Emitted::Render(Some(json!({
            "path": path.to_string_lossy(), "sha256": e.render_digest, "est_tokens": e.est_tokens,
            "prefix_digest": e.prefix_digest, "delivery": e.delivery,
            // The recorded layer length splits the layers (§33.3): a skill
            // body's own Markdown rule is never the boundary.
            "summary": summary(usize::try_from(e.prefix_bytes).ok().and_then(|n| text.get(n..)).unwrap_or("")),
        }))));
    }
    restore_review_copies(l, dir, &state);
    let Some(r) = render_now(dir, run, &state, root) else {
        return Ok(Emitted::Render(None));
    };
    let bytes = r.bytes();
    let name = if decided_since {
        format!(
            "{invocation}-{}-r{}.md",
            attempt.unwrap_or(0),
            l.records().len() + 1
        )
    } else {
        render_name(invocation, attempt)
    };
    l.write("render", &name, bytes.as_bytes())?;
    let bundle = state.records().iter().find_map(|x| match &x.payload {
        Payload::BundlePinned(b) => Some(b.clone()),
        _ => None,
    });
    let inv_path = state.active().map(|i| i.path.clone()).unwrap_or_default();
    let exp = state.graph();
    let prompt_ref = exp
        .as_ref()
        .and_then(|e| e.node(&inv_path))
        .and_then(|n| n.param_str("prompt_ref"))
        .unwrap_or("")
        .to_owned();
    let prompt_sha = bundle
        .as_ref()
        .and_then(|b| b.graph.prompts.get(&prompt_ref).cloned())
        .unwrap_or_default();
    let skills: Vec<Value> = bundle
        .as_ref()
        .and_then(|b| b.skills_placements.get(&inv_path).cloned())
        .unwrap_or_default()
        .iter()
        .map(|(name, sha, _, _)| {
            let pin = bundle.as_ref().and_then(|b| b.skills.get(name));
            json!({
                // §11: inject files count against the byte budget (§33.9).
                "name": name, "sha256": sha,
                "bytes": pin.map_or(0, |p| p.bytes + p.inject.iter().map(|f| f.bytes).sum::<u64>()),
                "cause": pin.and_then(|p| p.attached_to.iter().find(|a| a.path == inv_path).map(|a| a.cause.clone()))
                    .unwrap_or_else(|| "graph".to_owned()),
            })
        })
        .collect();
    // §32.x `feat/1b-skill-index`: an index node's skills are named, not
    // carried — `form: index`; the §11 budget still counts their pinned bytes.
    let index_node = bundle
        .as_ref()
        .and_then(|b| b.skills_form.get(&inv_path))
        .is_some_and(|f| f == "index");
    let mut skills = skills;
    if index_node {
        for s in &mut skills {
            s["form"] = json!("index");
        }
    }
    let used: u64 = skills.iter().filter_map(|s| s["bytes"].as_u64()).sum();
    let per_node_max = 128 * 1024;
    let rel = format!("runs/{run}/render/{name}");
    let mut payload = json!({
        "invocation": invocation, "attempt": attempt, "role": "worker",
        "render_digest": r.digest(), "prefix_digest": r.prefix_digest(), "suffix_digest": r.suffix_digest(),
        "prefix_bytes": r.prefix.len(), "suffix_bytes": r.suffix.len(), "est_tokens": r.est_tokens(),
        "placement": "stdout_path", "delivery": "offered", "channel": "stdout_path",
        "render_ref": {"path": rel, "sha256": r.digest()},
        "prompt_ref": {"ref": prompt_ref, "sha256": prompt_sha},
        "skills": skills,
        "budget": {"per_node_max": per_node_max, "used": used, "over": used > per_node_max},
        "truncated": [], "kit_version": VERSION,
    });
    // §34 r1 11: seqs and counts only — no key when the render has none.
    if let Some(meta) = &r.rework {
        payload["rework_reasons"] = serde_json::to_value(meta).expect("serialises");
    }
    if let Some(skipped) = bundle
        .as_ref()
        .and_then(|b| b.skills_skipped.get(&inv_path))
        .filter(|s| !s.is_empty())
    {
        payload["skipped_skills"] = serde_json::to_value(skipped).expect("serialises");
    }
    l.push(rec(
        "render.emitted",
        payload,
        task.as_deref().filter(|_| attempt.is_some()),
        attempt,
    ))?;
    let path = dir_path(root, &rel);
    Ok(Emitted::Render(Some(json!({
        "path": path.to_string_lossy(), "sha256": r.digest(), "est_tokens": r.est_tokens(),
        "prefix_digest": r.prefix_digest(), "delivery": "offered", "summary": summary(&r.suffix),
    }))))
}

/// What [`emit_render`] answered.
enum Emitted {
    /// The render summary (`None`: nothing renders at this node).
    Render(Option<Value>),
    /// A recorded render whose copy is not the recorded bytes and cannot be
    /// made so: `continue` answers this `blocked` Decision, not a `render`
    /// that points at a missing or other file.
    Unavailable(Blocked),
}

/// The bytes of a recorded render, with its run-directory copy holding them.
/// A copy that is the recorded `render_digest` is read as it is. Otherwise the
/// render is recomputed from the ledger before its record and the pinned
/// bundle (the same inputs `af render --task` reconstructs from); only when
/// that recomputation has the recorded digest is the copy rewritten (no
/// record: the fact already exists). A render the kit cannot reproduce is
/// `bundle_invalid` (a pin that cannot be reproduced); a copy that cannot be
/// read is recomputed like a missing one, and one that cannot be replaced (a
/// directory under its name) is the re-evaluable `io`. Never the stored bytes under
/// another digest, never an empty body.
fn recorded_copy(
    l: &impl Ledger,
    dir: &RunDir,
    root: &Path,
    run: &str,
    seq: u64,
    e: &af_core::record::RenderEmitted,
) -> Result<Vec<u8>, Blocked> {
    let Some(name) = e
        .render_ref
        .path
        .strip_prefix(&format!("runs/{run}/render/"))
        .filter(|n| !n.is_empty() && !n.contains('/'))
    else {
        return Err(Blocked::BundleInvalid);
    };
    // A copy that cannot be read (a symlink, FIFO or directory where the
    // regular file belongs) is not the recorded bytes either; the same
    // recomputation decides, and its atomic write replaces a symlink or FIFO
    // by name without following or opening it (INV-9: the exit is
    // `continue`, not a person editing the runtime root). Only a directory the
    // rename cannot replace stays `io`, below.
    if let Ok(Some(bytes)) = dir.read_in("render", name)
        && sha256_hex(&bytes) == e.render_digest
    {
        return Ok(bytes);
    }
    let prefix: Vec<Record> = l
        .records()
        .iter()
        .filter(|r| r.seq < seq)
        .cloned()
        .collect();
    let state = fold(&prefix);
    restore_review_copies(l, dir, &state);
    let bytes = render_now(dir, run, &state, root)
        .map(|r| r.bytes().into_bytes())
        .filter(|b| sha256_hex(b) == e.render_digest)
        .ok_or(Blocked::BundleInvalid)?;
    l.write("render", name, &bytes).map_err(|_| Blocked::Io)?;
    Ok(bytes)
}

fn dir_path(root: &Path, rel: &str) -> std::path::PathBuf {
    // `rel` is `runs/<run>/…`; `root` is `<common>/agent-flow/runs/<run>`.
    let tail = rel.splitn(3, '/').nth(2).unwrap_or("");
    root.join(tail)
}

// --- the drive loop ---------------------------------------------------------------------------

/// What `advance` did.
#[derive(Default)]
pub struct Driven {
    pub render: Option<Value>,
    /// The recorded render's copy is not its recorded bytes and cannot be
    /// rewritten from the ledger: `continue` answers this `blocked` instead
    /// of the `render` Decision (no record is appended for it).
    pub render_blocked: Option<Blocked>,
    pub edges: usize,
    /// `observed.leader_ff` of the done transition (§32.x feat/1b-multi 3).
    pub leader_ff: Option<String>,
}

/// An automatic attempt rotation keeps the bound owner (INV-7, v2.10.14
/// PR #25 review): the previous attempt's owner binding continues on the
/// new attempt, written under the run lock right after the reservation.
/// The bind hook refuses any other first binder of such an attempt, so a
/// failed write here never opens the ownership.
fn carry_owner(root: &Path, run: &str, previous: u64, attempt: u64, nonce: &str) {
    use af_boundary::binding;
    let Some(common) = root.parent().and_then(Path::parent).and_then(Path::parent) else {
        return;
    };
    let all = binding::read_run(common, run);
    let Some(owner) = binding::first_ws(&all, run, previous)
        .filter(|_| previous > 0)
        .and_then(|ws| binding::owner(&all, run, &ws, previous))
    else {
        return;
    };
    let mut carried = owner.clone();
    carried.succeeds = None;
    carried.attempt = attempt;
    carried.nonce_digest = sha256_hex(nonce.as_bytes());
    carried.seq = binding::next_seq(&all, run);
    carried.bound_at = crate::now_rfc3339();
    let _ = binding::append(common, &carried);
}

/// Whether a record of the transition being written is already in the open
/// tail — the records after the last `edge.taken`/`node.entered`. A
/// transition is `spec.checked`·`node.adopted`… then its `edge.taken` (or
/// `run.done`); a controller killed between them (§19 T3, §32.x PR 15)
/// leaves the first ones, and the next `continue` recomputes the same
/// transition: it writes only what is missing, never a second copy.
fn in_open_tail(records: &[Record], same: impl Fn(&Payload) -> bool) -> bool {
    records
        .iter()
        .rev()
        .take_while(|r| !matches!(r.payload, Payload::EdgeTaken(_) | Payload::NodeEntered(_)))
        .any(|r| same(&r.payload))
}

fn adopted_in_open_tail(records: &[Record], invocation: &str, seq: u64, sha: &str) -> bool {
    let receipt = format!("seq:{seq}");
    in_open_tail(records, |p| {
        matches!(p, Payload::NodeAdopted(a)
            if a.node_invocation == invocation && a.receipt_ref == receipt && a.sha == sha)
    })
}

/// Carry out the Decision's effects until it needs something this
/// `continue` cannot do itself (verify, review, a person) or is settled.
pub fn advance(l: &mut impl Ledger, dir: &RunDir, root: &Path, run: &str) -> Result<Driven, Fail> {
    let mut out = Driven::default();
    // Bounded: one transition per round; the graph's fuel bounds the rest.
    for _ in 0..64 {
        let next = fold(l.records()).next_step();
        match next.effect {
            Effect::Edge {
                edge,
                spec_checked,
                adopted,
                evidenced,
            } => {
                if let Some((result, missing)) = spec_checked
                    && !in_open_tail(
                        l.records(),
                        |p| matches!(p, Payload::SpecChecked(c) if c.result == result && c.missing == missing),
                    )
                {
                    l.push(rec(
                        "spec.checked",
                        json!({"result": result, "missing": missing}),
                        None,
                        None,
                    ))?;
                }
                for (seq, sha) in adopted {
                    if adopted_in_open_tail(l.records(), &edge.from_invocation, seq, &sha) {
                        continue;
                    }
                    l.push(rec(
                        "node.adopted",
                        json!({"node_invocation": edge.from_invocation, "receipt_ref": format!("seq:{seq}"), "sha": sha}),
                        None,
                        None,
                    ))?;
                }
                // A task instance's exit (proposal parallel-fanout §2): the
                // controller computes `exit(evidenced)` from the task verify
                // receipt it adopts here, never from the worker's handoff.
                if let Some((sha, attempt)) = &evidenced
                    && !in_open_tail(
                        l.records(),
                        |p| matches!(p, Payload::TaskEvidenced(e) if e.sha == *sha),
                    )
                {
                    l.push(rec(
                        "task.evidenced",
                        json!({"sha": sha}),
                        edge.task.as_deref(),
                        Some(*attempt),
                    ))?;
                }
                // join (all): the fact the integrate node requires (V08).
                if edge.key == "joined"
                    && fold(l.records())
                        .graph()
                        .and_then(|g| g.node(&edge.from_path).map(|n| n.kind))
                        == Some(af_core::graph::Kind::FanOut)
                    && !in_open_tail(l.records(), |p| matches!(p, Payload::FanOutJoined(_)))
                {
                    l.push(rec("fan_out.joined", json!({}), None, None))?;
                }
                l.push(rec(
                    "edge.taken",
                    af_core::next::edge_payload(&edge, VERSION),
                    edge.task.as_deref(),
                    None,
                ))?;
                out.edges += 1;
            }
            Effect::Enter {
                task,
                invocation,
                path,
                kind,
                cause,
                inputs,
            } => {
                l.push(rec(
                    "node.entered",
                    json!({"invocation": invocation, "path": path, "kind": kind, "scope": "task",
                           "task": task, "cause": cause, "inputs": inputs}),
                    Some(&task),
                    None,
                ))?;
                out.edges += 1;
            }
            Effect::Reserve {
                task,
                attempt,
                cause,
                invocation,
            } => {
                let nonce = start::nonce().map_err(|e| (format!("random: {e}"), 1))?;
                // The attempt this one rotates from is the same task's.
                let previous = af_boundary::binding::latest_of_task(l.records(), &task).attempt;
                let managed_enabled = crate::managed::enabled(l.records());
                let skip_host_cost = managed_enabled
                    && (fold(l.records()).fanning_out() || !crate::managed::parallel(l.records()));
                let call_payload = if skip_host_cost {
                    None
                } else {
                    Some(
                        host_call(attempt, Some(&invocation))
                            .map_err(|e| (format!("random: {e}"), 1))?,
                    )
                };
                l.push(rec(
                    "attempt.reserved",
                    json!({"task": task, "attempt": attempt, "nonce": nonce, "cause": cause}),
                    Some(&task),
                    Some(attempt),
                ))?;
                if managed_enabled {
                    // Reserve the token here, but only the managed launcher
                    // owns/spawns the implementation attempt and its cost.
                    // A fan-out reserves every branch's attempt in one pass.
                    if fold(l.records()).fanning_out() {
                        continue;
                    }
                    // In a graph with a fan_out the managed workers are the
                    // slices: a run-scope agent_step (`orchestrate@1`'s
                    // survey) is the host session's attempt, carried and
                    // costed like any host attempt (orchestrate-mode §2).
                    if !crate::managed::parallel(l.records()) {
                        break;
                    }
                }
                carry_owner(root, run, previous, attempt, &nonce);
                if let Some(call_payload) = call_payload {
                    l.push(rec("cost.call", call_payload, Some(&task), Some(attempt)))?;
                }
                confirm_host_calls(l, root, false)?;
            }
            Effect::Render {
                invocation,
                attempt,
                ..
            } => {
                let at = attempt.as_ref().map(|(t, n)| (t.as_str(), *n));
                match emit_render(l, dir, root, run, &invocation, at)? {
                    Emitted::Render(render) => out.render = render,
                    Emitted::Unavailable(blocked) => out.render_blocked = Some(blocked),
                }
                // The recorded render may overflow the budget: decide again
                // once, then stop.
                if fold(l.records()).decide() != Decision::Render {
                    out.render = None;
                }
                break;
            }
            Effect::Baseline {
                rev,
                from,
                artifact_path,
                artifact_digest,
                items,
            } => {
                // The re-entered spec node's baseline of the confirmed rev
                // (R11 §5.1): the state fact `plan.requires` reads.
                l.push(rec(
                    "spec.baselined",
                    json!({"rev": rev, "cause": "revision", "from": from,
                           "artifact_path": artifact_path, "artifact_digest": artifact_digest,
                           "items": items}),
                    None,
                    None,
                ))?;
            }
            Effect::Done {
                invocation,
                sha,
                adopted,
                disposition,
            } => {
                for (seq, sha) in adopted {
                    if adopted_in_open_tail(l.records(), &invocation, seq, &sha) {
                        continue;
                    }
                    l.push(rec(
                        "node.adopted",
                        json!({"node_invocation": invocation, "receipt_ref": format!("seq:{seq}"), "sha": sha}),
                        None,
                        None,
                    ))?;
                }
                confirm_host_calls(l, root, true)?;
                if disposition == af_core::graph::Disposition::Report {
                    // A report is not a code change (proposal figure-out-graph
                    // §3.3): no push, no PR and no leader fast-forward — the
                    // leader is never even looked at; the run is DONE.
                    l.push(rec(
                        "run.done",
                        json!({"sha": sha, "disposition": "report"}),
                        None,
                        None,
                    ))?;
                    break;
                }
                // §7.4 `leader_ff: on_done` — under this lock, before the
                // terminal record (a record after `run.done` would un-end it).
                // CONTRACTS.md §2.3 / M0 I10 / INV-3: hold `commit.gate` and verify no
                // `abort.intent` BEFORE leader Git fast-forward and across `run.done` commit.
                // If `run.done` commit fails after fast-forward moved the leader ref, release
                // `commit.gate` first and then roll back under `run.lock` (unless `run_done_committed()`).
                l.check_done_intent_gate()?;
                let (ff, undo) = crate::leader_ff::attempt_reversible(l.records(), root, run, &sha);
                let gate_clear = match l.begin_done_commit_gate() {
                    Ok(v) => v,
                    Err(e) => {
                        if let Some(u) = undo {
                            let _ = u.rollback(run);
                        }
                        return Err(e);
                    }
                };
                if !gate_clear {
                    l.end_done_commit_gate();
                    if let Some(u) = undo {
                        let _ = u.rollback(run);
                    }
                    return Err(l.promote_done_intent());
                }
                let done_res = (|| -> Result<(), Fail> {
                    if let crate::leader_ff::Outcome::Skipped(reason) = ff
                        && !in_open_tail(l.records(), |p| matches!(p, Payload::LeaderFfSkipped(_)))
                    {
                        l.push(rec(
                            "leader_ff.skipped",
                            json!({"reason": reason}),
                            None,
                            None,
                        ))?;
                    }
                    out.leader_ff = ff.observed();
                    l.push(rec("run.done", json!({"sha": sha}), None, None))?;
                    Ok(())
                })();
                l.end_done_commit_gate();
                settle_done_commit(l, root, ff, done_res, || {
                    if let Some(u) = undo {
                        let _ = u.rollback(run);
                    }
                })?;
                break;
            }
            Effect::None => break,
        }
    }
    Ok(out)
}

fn settle_done_commit<F>(
    l: &mut impl Ledger,
    root: &Path,
    ff: crate::leader_ff::Outcome,
    done_res: Result<(), Fail>,
    rollback: F,
) -> Result<(), Fail>
where
    F: FnOnce(),
{
    if done_res.is_err() {
        // If `run.done` already landed via `renameat` before dir-fsync failed
        // (`AppendError::DurabilityPending`) or reload failed, NEVER roll back `leader_ff`
        // (#69 B1, #70 B2, #83 B1, #85 M1); keep `leader_ff.pending` so recovery
        // syncs dir and clears it cleanly.
        if !l.run_done_committed() {
            rollback();
        }
    } else if !matches!(
        ff,
        crate::leader_ff::Outcome::Skipped(af_core::record::LeaderFfSkipReason::LeaderDirty)
    ) {
        let _ = crate::leader_ff::clear_pending_in_run_dir(root);
    }
    done_res
}

#[cfg(test)]
mod member_tests {
    use super::*;

    /// §33.3 (2026-10-28): only a failed read is `unreadable` (re-evaluable
    /// `io`); a replaced entry (symlink, directory, non-regular file) is a
    /// changed member (`bundle_invalid`).
    #[test]
    fn bundle_member_reads_are_classified_by_what_failed() {
        let pin = sha256_hex(b"body");
        let errno = |e: rustix::io::Errno| std::io::Error::from_raw_os_error(e.raw_os_error());
        assert_eq!(
            member_state(Ok(Some(b"body".to_vec())), &pin),
            BundleState::Same
        );
        assert_eq!(
            member_state(Ok(Some(b"other".to_vec())), &pin),
            BundleState::Mismatch
        );
        assert_eq!(member_state(Ok(None), &pin), BundleState::Missing);
        assert_eq!(
            member_state(Err(errno(rustix::io::Errno::IO)), &pin),
            BundleState::Unreadable
        );
        assert_eq!(
            member_state(Err(errno(rustix::io::Errno::ACCESS)), &pin),
            BundleState::Unreadable
        );
        for replaced in [
            rustix::io::Errno::LOOP,
            rustix::io::Errno::NOTDIR,
            rustix::io::Errno::ISDIR,
        ] {
            assert_eq!(
                member_state(Err(errno(replaced)), &pin),
                BundleState::Mismatch
            );
        }
        let not_regular = std::io::Error::other("bundle/x is not a regular file");
        assert_eq!(member_state(Err(not_regular), &pin), BundleState::Mismatch);
        assert_eq!(
            worse(BundleState::Unreadable, BundleState::Mismatch),
            BundleState::Mismatch
        );
        assert_eq!(
            worse(BundleState::Same, BundleState::Unreadable),
            BundleState::Unreadable
        );
    }

    #[test]
    fn settle_done_commit_never_rolls_back_or_clears_pending_when_run_done_committed() {
        struct MockLedger {
            committed: bool,
        }
        impl Ledger for MockLedger {
            fn records(&self) -> &[Record] {
                &[]
            }
            fn push(&mut self, _record: Map<String, Value>) -> Result<u64, Fail> {
                Err(("sync fail".to_owned(), 1))
            }
            fn write(&self, _subdir: &str, _name: &str, _bytes: &[u8]) -> Result<(), Fail> {
                Ok(())
            }
            fn run_done_committed(&mut self) -> bool {
                self.committed
            }
        }
        let dir = std::env::temp_dir().join(format!("af-interp-done-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let pending = dir.join("leader_ff.pending");
        std::fs::write(&pending, b"{}\n").unwrap();

        // 1. Committed (e.g. DurabilityPending or reload error): must NOT roll back and must KEEP pending.
        let mut ledger_ok = MockLedger { committed: true };
        let rolled_back = std::cell::Cell::new(false);
        let res = settle_done_commit(
            &mut ledger_ok,
            &dir,
            crate::leader_ff::Outcome::FastForwarded,
            Err(("cannot sync ledger directory after append".to_owned(), 1)),
            || rolled_back.set(true),
        );
        assert!(res.is_err());
        assert!(!rolled_back.get());
        assert!(pending.is_file());

        // 2. Not committed (pre-rename error): MUST invoke rollback.
        let mut ledger_no = MockLedger { committed: false };
        let rolled_back2 = std::cell::Cell::new(false);
        let _ = settle_done_commit(
            &mut ledger_no,
            &dir,
            crate::leader_ff::Outcome::FastForwarded,
            Err(("pre-rename error".to_owned(), 1)),
            || rolled_back2.set(true),
        );
        assert!(rolled_back2.get());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn render_emitted_records_skipped_skills_and_roundtrips() {
        let skipped = vec![
            af_core::record::SkippedSkill {
                name: "clean-architecture-core".to_owned(),
                reason: "mode:doc".to_owned(),
            },
            af_core::record::SkippedSkill {
                name: "ddd-architecture".to_owned(),
                reason: "mode:doc".to_owned(),
            },
            af_core::record::SkippedSkill {
                name: "app-shell-error-contract".to_owned(),
                reason: "mode:doc".to_owned(),
            },
        ];
        let payload = json!({
            "invocation": "work#1",
            "attempt": 1,
            "role": "worker",
            "render_digest": "a".repeat(64),
            "prefix_digest": "b".repeat(64),
            "suffix_digest": "c".repeat(64),
            "prefix_bytes": 100,
            "suffix_bytes": 50,
            "est_tokens": 38,
            "placement": "system_append",
            "delivery": "offered",
            "channel": "argv",
            "suffix_delivery": "guaranteed",
            "render_ref": {"path": "runs/r/render/1.md", "sha256": "a".repeat(64)},
            "prompt_ref": {"ref": "work.md", "sha256": "d".repeat(64)},
            "skills": [],
            "budget": {"per_node_max": 131072, "used": 0, "over": false},
            "truncated": [],
            "kit_version": "test",
            "skipped_skills": skipped,
        });
        let decoded: af_core::record::RenderEmitted = serde_json::from_value(payload).unwrap();
        assert_eq!(decoded.skipped_skills, skipped);
    }

    #[test]
    fn b_off_gate_recognizes_afdesk_and_af_env_values() {
        assert!(!b_off_enabled_values(None, None));
        assert!(!b_off_enabled_values(Some("0"), Some("0")));
        assert!(!b_off_enabled_values(Some("true"), Some("false")));
        assert!(b_off_enabled_values(Some("1"), None));
        assert!(b_off_enabled_values(Some(" 1 "), None));
        assert!(b_off_enabled_values(None, Some("1")));
        assert!(b_off_enabled_values(Some("0"), Some("1")));
    }

    #[test]
    fn render_now_with_mode_mcp_fails_closed_on_missing_pin_sha_mismatch_and_invalid_index_companion()
     {
        let tmp = std::env::temp_dir().join(format!("af-interp-mcp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("agent-flow")).unwrap();
        let run = "0192f3a4-5b6c-7001-8000-000000000099";
        let dir = RunDir::create(&tmp, run).unwrap();
        let lock = dir.lock().unwrap();

        let skill_body = b"---\nname: alpha-skill\ndescription: Alpha desc\n---\nALPHA BODY\n";
        let skill_sha = sha256_hex(skill_body);
        let comp_body = b"COMPANION\n";
        let comp_sha = sha256_hex(comp_body);
        let prompt_bytes = b"work prompt\n";
        let prompt_sha = sha256_hex(prompt_bytes);

        dir.write_in(&lock, "bundle", "skill-alpha-skill.md", skill_body)
            .unwrap();
        dir.write_in(&lock, "bundle/skills/alpha-skill", "SKILL.md", skill_body)
            .unwrap();
        dir.write_in(
            &lock,
            "bundle/skills/alpha-skill/references",
            "guide.md",
            comp_body,
        )
        .unwrap();
        dir.write_in(&lock, "bundle/prompts", "work.md", prompt_bytes)
            .unwrap();
        drop(lock);

        let root = tmp.join("agent-flow").join("runs").join(run);
        let digest = af_core::graph::expand(&af_core::graph::core_stage1()).digest();
        let make_state = |skills_val: Value, placement_sha: &str| {
            let bundle_payload = json!({
                "graph": {
                    "id": "core-stage1",
                    "version": 1,
                    "digest_source": "d",
                    "digest_expanded": digest,
                    "treatment_digest": "d",
                    "subgraphs": {},
                    "node_types": {},
                    "prompts": {"prompts/work.md": prompt_sha},
                    "loader_format": "1",
                    "source": null,
                    "eval_status": "candidate",
                    "selected_by": "explicit"
                },
                "team": null,
                "skills": skills_val,
                "skills_placements": {
                    "work": [["alpha-skill", placement_sha, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855", null]]
                },
                "skills_form": {"work": "index"},
                "profile": {
                    "stacks": [],
                    "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                    "detect_rules_digest": "d",
                    "stacks_declaration_digest": "d",
                    "effective_digest": "d"
                }
            });
            let actor: af_core::record::Actor =
                serde_json::from_value(json!({"kind": "controller"})).unwrap();
            let make_rec = |seq: u64, kind: &str, payload: Payload| -> Record {
                Record {
                    seq,
                    ts: "2026-01-01T00:00:00Z".into(),
                    kind: kind.into(),
                    task: None,
                    attempt: None,
                    actor: actor.clone(),
                    payload,
                    hash: format!("h{seq}"),
                }
            };
            let records = vec![
                make_rec(
                    1,
                    "run.created",
                    Payload::RunCreated(
                        serde_json::from_value(json!({
                            "kit_version": VERSION,
                            "render_format": "two-layer/8",
                            "pricing_digest": "d",
                            "prompt_protocol_digest": "d",
                            "providers": [],
                            "host_compat": {"host": "claude", "registered": true, "roles": []},
                            "enforcement": "none",
                            "integration_base_oid": "a",
                            "cost": {"coverage": "c"},
                            "security_digest": "S"
                        }))
                        .unwrap(),
                    ),
                ),
                make_rec(
                    2,
                    "bundle.pinned",
                    Payload::BundlePinned(serde_json::from_value(bundle_payload).unwrap()),
                ),
                make_rec(
                    3,
                    "node.entered",
                    Payload::NodeEntered(
                        serde_json::from_value(json!({
                            "invocation": "work#1",
                            "path": "work",
                            "kind": "agent_step",
                            "scope": "task",
                            "cause": "start",
                            "inputs": {}
                        }))
                        .unwrap(),
                    ),
                ),
            ];
            fold(&records)
        };

        let valid_pin = |comp_path: &str, comp_bytes: u64, pin_sha: &str| {
            json!({
                "alpha-skill": {
                    "sha256": pin_sha,
                    "tier": "project",
                    "bytes": skill_body.len(),
                    "inject": [],
                    "available": [],
                    "source": {"kind": "repo"},
                    "eval_status": "candidate",
                    "shadows": [],
                    "host_delivery": "offered",
                    "attached_to": [{"path": "work", "cause": "attached:team"}],
                    "locked": false,
                    "shadowable": false,
                    "required_read": false,
                    "files": [{"path": comp_path, "sha256": comp_sha, "bytes": comp_bytes}]
                }
            })
        };

        let valid_state = make_state(
            valid_pin("references/guide.md", comp_body.len() as u64, &skill_sha),
            &skill_sha,
        );
        assert!(render_now_with_mode(&dir, run, &valid_state, &root, true).is_some());

        let missing_pin_state = make_state(json!({}), &skill_sha);
        assert!(render_now_with_mode(&dir, run, &missing_pin_state, &root, true).is_none());

        let other_sha = "f".repeat(64);
        let mismatched_pin_sha = make_state(
            valid_pin("references/guide.md", comp_body.len() as u64, &other_sha),
            &skill_sha,
        );
        assert!(render_now_with_mode(&dir, run, &mismatched_pin_sha, &root, true).is_none());

        let bad_comp_path = make_state(
            valid_pin("references/<bad>.md", comp_body.len() as u64, &skill_sha),
            &skill_sha,
        );
        assert!(render_now_with_mode(&dir, run, &bad_comp_path, &root, true).is_none());

        let bad_comp_len = make_state(
            valid_pin(
                "references/guide.md",
                comp_body.len() as u64 + 1,
                &skill_sha,
            ),
            &skill_sha,
        );
        assert!(render_now_with_mode(&dir, run, &bad_comp_len, &root, true).is_none());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
