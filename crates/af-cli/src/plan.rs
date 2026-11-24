//! `af plan submit <file|->` (design §6 `plan submit`, §10.1 `plan` kind,
//! product-gaps G-P5·G-P7; §20.2 PR 11).
//!
//! The validator runs under the run lock against the ledger it read and
//! records exactly one fact:
//!
//! - `plan.validated{rev, cause, spec_rev, tasks[{task_id, def_digest,
//!   unchanged_from_rev}]}` (after `plan.proposed{spec_rev, plan_digest}`;
//!   the plan body is `runs/<run>/plan/<rev>.json`, not the ledger), or
//! - `plan.rejected{reason, errors[{path, expected, got}]}` with the closed
//!   reason enum: `schema_invalid` (wire limits — 256 KiB, depth 16,
//!   duplicate keys, unknown fields, partial JSON — and the embedded
//!   `plan-submit` schema; never counted against `max_plan_submissions`),
//!   `secret_shaped` (a free string that looks like a credential: no text of
//!   it reaches the ledger), `stale_spec_rev`, `max_tasks`,
//!   `unassigned_criteria`, `bad_depends_on`, `write_scope`, `no_change`;
//!   for a graph with a `fan_out` also `write_scope_overlap`,
//!   `write_scope_wildcard`, `depends_on_unsupported` and — `orchestrate@1`
//!   only, whose plan may name a top-level `frozen` set (proposal
//!   orchestrate-mode §0 rule S) — `write_scope_frozen`.
//!
//! A re-sent copy of the plan the plan node has not consumed yet is a no-op
//! (`unchanged`, nothing recorded) — distinct from `no_change`, the
//! rejection of an unchanged plan where a new revision is due (§10.1, R11).
//! `errors[].got` never carries the submitted text: it names a type, a
//! length or a count.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

use af_core::graph::Kind;
use af_core::ledger::{Record, canonical, sha256_hex};
use af_core::next::{Effect, fold, spec_latest};
use af_core::record::Payload;
use af_decl::schema::Cx;
use serde_json::{Map, Value, json};

use crate::lifecycle::{self, Select};
use crate::store::{AppendError, RunDir};
use crate::{VERSION, line, runsel, start};

type Outcome = Result<(String, u8), (String, u8)>;

/// The wire limits of a submission (G-P5).
const MAX_BYTES: usize = 256 * 1024;
const MAX_DEPTH: usize = 16;

pub struct PlanOpts {
    pub select: Select,
    pub file: String,
}

pub fn parse(args: &[&str]) -> Option<PlanOpts> {
    let ["submit", rest @ ..] = args else {
        return None;
    };
    let mut select = Select::default();
    let mut file = None;
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "--run" if select.run.is_none() => {
                let id = rest.get(i + 1)?;
                if !runsel::is_uuidv7(id) {
                    return None;
                }
                select.run = Some((*id).to_owned());
                i += 1;
            }
            "--worktree" if select.worktree.is_none() => {
                select.worktree = Some((*rest.get(i + 1)?).to_owned());
                i += 1;
            }
            word if file.is_none() && (word == "-" || !word.starts_with('-')) => {
                file = Some(word.to_owned());
            }
            _ => return None,
        }
        i += 1;
    }
    Some(PlanOpts {
        select,
        file: file?,
    })
}

struct Errors(Vec<Value>);

/// The fixed placeholder for a secret-shaped free string in a rejection
/// payload (v2.10.14): it is not derived from the text it replaces.
const REDACTED: &str = "<redacted:secret_shaped>";

/// A free string of a rejection payload, secret-checked before append.
fn scrub(text: &str) -> String {
    if af_core::secret::secret_shaped(text).is_some() {
        REDACTED.to_owned()
    } else {
        text.to_owned()
    }
}

impl Errors {
    fn push(&mut self, path: &str, expected: &str, got: impl Into<String>) {
        self.0
            .push(json!({"path": path, "expected": expected, "got": got.into()}));
    }
}

fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn depth(v: &Value) -> usize {
    match v {
        Value::Array(a) => 1 + a.iter().map(depth).max().unwrap_or(0),
        Value::Object(m) => 1 + m.values().map(depth).max().unwrap_or(0),
        _ => 0,
    }
}

