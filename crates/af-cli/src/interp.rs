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
//! over (superseded or the run done) as `unobserved` with `null` usage —
//! never zero — and records the agent's advisory handoff checkpoints.

use std::path::Path;

use af_core::Decision;
use af_core::ledger::{Record, sha256_hex};
use af_core::next::{Effect, State, fold};
use af_core::record::{CostKind, CostStatus, Payload};
use af_core::render::{self, Inputs, SkillBody};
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
}

fn rec(kind: &str, payload: Value, task: Option<&str>, attempt: Option<u64>) -> Map<String, Value> {
    start::record(kind, payload, start::controller_actor(), task, attempt)
}

/// The host pre-record of attempt `attempt` (§16.2: confirmed later).
pub fn host_call(attempt: u64, invocation: Option<&str>) -> Value {
    let mut call = start::host_cost_call(attempt);
    if let Some(inv) = invocation {
        call["node_invocation"] = json!(inv);
    }
    call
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

/// Confirm the open host calls of finished attempts (`all`: the run is
/// ending) as `unobserved`: the host transcript is not reachable from the
/// controller in 1a, and an unobserved call is `null`, never zero (§16.2).
fn confirm_host_calls(l: &mut impl Ledger, all: bool) -> Result<usize, Fail> {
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
        l.push(rec(
            "cost.call",
            json!({
                "call_id": call_id, "kind": "host", "model_requested": null, "model_observed": null,
                "fallback": null, "kit_version": VERSION, "effort": null, "input_tokens": null,
                "cache_creation_input_tokens": null, "cache_read_input_tokens": null,
                "output_tokens": null, "usd": null, "status": "unobserved", "attempt": attempt,
                "node_invocation": invocation,
            }),
            task.as_deref(),
            attempt,
        ))?;
        n += 1;
    }
    Ok(n)
}

// --- handoff checkpoints (G-P5·G-P16) ------------------------------------------------------

/// Largest handoff file collect reads (§8.3: 16 KiB).
const HANDOFF_MAX: usize = 16 * 1024;
const DECISION_TEXT_MAX: usize = 512;
const DECISIONS_MAX: usize = 32;

/// Why a handoff is invalid (closed words: `handoff.written.reason` is
/// checked like every free string, and these carry no agent text).
fn handoff_invalid(bytes: &[u8]) -> Option<&'static str> {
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
    let Some(map) = value.as_object() else {
        return Some("schema_invalid");
    };
    let allowed = [
        "schema",
        "summary",
        "done",
        "next",
        "open_questions",
        "decisions",
        "final",
    ];
    if map.keys().any(|k| !allowed.contains(&k.as_str())) || map.get("schema") != Some(&json!(1)) {
        return Some("schema_invalid");
    }
    let strings = |key: &str, max: usize| -> bool {
        match map.get(key) {
            None => !matches!(key, "done" | "next"),
            Some(Value::Array(items)) => items.iter().all(|i| {
                i.as_str()
                    .is_some_and(|s| !s.is_empty() && s.chars().count() <= max)
            }),
            _ => false,
        }
    };
    let summary_ok = map
        .get("summary")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty() && s.chars().count() <= 2000);
    if !summary_ok
        || !strings("done", 500)
        || !strings("next", 500)
        || !strings("open_questions", 500)
    {
        return Some("schema_invalid");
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
                    Some("active" | "superseded")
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
    if map.get("final").is_some_and(|f| !f.is_boolean()) {
        return Some("schema_invalid");
    }
    None
}

/// Record a new checkpoint of `<ws>/.agent-flow-scratch/handoff.json` when
/// its bytes changed since the attempt's last `handoff.written`.
fn collect_handoff(l: &mut impl Ledger, ws: &Path) -> Result<Option<Value>, Fail> {
    let path = ws.join(".agent-flow-scratch").join("handoff.json");
    let bytes = match af_install::fsutil::read_regular(&path) {
        Ok(Some(bytes)) => bytes,
        _ => return Ok(None),
    };
    let Some((task, attempt)) = l.records().iter().rev().find_map(|r| match &r.payload {
        Payload::AttemptReserved(a) => Some((a.task.clone(), a.attempt)),
        _ => None,
    }) else {
        return Ok(None);
    };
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
    let reason = handoff_invalid(&bytes);
    let is_final = reason.is_none()
        && serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|v| v.get("final").and_then(Value::as_bool))
            .unwrap_or(false);
    let payload = json!({
        "path": ".agent-flow-scratch/handoff.json", "sha256": digest,
        "checkpoint_seq": mine.len() + 1, "final": is_final, "valid": reason.is_none(), "reason": reason,
    });
    l.push(rec(
        "handoff.written",
        payload.clone(),
        Some(&task),
        Some(attempt),
    ))?;
    Ok(Some(payload))
}