fn is_task_id(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

fn string_len(v: &Value, path: &str, min: usize, max: usize, e: &mut Errors) -> bool {
    match v.as_str() {
        Some(s) if (min..=max).contains(&s.chars().count()) => true,
        Some(s) => {
            e.push(
                path,
                &format!("string of {min}..{max} characters"),
                format!("string of {} characters", s.chars().count()),
            );
            false
        }
        None => {
            e.push(path, "string", type_name(v));
            false
        }
    }
}

fn string_list(v: Option<&Value>, path: &str, min_items: usize, max: usize, e: &mut Errors) {
    match v {
        Some(Value::Array(items)) => {
            if items.len() < min_items {
                e.push(
                    path,
                    &format!("array of at least {min_items} item(s)"),
                    format!("array of {}", items.len()),
                );
            }
            for (i, item) in items.iter().enumerate() {
                string_len(item, &format!("{path}[{i}]"), 1, max, e);
            }
        }
        Some(other) => e.push(path, "array", type_name(other)),
        None => e.push(path, "array", "missing"),
    }
}

/// The most paths a plan's `frozen` set names.
const FROZEN_MAX: usize = 64;

/// The embedded `plan-submit` schema (assets/schemas/plan-submit.schema.json).
/// `frozen` is a key of an `orchestrate@1` plan only (`frozen_ok`); for every
/// other graph it stays an unknown key.
fn schema_errors(v: &Value, frozen_ok: bool) -> Vec<Value> {
    let mut e = Errors(Vec::new());
    let Some(top) = v.as_object() else {
        e.push("$", "object", type_name(v));
        return e.0;
    };
    for key in top.keys() {
        if key == "frozen" && frozen_ok {
            match top.get("frozen") {
                Some(Value::Array(items)) if items.len() > FROZEN_MAX => e.push(
                    "$.frozen",
                    &format!("array of at most {FROZEN_MAX} path(s)"),
                    format!("array of {}", items.len()),
                ),
                frozen => string_list(frozen, "$.frozen", 0, 512, &mut e),
            }
            continue;
        }
        if !["schema", "spec_rev", "tasks"].contains(&key.as_str()) {
            e.push(&format!("$.{}", scrub(key)), "no such key", "unknown key");
        }
    }
    if top.get("schema") != Some(&json!(1)) {
        e.push(
            "$.schema",
            "1",
            top.get("schema").map_or("missing", type_name),
        );
    }
    match top.get("spec_rev") {
        Some(n) if n.as_u64().is_some_and(|n| n >= 1) => {}
        Some(other) => e.push("$.spec_rev", "integer ≥ 1", type_name(other)),
        None => e.push("$.spec_rev", "integer ≥ 1", "missing"),
    }
    match top.get("tasks") {
        Some(Value::Array(tasks)) if !tasks.is_empty() => {
            for (i, task) in tasks.iter().enumerate() {
                let path = format!("$.tasks[{i}]");
                let Some(t) = task.as_object() else {
                    e.push(&path, "object", type_name(task));
                    continue;
                };
                for key in t.keys() {
                    if ![
                        "task_id",
                        "title",
                        "criteria",
                        "write_scope",
                        "depends_on",
                        "notes",
                        "test_first",
                    ]
                    .contains(&key.as_str())
                    {
                        e.push(
                            &format!("{path}.{}", scrub(key)),
                            "no such key",
                            "unknown key",
                        );
                    }
                }
                match t.get("task_id").and_then(Value::as_str) {
                    Some(id) if is_task_id(id) => {}
                    Some(_) => e.push(
                        &format!("{path}.task_id"),
                        "^[a-z0-9][a-z0-9-]{0,63}$",
                        "string not matching",
                    ),
                    None => e.push(
                        &format!("{path}.task_id"),
                        "string",
                        t.get("task_id").map_or("missing", type_name),
                    ),
                }
                match t.get("title") {
                    Some(title) => {
                        string_len(title, &format!("{path}.title"), 1, 200, &mut e);
                    }
                    None => e.push(&format!("{path}.title"), "string", "missing"),
                }
                string_list(
                    t.get("criteria"),
                    &format!("{path}.criteria"),
                    1,
                    64,
                    &mut e,
                );
                string_list(
                    t.get("write_scope"),
                    &format!("{path}.write_scope"),
                    1,
                    512,
                    &mut e,
                );
                if let Some(deps) = t.get("depends_on") {
                    match deps.as_array() {
                        Some(items) => {
                            for (j, d) in items.iter().enumerate() {
                                if !d.as_str().is_some_and(is_task_id) {
                                    e.push(
                                        &format!("{path}.depends_on[{j}]"),
                                        "task id",
                                        type_name(d),
                                    );
                                }
                            }
                        }
                        None => e.push(&format!("{path}.depends_on"), "array", type_name(deps)),
                    }
                }
                if let Some(notes) = t.get("notes") {
                    string_len(notes, &format!("{path}.notes"), 0, 1024, &mut e);
                }
                if let Some(tf) = t.get("test_first") {
                    test_first_errors(tf, &format!("{path}.test_first"), &mut e);
                }
            }
        }
        Some(Value::Array(_)) => e.push("$.tasks", "array of at least 1 item(s)", "array of 0"),
        Some(other) => e.push("$.tasks", "array", type_name(other)),
        None => e.push("$.tasks", "array", "missing"),
    }
    e.0
}

/// `test_first: {kind: new|repair, test_ids: [1..16 strings]}` (proposal
/// `bugfix-evidence-graph.md` §3.1): which test the controller's RED/GREEN
/// check targets — a target, never evidence.
fn test_first_errors(v: &Value, path: &str, e: &mut Errors) {
    let Some(o) = v.as_object() else {
        e.push(path, "object", type_name(v));
        return;
    };
    for key in o.keys() {
        if !["kind", "test_ids"].contains(&key.as_str()) {
            e.push(
                &format!("{path}.{}", scrub(key)),
                "no such key",
                "unknown key",
            );
        }
    }
    match o.get("kind").and_then(Value::as_str) {
        Some("new" | "repair") => {}
        _ => e.push(
            &format!("{path}.kind"),
            "\"new\" or \"repair\"",
            o.get("kind").map_or("missing", type_name),
        ),
    }
    match o.get("test_ids").and_then(Value::as_array) {
        Some(ids) if (1..=16).contains(&ids.len()) => {
            string_list(o.get("test_ids"), &format!("{path}.test_ids"), 1, 256, e)
        }
        _ => e.push(
            &format!("{path}.test_ids"),
            "array of 1–16 test ids",
            o.get("test_ids").map_or("missing", type_name),
        ),
    }
}

/// Every free string of the plan with its path (the G-P7 check).
fn free_strings(v: &Value, path: &str, out: &mut Vec<(String, String)>) {
    match v {
        Value::String(s) => out.push((path.to_owned(), s.clone())),
        Value::Array(a) => {
            for (i, item) in a.iter().enumerate() {
                free_strings(item, &format!("{path}[{i}]"), out);
            }
        }
        Value::Object(m) => {
            for (k, item) in m {
                free_strings(item, &format!("{path}.{k}"), out);
            }
        }
        _ => {}
    }
}

/// A `write_scope_overlap` rejection naming the pair (proposal parallel-fanout §3.1 P2).
fn reject_pair(errors: Vec<Value>, pair: [&str; 2]) -> Map<String, Value> {
    let mut record = reject("write_scope_overlap", errors);
    if let Some(payload) = record.get_mut("payload").and_then(Value::as_object_mut) {
        payload.insert("pair".into(), json!(pair));
    }
    record
}

/// The literal prefix of a `write_scope` pattern: its segments before the
/// first segment with a glob character (a trailing `/` names a directory).
fn literal_prefix(pattern: &str) -> Vec<&str> {
    pattern
        .split('/')
        .filter(|s| !s.is_empty())
        .take_while(|s| !s.contains(['*', '?', '[']))
        .collect()
}

/// The conservative overlap rule P2 (proposal parallel-fanout §3.1): two
/// patterns overlap when (a) a tracked path of the base matches both, or (b)
/// one literal prefix is a prefix of the other (new files at the same place).
/// A false positive (refusing a plan that would not collide) is accepted.
fn overlaps(a: &str, b: &str, tracked: &[String]) -> bool {
    let (pa, pb) = (literal_prefix(a), literal_prefix(b));
    let n = pa.len().min(pb.len());
    pa[..n] == pb[..n]
        || tracked
            .iter()
            .any(|t| af_evidence::glob::matches(a, t) && af_evidence::glob::matches(b, t))
}

/// P2–P4 of a plan for a graph with a `fan_out` (proposal parallel-fanout
/// §3.1): no `**`, no `depends_on` (first unit), no overlapping task pair;
/// then rule S (2) (proposal orchestrate-mode §0): no task scope overlaps
/// the plan's `frozen` set, by the same conservative rule. Inputs are the
/// plan and the base's tracked paths only (INV-1).
fn parallel_rejection(
    tasks: &[Value],
    frozen: &[String],
    tracked: &[String],
) -> Option<Map<String, Value>> {
    let scope = |t: &Value| -> Vec<String> {
        t["write_scope"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    let wild: Vec<Value> = tasks
        .iter()
        .enumerate()
        .filter(|(_, t)| af_evidence::write_scope::is_wildcard(&scope(t)))
        .map(|(i, _)| json!({"path": format!("$.tasks[{i}].write_scope"), "expected": "a scope narrower than ** (a parallel plan)", "got": "wildcard"}))
        .collect();
    if !wild.is_empty() {
        return Some(reject("write_scope_wildcard", wild));
    }
    let deps: Vec<Value> = tasks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.get("depends_on").and_then(Value::as_array).is_some_and(|d| !d.is_empty()))
        .map(|(i, _)| json!({"path": format!("$.tasks[{i}].depends_on"), "expected": "no dependency (this graph runs independent tasks; use core-stage1@1 for sequential work)", "got": "dependency"}))
        .collect();
    if !deps.is_empty() {
        return Some(reject("depends_on_unsupported", deps));
    }
    for i in 0..tasks.len() {
        for j in i + 1..tasks.len() {
            let (si, sj) = (scope(&tasks[i]), scope(&tasks[j]));
            if si
                .iter()
                .any(|a| sj.iter().any(|b| overlaps(a, b, tracked)))
            {
                let (ti, tj) = (
                    tasks[i]["task_id"].as_str().unwrap_or(""),
                    tasks[j]["task_id"].as_str().unwrap_or(""),
                );
                let mut pair = [ti, tj];
                af_core::sort::ord(&mut pair);
                return Some(reject_pair(
                    vec![
                        json!({"path": format!("$.tasks[{i}].write_scope"), "expected": format!("disjoint from $.tasks[{j}].write_scope"), "got": "overlap"}),
                    ],
                    pair,
                ));
            }
        }
    }
    let frozen_overlaps: Vec<Value> = tasks
        .iter()
        .enumerate()
        .filter(|(_, t)| {
            scope(t)
                .iter()
                .any(|a| frozen.iter().any(|f| overlaps(a, f, tracked)))
        })
        .map(|(i, _)| json!({"path": format!("$.tasks[{i}].write_scope"), "expected": "disjoint from $.frozen (no slice writes a frozen path)", "got": "overlap"}))
        .collect();
    if !frozen_overlaps.is_empty() {
        return Some(reject("write_scope_frozen", frozen_overlaps));
    }
    None
}

/// The plan's `frozen` paths (an `orchestrate@1` plan; empty otherwise).
pub(crate) fn frozen_of(plan: &Value) -> Vec<String> {
    plan.get("frozen")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

fn reject(reason: &str, errors: Vec<Value>) -> Map<String, Value> {
    let errors: Vec<Value> = errors
        .into_iter()
        .map(|mut error| {
            if let Some(map) = error.as_object_mut() {
                for key in ["path", "expected", "got"] {
                    if let Some(Value::String(text)) = map.get(key)
                        && text != REDACTED
                        && !(key == "got" && text.starts_with("<redacted:"))
                    {
                        let clean = scrub(text);
                        map.insert(key.to_owned(), Value::String(clean));
                    }
                }
            }
            error
        })
        .collect();
    start::record(
        "plan.rejected",
        json!({"reason": reason, "errors": errors}),
        start::controller_actor(),
        None,
        None,
    )
}

/// `def_digest = sha256(criteria[{id, content_digest(requirement, verifier)}],
/// write_scope, depends_on, verify, workspace)` (§5) — plus the plan's
/// `frozen` set when it names one (it narrows what every task may write;
/// rule S, proposal orchestrate-mode §0).
fn def_digest(task: &Value, items: &BTreeMap<String, Value>, frozen: &[String]) -> String {
    let criteria: Vec<Value> = task["criteria"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|id| {
            let content = items.get(id).cloned().unwrap_or(Value::Null);
            json!({"id": id, "content_digest": sha256_hex(&canonical(&content))})
        })
        .collect();
    let mut def = json!({
        "criteria": criteria,
        "write_scope": task["write_scope"],
        "depends_on": task.get("depends_on").cloned().unwrap_or_else(|| json!([])),
        "verify": null,
        "workspace": "integration",
    });
    // Only a task that names its test carries the key (older digests stay).
    if let Some(tf) = task.get("test_first") {
        def["test_first"] = tf.clone();
    }
    // Only a plan with a frozen set carries it (every other digest stays).
    if !frozen.is_empty() {
        def["frozen"] = json!(frozen);
    }
    sha256_hex(&canonical(&def))
}

fn read_input(file: &str) -> Result<Vec<u8>, (String, u8)> {
    let mut bytes = Vec::new();
    let limit = (MAX_BYTES + 1) as u64;
    if file == "-" {
        std::io::stdin()
            .take(limit)
            .read_to_end(&mut bytes)
            .map_err(|e| (format!("stdin: {e}"), 2))?;
    } else {
        std::fs::File::open(file)
            .and_then(|f| f.take(limit).read_to_end(&mut bytes))
            .map_err(|e| (format!("{file}: {e}"), 2))?;
    }
    Ok(bytes)
}

enum Judged {
    Reject(Map<String, Value>),
    Unchanged(u64),
    Validated {
        value: Value,
        tasks: Vec<Value>,
        spec_rev: u64,
    },
}

fn judge(bytes: &[u8], records: &[Record], tracked: Option<&[String]>) -> Judged {
    if bytes.len() > MAX_BYTES {
        return Judged::Reject(reject(
            "schema_invalid",
            vec![
                json!({"path": "$", "expected": format!("at most {MAX_BYTES} bytes"), "got": "larger"}),
            ],
        ));
    }
    let mut cx = Cx::new();
    let src = cx.add("plan");
    let value = match af_decl::yaml::load_json(bytes, "plan", src) {
        Ok(node) => node.to_json(),
        Err(_) => {
            return Judged::Reject(reject(
                "schema_invalid",
                vec![
                    json!({"path": "$", "expected": "one complete JSON object without duplicate keys", "got": "invalid JSON"}),
                ],
            ));
        }
    };
    if depth(&value) > MAX_DEPTH {
        return Judged::Reject(reject(
            "schema_invalid",
            vec![
                json!({"path": "$", "expected": format!("nesting depth ≤ {MAX_DEPTH}"), "got": "deeper"}),
            ],
        ));
    }
    let orchestrated = fold(records)
        .graph()
        .is_some_and(|g| af_core::graph::is_orchestrate(&g));
    let errors = schema_errors(&value, orchestrated);
    if !errors.is_empty() {
        return Judged::Reject(reject("schema_invalid", errors));
    }
    let mut strings = Vec::new();
    free_strings(&value, "$", &mut strings);
    let secrets: Vec<Value> = strings
        .iter()
        .filter_map(|(path, text)| {
            af_core::secret::secret_shaped(text).map(|kind| json!({"path": path, "expected": "no secret-shaped text", "got": format!("<redacted:{kind}>")}))
        })
        .collect();
    if !secrets.is_empty() {
        return Judged::Reject(reject("secret_shaped", secrets));
    }
    let tasks: Vec<Value> = value["tasks"].as_array().cloned().unwrap_or_default();
    let spec_rev = value["spec_rev"].as_u64().unwrap_or(0);
    let Some((latest_rev, items)) = spec_latest(records) else {
        return Judged::Reject(reject(
            "unassigned_criteria",
            vec![
                json!({"path": "$.tasks", "expected": "a run with a SPEC baseline", "got": "no SPEC"}),
            ],
        ));
    };
    if spec_rev != latest_rev {
        return Judged::Reject(reject(
            "stale_spec_rev",
            vec![
                json!({"path": "$.spec_rev", "expected": format!("{latest_rev}"), "got": format!("{spec_rev}")}),
            ],
        ));
    }
    let state = fold(records);
    let max_tasks = state
        .graph()
        .and_then(|g| {
            g.graph
                .nodes
                .iter()
                .find(|n| n.kind == Kind::Plan)
                .and_then(|n| n.param_u64("max_tasks"))
        })
        .unwrap_or(1);
    // A graph with a `test_first` node needs every task to name its test.
    let gated = state
        .graph()
        .is_some_and(|g| g.graph.nodes.iter().any(|n| n.kind == Kind::TestFirst));
    if gated {
        let missing: Vec<Value> = tasks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.get("test_first").is_none())
            .map(|(i, _)| json!({"path": format!("$.tasks[{i}].test_first"), "expected": "the task's reproduction test (this graph has a test_first gate)", "got": "missing"}))
            .collect();
        if !missing.is_empty() {
            return Judged::Reject(reject("schema_invalid", missing));
        }
    }
    if tasks.len() as u64 > max_tasks {
        return Judged::Reject(reject(
            "max_tasks",
            vec![
                json!({"path": "$.tasks", "expected": format!("at most {max_tasks} task(s)"), "got": format!("{} tasks", tasks.len())}),
            ],
        ));
    }
    // Every criterion of the bound spec rev assigned, no other id.
    let wanted: BTreeSet<&str> = af_core::sort::btree_set(items.iter().map(|i| i.spec_id.as_str()));
    let mut assigned: BTreeSet<&str> = BTreeSet::new();
    let mut errors = Vec::new();
    for (i, t) in tasks.iter().enumerate() {
        for (j, c) in t["criteria"].as_array().into_iter().flatten().enumerate() {
            let id = c.as_str().unwrap_or("");
            if wanted.contains(id) {
                assigned.insert(id);
            } else {
                errors.push(json!({"path": format!("$.tasks[{i}].criteria[{j}]"), "expected": "a criterion id of the spec", "got": "unknown id"}));
            }
        }
    }
    for id in wanted.difference(&assigned) {
        errors.push(json!({"path": "$.tasks", "expected": format!("criterion {id} assigned"), "got": "unassigned"}));
    }
    if !errors.is_empty() {
        return Judged::Reject(reject("unassigned_criteria", errors));
    }
    let ids: Vec<&str> = tasks.iter().filter_map(|t| t["task_id"].as_str()).collect();
    let mut errors = Vec::new();
    if af_core::sort::btree_set(ids.iter().copied()).len() != ids.len() {
        errors
            .push(json!({"path": "$.tasks", "expected": "unique task ids", "got": "duplicate id"}));
    }
    for (i, t) in tasks.iter().enumerate() {
        for (j, d) in t
            .get("depends_on")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            let d = d.as_str().unwrap_or("");
            if !ids.contains(&d) || Some(d) == t["task_id"].as_str() {
                errors.push(json!({"path": format!("$.tasks[{i}].depends_on[{j}]"), "expected": "another task of this plan", "got": "unknown or self"}));
            }
        }
    }
    if !errors.is_empty() {
        return Judged::Reject(reject("bad_depends_on", errors));
    }
    let mut errors = Vec::new();
    for (i, t) in tasks.iter().enumerate() {
        for (j, w) in t["write_scope"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let w = w.as_str().unwrap_or("");
            if w.starts_with('/') || w.split('/').any(|c| c == "..") || w.contains('\0') {
                errors.push(json!({"path": format!("$.tasks[{i}].write_scope[{j}]"), "expected": "a relative path or glob inside the workspace", "got": "absolute or escaping"}));
            }
        }
    }
    let frozen = frozen_of(&value);
    for (j, f) in frozen.iter().enumerate() {
        if f.starts_with('/') || f.split('/').any(|c| c == "..") || f.contains('\0') {
            errors.push(json!({"path": format!("$.frozen[{j}]"), "expected": "a relative path or glob inside the workspace", "got": "absolute or escaping"}));
        }
    }
    if !errors.is_empty() {
        return Judged::Reject(reject("write_scope", errors));
    }
    let fans_out = state
        .graph()
        .is_some_and(|g| g.graph.nodes.iter().any(|n| n.kind == Kind::FanOut));
    if fans_out
        && let Some(rejected) = parallel_rejection(&tasks, &frozen, tracked.unwrap_or_default())
    {
        return Judged::Reject(rejected);
    }
    let item_values: BTreeMap<String, Value> = af_core::sort::btree_map(items.iter().map(|i| {
        (
            i.spec_id.clone(),
            json!({"requirement": i.requirement, "verifier": i.verifier}),
        )
    }));
    let digested: Vec<Value> = tasks
        .iter()
        .map(|t| json!({"task_id": t["task_id"], "def_digest": def_digest(t, &item_values, &frozen)}))
        .collect();
    let latest = records.iter().rev().find_map(|r| match &r.payload {
        Payload::PlanValidated(p) => Some(p.clone()),
        _ => None,
    });
    if let Some(prev) = &latest {
        let same = prev.spec_rev == spec_rev
            && prev.tasks.len() == digested.len()
            && prev.tasks.iter().zip(&digested).all(|(a, b)| {
                json!(a.task_id) == b["task_id"] && json!(a.def_digest) == b["def_digest"]
            });
        if same {
            // Not consumed yet (the plan node would take it): a re-send.
            let pending = matches!(state.next_step().effect, Effect::Edge { ref edge, .. }
                if edge.key == "validated" || edge.key == af_core::graph::STALE_PLAN);
            return if pending {
                Judged::Unchanged(prev.rev)
            } else {
                Judged::Reject(reject(
                    "no_change",
                    vec![
                        json!({"path": "$.tasks", "expected": "a plan that differs from rev the run already used", "got": "unchanged"}),
                    ],
                ))
            };
        }
    }
    let tasks: Vec<Value> = digested
        .into_iter()
        .map(|mut t| {
            let unchanged = latest.as_ref().and_then(|prev| {
                prev.tasks
                    .iter()
                    .any(|p| {
                        json!(p.task_id) == t["task_id"] && json!(p.def_digest) == t["def_digest"]
                    })
                    .then_some(prev.rev)
            });
            t["unchanged_from_rev"] = json!(unchanged);
            t
        })
        .collect();
    Judged::Validated {
        value,
        tasks,
        spec_rev,
    }
}

/// The tracked paths of the integration workspace's HEAD (pinned git).
fn tracked_paths(common: &std::path::Path, records: &[Record]) -> Option<Vec<String>> {
    let af_install::kitjson::Installed::Present(kit) = af_install::self_installation()? else {
        return None;
    };
    let ctl = crate::gitctl::Ctl::from_record(&kit, common)?;
    let (_, ws, _, _) = runsel::integration_ws(records)?;
    let out = ctl
        .observe(&ws, &["ls-tree", "-r", "-z", "--name-only", "HEAD"])
        .ok()?;
    Some(
        out.split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect(),
    )
}

pub fn run(opts: &PlanOpts) -> Outcome {
    let w = lifecycle::here()?;
    let views = runsel::all(&w.leader, &w.common);
    let run = lifecycle::resolve(&w, &views, &opts.select, true)?.expect("required");
    lifecycle::refuse_foreign(&w, &views, &run)?;
    let bytes = read_input(&opts.file)?;
    let dir: RunDir = lifecycle::open_run(&w.common, &run)?;
    let lock = crate::scope::lock_run_bounded(&dir, &run)?;
    crate::scope::check_intent_under_lock(&dir, &w.common, &run, &lock)?;
    let read = lifecycle::read_records(&dir)?;
    if read.error.is_some() {
        return Err((
            format!(
                "run {run}: the ledger is damaged or newer than this kit — nothing was recorded"
            ),
            2,
        ));
    }
    let records = read.ledger.records;
    if let Some(pinned) = lifecycle::pinned_kit(&records)
        && pinned != VERSION
    {
        return Err((
            format!(
                "run {run} was started by kit {pinned}; this kit is {VERSION} — nothing was recorded"
            ),
            2,
        ));
    }
    if let Err(reason) = crate::judge_rules::judge_rules_compat(&records) {
        return Err((
            format!(
                "run {run}: incompatible judge_rules ({reason}) — plan refused, nothing was recorded"
            ),
            2,
        ));
    }
    crate::scope::check_not_held(&w.common, &run)?;
    if crate::scope::is_run_paused(&records) {
        return Err((format!("run_not_live: run {run} is paused"), 2));
    }
    if runsel::ended(&records) {
        return Err((format!("run {run} has ended — nothing was recorded"), 2));
    }
    // A pending spec delta withholds `plan.validated` too (R11 §5.2): the
    // plan binds to a SPEC rev the user has confirmed.
    if let Some((since, _)) = af_core::specdelta::pending(&records) {
        return Err((
            format!(
                "run {run}: the SPEC artifact changed (spec.observed seq {since}) and the delta is not confirmed — \
                 confirm it first (`af status`); nothing was recorded"
            ),
            2,
        ));
    }
    let state = fold(&records);
    // The active node: a plan submitted at the plan node is its input; one
    // submitted while a later run-scope node is active is a revision that
    // node consumes (R11 §5.1 C2). At the spec node, or in a graph without
    // a plan node, there is no plan to replace (V21).
    let active = state.graph().zip(state.active()).and_then(|(g, inv)| {
        let node = g.node(&inv.path)?;
        let has_plan = g.graph.nodes.iter().any(|n| n.kind == Kind::Plan);
        Some((node.kind, node.scope, inv.via, has_plan))
    });
    let at_plan = active.is_some_and(|(kind, _, _, _)| kind == Kind::Plan);
    // In `orchestrate@1` a plan opens a round, and a round opens only at the
    // plan node, through the rework edges (proposal orchestrate-mode §3): a
    // plan sent anywhere else — during the survey, while slices run, before
    // the integrated tree is verified — is no revision; nothing is recorded.
    // (A revision there would skip the survey's report check or reserve new
    // slice attempts while earlier generations may still run, INV-4.)
    let orchestrated = state
        .graph()
        .is_some_and(|g| af_core::graph::is_orchestrate(&g));
    let after_plan = !orchestrated
        && active.is_some_and(|(kind, scope, _, has_plan)| {
            has_plan
                && scope == af_core::graph::Scope::Run
                && !matches!(kind, Kind::Spec | Kind::Plan)
        });
    // Caps first (v2.10.14): a capped plan node takes no submission.
    if at_plan
        && let af_core::Decision::Blocked(
            af_core::Blocked::AttemptCap
            | af_core::Blocked::PlanRevsExhausted
            | af_core::Blocked::SchemaErrorCap { .. },
        ) = state.decide()
    {
        return Err((
            format!(
                "run {run}: the plan node is at its cap (`af status`) — a submission does not lift it; nothing was recorded"
            ),
            2,
        ));
    }
    // P2 (a): the tracked paths of the integration HEAD the branches start
    // from (a graph with a fan_out only).
    let tracked: Option<Vec<String>> = state
        .graph()
        .filter(|g| g.graph.nodes.iter().any(|n| n.kind == Kind::FanOut))
        .and_then(|_| tracked_paths(&w.common, &records));
    let judged = judge(&bytes, &records, tracked.as_deref());
    if !at_plan && !after_plan && !matches!(judged, Judged::Unchanged(_)) {
        return Err((
            format!(
                "run {run} is not at its plan node: a plan is submitted when the run asks for one (`af status`) — nothing was recorded"
            ),
            2,
        ));
    }
    let tail = records
        .last()
        .map_or(af_core::GENESIS.to_owned(), |r| r.hash.clone());
    let mut appended = Vec::new();
    let push = |dir: &RunDir,
                record: Map<String, Value>,
                tail: &str|
     -> Result<(u64, String), (String, u8)> {
        let mut record = record;
        record.insert("run".into(), json!(run));
        match dir.append_locked(&lock, record, tail) {
            Ok(seq) => {
                let read = lifecycle::read_records(dir)?;
                let hash = read
                    .ledger
                    .records
                    .last()
                    .map(|r| r.hash.clone())
                    .unwrap_or_default();
                Ok((seq, hash))
            }
            Err(AppendError::AbortedIntent) => {
                let _ = crate::scope::check_intent_under_lock(dir, dir.common(), &run, &lock);
                Err((
                    "run_not_live: run has pending abort intent; nothing appended".to_owned(),
                    2,
                ))
            }
            Err(AppendError::Conflict) => Err((
                "the ledger changed under the run lock; nothing appended".to_owned(),
                1,
            )),
            Err(AppendError::Io(e)) | Err(AppendError::DurabilityPending(e)) => {
                if e.kind() == std::io::ErrorKind::TimedOut {
                    Err((format!("busy: {e}"), 3))
                } else {
                    Err((format!("cannot append: {e}"), 1))
                }
            }
        }
    };
    let body = match judged {
        Judged::Unchanged(rev) => {
            json!({"run": run, "result": "unchanged", "rev": rev, "appended": []})
        }
        Judged::Reject(record) => {
            let reason = record["payload"]["reason"].clone();
            let errors = record["payload"]["errors"].clone();
            let (seq, _) = push(&dir, record, &tail)?;
            appended.push(seq);
            let out = json!({"run": run, "result": "rejected", "reason": reason, "errors": errors, "appended": appended});
            return Ok((line(&out), 2));
        }
        Judged::Validated {
            value,
            tasks,
            spec_rev,
        } => {
            let rev = records
                .iter()
                .filter_map(|r| match &r.payload {
                    Payload::PlanValidated(p) => Some(p.rev),
                    _ => None,
                })
                .max()
                .unwrap_or(0)
                + 1;
            // A plan node entered by a rework edge revises for that rework;
            // any other new rev replaces a plan the run already used.
            let reworked = active.is_some_and(|(kind, _, via, _)| {
                kind == Kind::Plan && via == Some(af_core::record::EdgeClass::Rework)
            });
            let cause = match rev {
                1 => "initial",
                _ if reworked => "rework",
                _ => "revision",
            };
            let body = canonical(&value);
            dir.write_in(&lock, "plan", &format!("{rev}.json"), &body)
                .map_err(|e| (format!("cannot write the plan file: {e}"), 1))?;
            let (seq, tail) = push(
                &dir,
                start::record(
                    "plan.proposed",
                    json!({"spec_rev": spec_rev, "plan_digest": sha256_hex(&body)}),
                    start::controller_actor(),
                    None,
                    None,
                ),
                &tail,
            )?;
            appended.push(seq);
            let (seq, _) = push(
                &dir,
                start::record(
                    "plan.validated",
                    json!({"rev": rev, "cause": cause, "spec_rev": spec_rev, "tasks": tasks}),
                    start::controller_actor(),
                    None,
                    None,
                ),
                &tail,
            )?;
            appended.push(seq);
            json!({"run": run, "result": "validated", "rev": rev, "appended": appended})
        }
    };
    Ok((line(&body), 0))
}