/// The latest valid handoff of the current attempt: `(attempt, summary, next)`.
fn handoff_excerpt(records: &[Record], ws: Option<&Path>) -> Option<(u64, String, Vec<String>)> {
    let (attempt, digest) = records.iter().rev().find_map(|r| match &r.payload {
        Payload::HandoffWritten(h) if h.valid => Some((r.attempt?, h.sha256.clone())),
        _ => None,
    })?;
    let bytes =
        af_install::fsutil::read_regular(&ws?.join(".agent-flow-scratch").join("handoff.json"))
            .ok()??;
    if sha256_hex(&bytes) != digest {
        return None;
    }
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let summary = value["summary"].as_str()?.to_owned();
    let next = value["next"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Some((attempt, summary, next))
}

/// The observation half: cost confirmations and handoff checkpoints.
pub fn collect(
    l: &mut impl Ledger,
    ws: Option<&Path>,
    observed: &mut Map<String, Value>,
) -> Result<(), Fail> {
    let confirmed = confirm_host_calls(l, false)?;
    if confirmed > 0 {
        observed.insert("cost_confirmed".into(), json!(confirmed));
    }
    if let Some(ws) = ws
        && let Some(h) = collect_handoff(l, ws)?
    {
        observed.insert(
            "handoff".into(),
            json!({"valid": h["valid"], "checkpoint_seq": h["checkpoint_seq"]}),
        );
    }
    Ok(())
}

// --- render -------------------------------------------------------------------------------

/// The render bytes of the active invocation from the bundle copy.
pub fn render_now(
    dir: &RunDir,
    run: &str,
    state: &State,
    ws: Option<&Path>,
) -> Option<render::Render> {
    let exp = state.graph()?;
    let inv = state.active()?;
    let node = exp.node(&inv.path)?;
    let bundle = state.records().iter().find_map(|r| match &r.payload {
        Payload::BundlePinned(b) => Some(b.clone()),
        _ => None,
    })?;
    let prompt_ref = node.param_str("prompt_ref").map(str::to_owned);
    let prompt = prompt_ref.as_ref().and_then(|reference| {
        let (sub, name) = reference.rsplit_once('/').unwrap_or(("", reference));
        let subdir = if sub.is_empty() {
            "bundle".to_owned()
        } else {
            format!("bundle/{sub}")
        };
        dir.read_in(&subdir, name).ok().flatten()
    });
    let placed = bundle
        .skills_placements
        .get(&inv.path)
        .cloned()
        .unwrap_or_default();
    let mut bodies: Vec<(String, String, Vec<u8>, String, String)> = Vec::new();
    for (name, sha, _, _) in &placed {
        let body = dir
            .read_in("bundle", &format!("skill-{name}.md"))
            .ok()
            .flatten()
            .unwrap_or_default();
        let pin = bundle.skills.get(name);
        let cause = pin
            .and_then(|p| {
                p.attached_to
                    .iter()
                    .find(|a| a.path == inv.path)
                    .map(|a| a.cause.clone())
            })
            .unwrap_or_else(|| "graph".to_owned());
        let tier = pin.map_or_else(|| "kit".to_owned(), |p| p.tier.clone());
        bodies.push((name.clone(), sha.clone(), body, cause, tier));
    }
    let skills = bodies
        .iter()
        .map(|(name, sha, body, cause, tier)| SkillBody {
            name,
            sha256: sha,
            body,
            cause,
            tier,
        })
        .collect();
    let plan = state.records().iter().rev().find_map(|r| match &r.payload {
        Payload::PlanValidated(p) => Some(p.rev),
        _ => None,
    });
    let mut files = Vec::new();
    if let Some(rev) = plan
        && let Ok(Some(bytes)) = dir.read_in("plan", &format!("{rev}.json"))
    {
        files.push((
            format!("runs/{run}/plan/{rev}.json"),
            sha256_hex(&bytes),
            Some(bytes.len() as u64),
        ));
    }
    let inputs = Inputs {
        run,
        prompt: match (&prompt_ref, &prompt) {
            (Some(r), Some(b)) => Some((r.as_str(), b.as_slice())),
            _ => None,
        },
        skills,
        gates: crate::verify::gate_lines(dir, state.records()),
        files,
        handoff: handoff_excerpt(state.records(), ws),
        delivery: "offered",
    };
    render::render(state, &inputs)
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
    ws: Option<&Path>,
    invocation: &str,
    attempt: Option<u64>,
) -> Result<Option<Value>, Fail> {
    let state = fold(l.records());
    let already = l.records().iter().rev().find_map(|r| match &r.payload {
        Payload::RenderEmitted(e) if e.invocation == invocation && e.attempt == attempt => {
            Some(e.clone())
        }
        _ => None,
    });
    if let Some(e) = already {
        let path = dir_path(root, &e.render_ref.path);
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        return Ok(Some(json!({
            "path": path.to_string_lossy(), "sha256": e.render_digest, "est_tokens": e.est_tokens,
            "prefix_digest": e.prefix_digest, "delivery": e.delivery,
            "summary": summary(text.split_once("\n---\n").map_or(text.as_str(), |(_, s)| s)),
        })));
    }
    let Some(r) = render_now(dir, run, &state, ws) else {
        return Ok(None);
    };
    let bytes = r.bytes();
    let name = render_name(invocation, attempt);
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
                "name": name, "sha256": sha, "bytes": pin.map_or(0, |p| p.bytes),
                "cause": pin.and_then(|p| p.attached_to.iter().find(|a| a.path == inv_path).map(|a| a.cause.clone()))
                    .unwrap_or_else(|| "graph".to_owned()),
            })
        })
        .collect();
    let used: u64 = skills.iter().filter_map(|s| s["bytes"].as_u64()).sum();
    let per_node_max = 128 * 1024;
    let rel = format!("runs/{run}/render/{name}");
    let payload = json!({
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
    let task = state.records().iter().rev().find_map(|x| match &x.payload {
        Payload::AttemptReserved(a) => Some(a.task.clone()),
        _ => None,
    });
    l.push(rec(
        "render.emitted",
        payload,
        task.as_deref().filter(|_| attempt.is_some()),
        attempt,
    ))?;
    let path = dir_path(root, &rel);
    Ok(Some(json!({
        "path": path.to_string_lossy(), "sha256": r.digest(), "est_tokens": r.est_tokens(),
        "prefix_digest": r.prefix_digest(), "delivery": "offered", "summary": summary(&r.suffix),
    })))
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
    pub edges: usize,
}

/// Carry out the Decision's effects until it needs something this
/// `continue` cannot do itself (verify, review, a person) or is settled.
pub fn advance(
    l: &mut impl Ledger,
    dir: &RunDir,
    root: &Path,
    run: &str,
    ws: Option<&Path>,
) -> Result<Driven, Fail> {
    let mut out = Driven::default();
    // Bounded: one transition per round; the graph's fuel bounds the rest.
    for _ in 0..64 {
        let next = fold(l.records()).next_step();
        match next.effect {
            Effect::Edge {
                edge,
                spec_checked,
                adopted,
            } => {
                if let Some((result, missing)) = spec_checked {
                    l.push(rec(
                        "spec.checked",
                        json!({"result": result, "missing": missing}),
                        None,
                        None,
                    ))?;
                }
                for (seq, sha) in adopted {
                    l.push(rec(
                        "node.adopted",
                        json!({"node_invocation": edge.from_invocation, "receipt_ref": format!("seq:{seq}"), "sha": sha}),
                        None,
                        None,
                    ))?;
                }
                l.push(rec(
                    "edge.taken",
                    af_core::next::edge_payload(&edge, VERSION),
                    None,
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
                l.push(rec(
                    "attempt.reserved",
                    json!({"task": task, "attempt": attempt, "nonce": nonce, "cause": cause}),
                    Some(&task),
                    Some(attempt),
                ))?;
                l.push(rec(
                    "cost.call",
                    host_call(attempt, Some(&invocation)),
                    Some(&task),
                    Some(attempt),
                ))?;
                confirm_host_calls(l, false)?;
            }
            Effect::Render {
                invocation,
                attempt,
                ..
            } => {
                let n = attempt.as_ref().map(|a| a.1);
                out.render = emit_render(l, dir, root, run, ws, &invocation, n)?;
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
            } => {
                for (seq, sha) in adopted {
                    l.push(rec(
                        "node.adopted",
                        json!({"node_invocation": invocation, "receipt_ref": format!("seq:{seq}"), "sha": sha}),
                        None,
                        None,
                    ))?;
                }
                confirm_host_calls(l, true)?;
                l.push(rec("run.done", json!({"sha": sha}), None, None))?;
                break;
            }
            Effect::None => break,
        }
    }
    Ok(out)
}
