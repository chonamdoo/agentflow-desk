//! Composition graphs (design §10): the model, the loader's static
//! expansion, the validator and the built-in `core-stage1@1`.
//!
//! A graph is `(id, version, nodes, edges, entry)`; `next()` interprets the
//! **expanded** graph only. Stage 1 expands no subgraph: the expansion adds
//! the loader-generated `revision` pseudo-edges (§10.2 R11 D-R17 —
//! `(n, stale(spec)) → <spec>` for every run-scope node but the spec node,
//! `(n, stale(plan)) → <plan>` for every run-scope node but spec and plan)
//! and the derived class of every edge. `digest_expanded` is the sha256 of
//! the canonical JSON of the expansion ([`Expanded::to_value`]); `bundle.
//! pinned.graph` pins it and `next()` refuses a pin it cannot reproduce
//! (`blocked(bundle_invalid)`, #224).
//!
//! The built-in graphs are data ([`builtin`]); the kit asset
//! `compositions/core-stage1/1.yaml` is the same graph as YAML and the kit's
//! own tests hold the two equal (V19: a stage-1 bundle loads only the
//! built-in graph). The validator ([`validate`]) reports every finding as
//! `{code, path, message, cycle?, related}` (§10.5) and never treats a check
//! it cannot decide as satisfied.

use alloc::borrow::ToOwned;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::ledger::{canonical, sha256_hex};
use crate::policy::Limits;

/// The loader's expansion rules version (a change is a re-measurement,
/// §10.6; it is an input of the treatment digest).
pub const LOADER_FORMAT: &str = "1";

/// The pseudo-node an edge may target (v1 `block`, §10.1).
pub const BLOCKED: &str = "@blocked";

pub const STALE_SPEC: &str = "stale(spec)";
pub const STALE_PLAN: &str = "stale(plan)";

// --- kinds -------------------------------------------------------------------------------

/// The closed core kind set (§10.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Spec,
    Plan,
    AgentStep,
    TestFirst,
    Contract,
    Findings,
    Verify,
    Review,
    SpecCheck,
    Approval,
    FanOut,
    Integrate,
    CiWatch,
    Exec,
    Subgraph,
    Exit,
    Done,
}

const KINDS: &[(&str, Kind)] = &[
    ("spec", Kind::Spec),
    ("plan", Kind::Plan),
    ("agent_step", Kind::AgentStep),
    ("test_first", Kind::TestFirst),
    ("contract", Kind::Contract),
    ("findings", Kind::Findings),
    ("verify", Kind::Verify),
    ("review", Kind::Review),
    ("spec_check", Kind::SpecCheck),
    ("approval", Kind::Approval),
    ("fan_out", Kind::FanOut),
    ("integrate", Kind::Integrate),
    ("ci_watch", Kind::CiWatch),
    ("exec", Kind::Exec),
    ("subgraph", Kind::Subgraph),
    ("exit", Kind::Exit),
    ("done", Kind::Done),
];

impl Kind {
    pub fn parse(name: &str) -> Option<Kind> {
        KINDS.iter().find(|(n, _)| *n == name).map(|(_, k)| *k)
    }

    pub fn name(self) -> &'static str {
        KINDS
            .iter()
            .find(|(_, k)| *k == self)
            .map(|(n, _)| *n)
            .expect("every kind is named")
    }

    /// Forward keys (§10.1 table).
    pub fn forward(self) -> &'static [&'static str] {
        match self {
            Kind::Spec => &["baselined"],
            Kind::Plan => &["validated"],
            Kind::AgentStep => &["exited"],
            Kind::TestFirst | Kind::Verify => &["green"],
            Kind::Contract => &["held"],
            Kind::Findings => &["bound"],
            Kind::Review => &["approve"],
            Kind::SpecCheck => &["met"],
            Kind::Approval => &["approve", "skipped"],
            Kind::FanOut => &["joined"],
            Kind::Integrate => &["merged"],
            Kind::CiWatch => &["green", "merged", "skipped"],
            Kind::Exec => &["ok", "unavailable"],
            Kind::Subgraph | Kind::Exit | Kind::Done => &[],
        }
    }

    /// Rework keys (§10.1 table).
    pub fn rework(self) -> &'static [&'static str] {
        match self {
            Kind::TestFirst => &["missing"],
            Kind::Contract => &["broken", "base_red"],
            Kind::Findings => &["unbound"],
            Kind::Verify => &["fail", "error"],
            Kind::Review => &["request-changes"],
            Kind::SpecCheck => &["unmet"],
            Kind::Approval => &["reject"],
            Kind::CiWatch => &["closed", "error"],
            Kind::Exec => &["fail", "error"],
            _ => &[],
        }
    }

    /// Keys whose edge class is `retry` (`integrate.conflict`).
    pub fn retry(self) -> &'static [&'static str] {
        match self {
            Kind::Integrate => &["conflict"],
            _ => &[],
        }
    }

    /// Keys whose edge class is `event` (`ci_watch`).
    pub fn event(self) -> &'static [&'static str] {
        match self {
            Kind::CiWatch => &["comments", "ci-failed"],
            _ => &[],
        }
    }

    /// Every key the kind can emit.
    pub fn emits(self) -> Vec<&'static str> {
        let mut out = Vec::new();
        out.extend_from_slice(self.forward());
        out.extend_from_slice(self.rework());
        out.extend_from_slice(self.retry());
        out.extend_from_slice(self.event());
        out
    }

    /// The first rollout stage that runs this kind (§10.1 last column).
    pub fn stage(self) -> u8 {
        match self {
            Kind::Spec
            | Kind::Plan
            | Kind::AgentStep
            | Kind::TestFirst
            | Kind::Contract
            | Kind::Verify
            | Kind::Review
            | Kind::SpecCheck
            | Kind::Done => 1,
            Kind::FanOut | Kind::Integrate => 3,
            // `findings` and the stage-5 `approval` run at stage 1 only in the
            // kit graph `figure-out@1` (V12, proposal figure-out-graph §5).
            Kind::Findings | Kind::Approval | Kind::Exec | Kind::Subgraph | Kind::Exit => 5,
            Kind::CiWatch => 6,
        }
    }

    /// Kinds a stage-1 kit runs inside the built-in `figure-out@1` only
    /// (V12; every other graph is refused them, proposal figure-out-graph §5).
    pub fn figure_out_only(self) -> bool {
        matches!(self, Kind::Findings | Kind::Approval)
    }

    /// Kinds that move HEAD (V09′).
    pub fn moves_head(self) -> bool {
        matches!(self, Kind::AgentStep | Kind::Integrate | Kind::FanOut)
    }

    /// The fact types the kind requires on every path from the entry (V08).
    pub fn requires(self) -> &'static [&'static str] {
        match self {
            Kind::Plan | Kind::AgentStep => &["spec.baselined"],
            Kind::TestFirst | Kind::Contract | Kind::Findings | Kind::Verify => &["evidence.tree"],
            Kind::Review => &["evidence.tree", "evidence.verify"],
            Kind::SpecCheck => &["evidence.verify", "evidence.spec"],
            Kind::FanOut => &["plan.validated"],
            Kind::Integrate => &["fan_out.joined"],
            // The done premise is fixed by the kind (§9, V10) — this is the
            // `disposition: pr` premise; [`Node::requires`] gives `report`'s.
            Kind::Done => DONE_PR_REQUIRES,
            _ => &[],
        }
    }

    /// The fact types the kind produces.
    pub fn produces(self) -> &'static [&'static str] {
        match self {
            Kind::Spec => &["spec.baselined"],
            Kind::Plan => &["plan.validated"],
            Kind::AgentStep => &["evidence.tree", "worker.exited"],
            Kind::TestFirst => &["evidence.test_first"],
            Kind::Contract => &["evidence.contract"],
            Kind::Findings => &["evidence.findings"],
            Kind::Verify => &["evidence.verify", "evidence.spec", "evidence.integrity"],
            Kind::Review => &["evidence.review"],
            Kind::SpecCheck => &["spec.checked"],
            Kind::FanOut => &["fan_out.joined", "evidence.tree"],
            Kind::Integrate => &["integration.merged", "evidence.tree"],
            Kind::Done => &["run.done"],
            _ => &[],
        }
    }
}

/// The fixed premise of a `done` node with `disposition: pr` (§9, V10).
const DONE_PR_REQUIRES: &[&str] = &[
    "evidence.tree",
    "evidence.verify",
    "evidence.spec",
    "evidence.review",
    "spec.checked",
];

/// The fixed premise of a `done` node with `disposition: report` (proposal
/// figure-out-graph §3.3; the approval of the bound report is V10r (a) and
/// the interpreter's `done(report)` premise).
const DONE_REPORT_REQUIRES: &[&str] = &["evidence.tree", "evidence.findings"];

/// What a `done` node ends the run as (the closed enum of proposal
/// figure-out-graph §3.3): `pr` is a code change (the §9 premise, push·PR·
/// `leader_ff`), `report` is a report and a person's decision with no run-
/// external effect. Anything but the exact declared `report` reads as `pr`,
/// the stricter contract (V01 refuses other values at load).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Disposition {
    Pr,
    Report,
}

/// The values `done.disposition` may take (V01).
pub const DISPOSITIONS: &[&str] = &["pr", "report"];

// --- the model ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Run,
    Task,
}

/// A collector's round cap: a pinned policy key or a constant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rounds {
    Policy(String),
    Fixed(u64),
}

/// The policy keys a `rounds_max` may name.
pub const ROUND_KEYS: &[&str] = &["policy.max_plan_revs", "policy.review_rounds_max"];

impl Rounds {
    fn to_value(&self) -> Value {
        match self {
            Rounds::Policy(key) => json!(key),
            Rounds::Fixed(n) => json!(n),
        }
    }

    /// The cap under `limits` (`None`: an unknown policy key).
    pub fn resolve(&self, limits: &Limits) -> Option<u64> {
        match self {
            Rounds::Fixed(n) => Some(*n),
            Rounds::Policy(key) => match key.as_str() {
                "policy.max_plan_revs" => Some(u64::from(limits.max_plan_revs)),
                "policy.review_rounds_max" => Some(u64::from(limits.review_rounds_max)),
                _ => None,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub name: String,
    pub kind: Kind,
    pub phase: Option<String>,
    pub scope: Scope,
    pub collector: bool,
    pub rounds_max: Option<Rounds>,
    /// Kind parameters (`max_tasks`, `workspace`, `prompt_ref`,
    /// `min_approvals`, `disposition`), as declared.
    pub params: Map<String, Value>,
    /// A `requires` key on the node (only `done` refuses it, V10).
    pub requires: Option<Value>,
}

impl Node {
    pub fn param_u64(&self, key: &str) -> Option<u64> {
        self.params.get(key).and_then(Value::as_u64)
    }

    pub fn param_str(&self, key: &str) -> Option<&str> {
        self.params.get(key).and_then(Value::as_str)
    }

    /// The disposition of a `done` node (`pr` unless it declares `report`).
    pub fn disposition(&self) -> Disposition {
        if self.kind == Kind::Done && self.param_str("disposition") == Some("report") {
            Disposition::Report
        } else {
            Disposition::Pr
        }
    }

    /// The fact types this node requires on every path from the entry (V08):
    /// the kind's, except `done`, whose premise is fixed by its disposition.
    pub fn requires(&self) -> &'static [&'static str] {
        match (self.kind, self.disposition()) {
            (Kind::Done, Disposition::Report) => DONE_REPORT_REQUIRES,
            (kind, _) => kind.requires(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edge {
    pub from: String,
    pub key: String,
    pub to: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Graph {
    pub id: String,
    pub version: u64,
    pub kind: String,
    pub entry: String,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

/// The derived class of an edge (§10.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    Forward,
    Rework,
    Retry,
    Event,
    Revision,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpandedEdge {
    pub from: String,
    pub key: String,
    pub to: String,
    pub class: Class,
    /// The collector a `rework` edge enters.
    pub collector: Option<String>,
    /// Loader-generated (`revision` pseudo-edges).
    pub generated: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Expanded {
    pub graph: Graph,
    pub edges: Vec<ExpandedEdge>,
}

// --- findings ----------------------------------------------------------------------------

/// One validator finding (§10.5 error format).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub code: String,
    pub path: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cycle: Option<Vec<String>>,
    pub related: Vec<String>,
}

fn finding(code: &str, path: &str, message: String, related: &[&str]) -> Finding {
    Finding {
        code: code.to_owned(),
        path: path.to_owned(),
        message,
        cycle: None,
        related: related.iter().map(|r| (*r).to_owned()).collect(),
    }
}

// --- the loader: value → graph ----------------------------------------------------------------

const TOP_KEYS: &[&str] = &[
    "id",
    "version",
    "kind",
    "description",
    "entry",
    "exits",
    "scope",
    "params",
    "nodes",
    "edges",
    "routes",
    "policy",
    "requires_profile",
];

const NODE_KEYS: &[&str] = &[
    "kind",
    "scope",
    "phase",
    "collector",
    "rounds_max",
    "requires",
    "max_tasks",
    "workspace",
    "prompt_ref",
    "skills",
    "min_approvals",
    "disposition",
    "display",
    "authorized_by_allowed",
    "ci",
];

/// The parameters each kind accepts besides the common keys.
fn kind_params(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Plan => &["max_tasks"],
        Kind::AgentStep => &["workspace", "prompt_ref", "skills"],
        Kind::Review => &["min_approvals", "skills"],
        Kind::Done => &["disposition"],
        // The stage-5 approval's parameters (§10.5 V11), enabled for the
        // kit graph `figure-out@1` (proposal figure-out-graph §3·§5).
        Kind::Approval => &["display", "authorized_by_allowed", "ci"],
        _ => &[],
    }
}

fn str_at<'a>(
    map: &'a Map<String, Value>,
    key: &str,
    path: &str,
    out: &mut Vec<Finding>,
) -> Option<&'a str> {
    match map.get(key) {
        Some(Value::String(s)) if !s.is_empty() => Some(s),
        Some(_) => {
            out.push(finding(
                "V01",
                &join(path, key),
                format!("{key} must be a non-empty string"),
                &["#300"],
            ));
            None
        }
        None => {
            out.push(finding(
                "V01",
                &join(path, key),
                format!("missing key {key}"),
                &["#300"],
            ));
            None
        }
    }
}

fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

/// Build a graph from its declaration value (the strict YAML loader's JSON).
/// Unknown keys and malformed values are findings (V01), never defaults.
pub fn from_value(value: &Value) -> Result<Graph, Vec<Finding>> {
    let mut out = Vec::new();
    let Some(top) = value.as_object() else {
        return Err(vec![finding(
            "V01",
            "",
            "a composition is a mapping".into(),
            &["#300"],
        )]);
    };
    for key in top.keys() {
        if !TOP_KEYS.contains(&key.as_str()) {
            out.push(finding(
                "V01",
                key,
                format!("unknown key {key:?}"),
                &["#300", "#324"],
            ));
        }
    }
    let id = str_at(top, "id", "", &mut out)
        .unwrap_or_default()
        .to_owned();
    let version = match top.get("version") {
        Some(Value::Number(n)) if n.as_u64().is_some_and(|v| v >= 1) => n.as_u64().unwrap_or(0),
        _ => {
            out.push(finding(
                "V01",
                "version",
                "version must be an integer ≥ 1".into(),
                &["#300"],
            ));
            0
        }
    };
    let kind = str_at(top, "kind", "", &mut out)
        .unwrap_or_default()
        .to_owned();
    if !kind.is_empty() && kind != "graph" && kind != "subgraph" {
        out.push(finding(
            "V01",
            "kind",
            format!("kind must be graph or subgraph, not {kind:?}"),
            &["#300"],
        ));
    }
    let entry = str_at(top, "entry", "", &mut out)
        .unwrap_or_default()
        .to_owned();
    let mut nodes = Vec::new();
    match top.get("nodes") {
        Some(Value::Object(map)) => {
            for (name, body) in map {
                let path = format!("nodes.{name}");
                if !is_node_name(name) {
                    out.push(finding(
                        "V01",
                        &path,
                        format!("node name {name:?} is not [a-z0-9_]+"),
                        &[],
                    ));
                }
                let Some(body) = body.as_object() else {
                    out.push(finding(
                        "V01",
                        &path,
                        "a node is a mapping".into(),
                        &["#300"],
                    ));
                    continue;
                };
                if let Some(node) = node_of(name, body, &path, &mut out) {
                    nodes.push(node);
                }
            }
        }
        _ => out.push(finding(
            "V01",
            "nodes",
            "nodes must be a mapping".into(),
            &["#300"],
        )),
    }
    let mut edges = Vec::new();
    match (top.get("routes"), top.get("edges")) {
        (Some(_), Some(_)) => out.push(finding(
            "V01",
            "routes",
            "declare routes or edges, not both".into(),
            &[],
        )),
        (Some(Value::Object(routes)), None) => {
            for (from, keys) in routes {
                let Some(keys) = keys.as_object() else {
                    out.push(finding(
                        "V01",
                        &format!("routes.{from}"),
                        "routes of a node are a mapping".into(),
                        &[],
                    ));
                    continue;
                };
                for (key, to) in keys {
                    match to.as_str() {
                        Some(to) => edges.push(Edge {
                            from: from.clone(),
                            key: key.clone(),
                            to: to.to_owned(),
                        }),
                        None => out.push(finding(
                            "V01",
                            &format!("routes.{from}.{key}"),
                            "a route target is a node name".into(),
                            &[],
                        )),
                    }
                }
            }
        }
        (None, Some(Value::Array(list))) => {
            for (i, item) in list.iter().enumerate() {
                let path = format!("edges[{i}]");
                let Some(map) = item.as_object() else {
                    out.push(finding(
                        "V01",
                        &path,
                        "an edge is {from, key, to}".into(),
                        &[],
                    ));
                    continue;
                };
                for key in map.keys() {
                    if !["from", "key", "to"].contains(&key.as_str()) {
                        out.push(finding(
                            "V01",
                            &join(&path, key),
                            format!("unknown key {key:?}"),
                            &["#300"],
                        ));
                    }
                }
                let (Some(from), Some(key), Some(to)) = (
                    str_at(map, "from", &path, &mut out),
                    str_at(map, "key", &path, &mut out),
                    str_at(map, "to", &path, &mut out),
                ) else {
                    continue;
                };
                edges.push(Edge {
                    from: from.to_owned(),
                    key: key.to_owned(),
                    to: to.to_owned(),
                });
            }
        }
        (None, None) => out.push(finding(
            "V01",
            "routes",
            "a graph declares routes (or edges)".into(),
            &[],
        )),
        _ => out.push(finding(
            "V01",
            "routes",
            "routes must be a mapping, edges a list".into(),
            &[],
        )),
    }
    if out.is_empty() {
        Ok(Graph {
            id,
            version,
            kind,
            entry,
            nodes,
            edges,
        })
    } else {
        Err(out)
    }
}

fn is_node_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn node_of(
    name: &str,
    body: &Map<String, Value>,
    path: &str,
    out: &mut Vec<Finding>,
) -> Option<Node> {
    let before = out.len();
    for key in body.keys() {
        if !NODE_KEYS.contains(&key.as_str()) {
            out.push(finding(
                "V01",
                &join(path, key),
                format!("unknown key {key:?}"),
                &["#300", "#324"],
            ));
        }
    }
    let kind = match body
        .get("kind")
        .and_then(Value::as_str)
        .map(|k| (k, Kind::parse(k)))
    {
        Some((_, Some(kind))) => kind,
        Some((k, None)) => {
            out.push(finding(
                "V02",
                &join(path, "kind"),
                format!("kind {k:?} is not a core kind"),
                &[],
            ));
            return None;
        }
        None => {
            out.push(finding(
                "V01",
                &join(path, "kind"),
                "missing key kind".into(),
                &["#300"],
            ));
            return None;
        }
    };
    let scope = match body.get("scope").map(|v| v.as_str()) {
        None | Some(Some("run")) => Scope::Run,
        Some(Some("task")) => Scope::Task,
        _ => {
            out.push(finding(
                "V01",
                &join(path, "scope"),
                "scope is run or task".into(),
                &[],
            ));
            Scope::Run
        }
    };
    let phase = match body.get("phase") {
        None => None,
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(_) => {
            out.push(finding(
                "V01",
                &join(path, "phase"),
                "phase is a non-empty string".into(),
                &[],
            ));
            None
        }
    };
    let collector = match body.get("collector") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            out.push(finding(
                "V01",
                &join(path, "collector"),
                "collector is a boolean".into(),
                &[],
            ));
            false
        }
    };
    let rounds_max = match body.get("rounds_max") {
        None => None,
        Some(Value::String(s)) => Some(Rounds::Policy(s.clone())),
        Some(Value::Number(n)) if n.as_u64().is_some() => {
            Some(Rounds::Fixed(n.as_u64().unwrap_or(0)))
        }
        Some(_) => {
            out.push(finding(
                "V14",
                &join(path, "rounds_max"),
                "rounds_max is a policy key or an integer".into(),
                &[],
            ));
            None
        }
    };
    let mut params = Map::new();
    for key in [
        "max_tasks",
        "workspace",
        "prompt_ref",
        "skills",
        "min_approvals",
        "disposition",
        "display",
        "authorized_by_allowed",
        "ci",
    ] {
        if let Some(value) = body.get(key) {
            if !kind_params(kind).contains(&key) {
                out.push(finding(
                    "V01",
                    &join(path, key),
                    format!("{} does not take {key}", kind.name()),
                    &["#300"],
                ));
                continue;
            }
            // `done.disposition` is the closed enum `pr | report` (proposal
            // figure-out-graph §3.3): an unknown value is never a default.
            if key == "disposition" && !value.as_str().is_some_and(|d| DISPOSITIONS.contains(&d)) {
                out.push(finding(
                    "V01",
                    &join(path, key),
                    format!("disposition is one of {}", DISPOSITIONS.join(", ")),
                    &["#300"],
                ));
                continue;
            }
            params.insert(key.to_owned(), value.clone());
        }
    }
    if out.len() > before {
        return None;
    }
    Some(Node {
        name: name.to_owned(),
        kind,
        phase,
        scope,
        collector,
        rounds_max,
        params,
        requires: body.get("requires").cloned(),
    })
}

// --- expansion -----------------------------------------------------------------------------

impl Graph {
    pub fn node(&self, name: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.name == name)
    }

    fn class_of(&self, edge: &Edge) -> (Class, Option<String>) {
        let Some(from) = self.node(&edge.from) else {
            return (Class::Forward, None);
        };
        let key = edge.key.as_str();
        if from.kind.retry().contains(&key) {
            return (Class::Retry, None);
        }
        if from.kind.event().contains(&key) {
            return (Class::Event, None);
        }
        if from.kind.rework().contains(&key) && self.node(&edge.to).is_some_and(|t| t.collector) {
            return (Class::Rework, Some(edge.to.clone()));
        }
        (Class::Forward, None)
    }
}

/// The loader's static expansion: declared edges with their derived class,
/// then the `revision` pseudo-edges (§10.2) in node order.
pub fn expand(graph: &Graph) -> Expanded {
    // The declaration's mapping order carries no meaning (YAML mappings are
    // unordered): nodes by name, edges by `(from, key, to)`.
    let mut graph = graph.clone();
    graph.nodes.sort_by(|a, b| a.name.cmp(&b.name));
    graph
        .edges
        .sort_by(|a, b| (&a.from, &a.key, &a.to).cmp(&(&b.from, &b.key, &b.to)));
    let graph = &graph;
    let mut edges: Vec<ExpandedEdge> = graph
        .edges
        .iter()
        .map(|e| {
            let (class, collector) = graph.class_of(e);
            ExpandedEdge {
                from: e.from.clone(),
                key: e.key.clone(),
                to: e.to.clone(),
                class,
                collector,
                generated: false,
            }
        })
        .collect();
    let spec = graph
        .nodes
        .iter()
        .find(|n| n.kind == Kind::Spec && n.scope == Scope::Run);
    let plan = graph
        .nodes
        .iter()
        .find(|n| n.kind == Kind::Plan && n.scope == Scope::Run);
    for node in graph.nodes.iter().filter(|n| n.scope == Scope::Run) {
        if let Some(spec) = spec
            && node.name != spec.name
        {
            edges.push(pseudo(&node.name, STALE_SPEC, &spec.name));
        }
        if let Some(plan) = plan
            && node.kind != Kind::Spec
            && node.name != plan.name
        {
            edges.push(pseudo(&node.name, STALE_PLAN, &plan.name));
        }
    }
    Expanded {
        graph: graph.clone(),
        edges,
    }
}

fn pseudo(from: &str, key: &str, to: &str) -> ExpandedEdge {
    ExpandedEdge {
        from: from.to_owned(),
        key: key.to_owned(),
        to: to.to_owned(),
        class: Class::Revision,
        collector: None,
        generated: true,
    }
}

impl Expanded {
    /// The canonical form `digest_expanded` hashes.
    pub fn to_value(&self) -> Value {
        let g = &self.graph;
        json!({
            "id": g.id,
            "version": g.version,
            "kind": g.kind,
            "entry": g.entry,
            "loader_format": LOADER_FORMAT,
            "nodes": g.nodes.iter().map(|n| json!({
                "name": n.name,
                "kind": n.kind.name(),
                "phase": n.phase,
                "scope": n.scope,
                "collector": n.collector,
                "rounds_max": n.rounds_max.as_ref().map(Rounds::to_value),
                "params": Value::Object(n.params.clone()),
            })).collect::<Vec<_>>(),
            "edges": self.edges.iter().map(|e| json!({
                "from": e.from, "key": e.key, "to": e.to, "class": e.class,
                "collector": e.collector, "generated": e.generated,
            })).collect::<Vec<_>>(),
        })
    }

    pub fn digest(&self) -> String {
        sha256_hex(&canonical(&self.to_value()))
    }

    /// The edge `(from, key)` (V04 keeps it unique).
    pub fn edge(&self, from: &str, key: &str) -> Option<&ExpandedEdge> {
        self.edges.iter().find(|e| e.from == from && e.key == key)
    }

    pub fn node(&self, name: &str) -> Option<&Node> {
        self.graph.node(name)
    }

    /// The structural fuel bound (§10.2): `Σ_node (1 + Σ_collector
    /// rounds_max) × (agent_step ? 1+max_attempts : 1)` (task nodes `×
    /// max_tasks`) `+ (max_revisions + max_revision_acks) × Σ_run-scope
    /// (agent_step ? 1+max_attempts : 1)`.
    pub fn fuel_bound(&self, limits: &Limits) -> u64 {
        let rounds: u64 = self
            .graph
            .nodes
            .iter()
            .filter(|n| n.collector)
            .filter_map(|n| n.rounds_max.as_ref()?.resolve(limits))
            .sum();
        let weight = |n: &Node| {
            if n.kind == Kind::AgentStep {
                1 + u64::from(limits.max_attempts)
            } else {
                1
            }
        };
        let max_tasks = self
            .graph
            .nodes
            .iter()
            .find(|n| n.kind == Kind::Plan)
            .and_then(|n| n.param_u64("max_tasks"))
            .unwrap_or(1);
        let structural: u64 = self
            .graph
            .nodes
            .iter()
            .map(|n| {
                let w = weight(n);
                if n.scope == Scope::Task {
                    w * max_tasks
                } else {
                    w
                }
            })
            .sum::<u64>()
            * (1 + rounds);
        let revisions = u64::from(limits.max_revisions) + u64::from(limits.max_revision_acks);
        let run_scope: u64 = self
            .graph
            .nodes
            .iter()
            .filter(|n| n.scope == Scope::Run)
            .map(weight)
            .sum();
        structural + revisions * run_scope
    }
}

// --- the validator -------------------------------------------------------------------------------

type Adj = BTreeMap<String, Vec<String>>;

fn adjacency<'a>(g: &Graph, edges: impl Iterator<Item = &'a ExpandedEdge>) -> Adj {
    let mut adj: Adj = g
        .nodes
        .iter()
        .map(|n| (n.name.clone(), Vec::new()))
        .collect();
    for e in edges {
        if e.to != BLOCKED
            && g.node(&e.to).is_some()
            && let Some(list) = adj.get_mut(&e.from)
            && !list.contains(&e.to)
        {
            list.push(e.to.clone());
        }
    }
    adj
}

fn reachable(adj: &Adj, start: &str) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut stack = vec![start.to_owned()];
    while let Some(n) = stack.pop() {
        if !seen.insert(n.clone()) {
            continue;
        }
        for m in adj.get(&n).into_iter().flatten() {
            stack.push(m.clone());
        }
    }
    seen
}

/// `dom[n]` = the nodes on every path from `entry` to `n` (n included).
fn dominators(adj: &Adj, entry: &str) -> BTreeMap<String, BTreeSet<String>> {
    let all: BTreeSet<String> = reachable(adj, entry);
    let mut preds: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (from, tos) in adj {
        if !all.contains(from) {
            continue;
        }
        for to in tos {
            preds.entry(to.as_str()).or_default().push(from.as_str());
        }
    }
    let mut dom: BTreeMap<String, BTreeSet<String>> = all
        .iter()
        .map(|n| {
            let set = if n == entry {
                BTreeSet::from([n.clone()])
            } else {
                all.clone()
            };
            (n.clone(), set)
        })
        .collect();
    loop {
        let mut changed = false;
        for n in &all {
            if n == entry {
                continue;
            }
            let mut acc: Option<BTreeSet<String>> = None;
            for p in preds.get(n.as_str()).into_iter().flatten() {
                let pd = &dom[*p];
                acc = Some(match acc {
                    None => pd.clone(),
                    Some(a) => a.intersection(pd).cloned().collect(),
                });
            }
            let mut next = acc.unwrap_or_default();
            next.insert(n.clone());
            if next != dom[n] {
                dom.insert(n.clone(), next);
                changed = true;
            }
        }
        if !changed {
            return dom;
        }
    }
}

/// Strongly connected components with a cycle (Tarjan, deterministic order).
fn cycles(adj: &Adj) -> Vec<Vec<String>> {
    struct T<'a> {
        adj: &'a Adj,
        index: BTreeMap<String, usize>,
        low: BTreeMap<String, usize>,
        on: BTreeSet<String>,
        stack: Vec<String>,
        next: usize,
        out: Vec<Vec<String>>,
    }
    fn visit(t: &mut T<'_>, v: &str) {
        t.index.insert(v.to_owned(), t.next);
        t.low.insert(v.to_owned(), t.next);
        t.next += 1;
        t.stack.push(v.to_owned());
        t.on.insert(v.to_owned());
        let succ = t.adj.get(v).cloned().unwrap_or_default();
        for w in &succ {
            if !t.index.contains_key(w) {
                visit(t, w);
                let lw = t.low[w];
                let lv = t.low[v];
                t.low.insert(v.to_owned(), lv.min(lw));
            } else if t.on.contains(w) {
                let iw = t.index[w];
                let lv = t.low[v];
                t.low.insert(v.to_owned(), lv.min(iw));
            }
        }
        if t.low[v] == t.index[v] {
            let mut comp = Vec::new();
            while let Some(w) = t.stack.pop() {
                t.on.remove(&w);
                let done = w == v;
                comp.push(w);
                if done {
                    break;
                }
            }
            let self_loop = comp.len() == 1 && succ.iter().any(|s| s == v);
            if comp.len() > 1 || self_loop {
                comp.reverse();
                t.out.push(comp);
            }
        }
    }
    let mut t = T {
        adj,
        index: BTreeMap::new(),
        low: BTreeMap::new(),
        on: BTreeSet::new(),
        stack: Vec::new(),
        next: 0,
        out: Vec::new(),
    };
    let names: Vec<String> = adj.keys().cloned().collect();
    for n in &names {
        if !t.index.contains_key(n) {
            visit(&mut t, n);
        }
    }
    t.out
}

/// The static validator for stage 1 (§10.5 V03–V12·V14·V20·V21 and V10r of
/// proposal figure-out-graph §3.3; V01·V02
/// are the loader's). `limits` checks V14's fuel bound against the pinned
/// policy when given.
pub fn validate(exp: &Expanded, limits: Option<&Limits>) -> Vec<Finding> {
    let g = &exp.graph;
    let mut out = Vec::new();
    let names: BTreeSet<&str> = g.nodes.iter().map(|n| n.name.as_str()).collect();

    // V06: entry, exactly one done, no exit from done.
    if g.node(&g.entry).is_none() {
        out.push(finding(
            "V06",
            "entry",
            format!("entry {:?} is not a node", g.entry),
            &[],
        ));
    }
    let dones: Vec<&Node> = g.nodes.iter().filter(|n| n.kind == Kind::Done).collect();
    if g.kind == "graph" && dones.len() != 1 {
        out.push(finding(
            "V06",
            "nodes",
            format!("a graph has exactly one done node, found {}", dones.len()),
            &[],
        ));
    }
    for e in &g.edges {
        if g.node(&e.from).is_some_and(|n| n.kind == Kind::Done) {
            out.push(finding(
                "V06",
                &format!("routes.{}", e.from),
                "done has no exit".into(),
                &[],
            ));
        }
    }

    // V12 (stage 1): kinds and scopes beyond stage 1 are capability errors.
    // `findings` and `approval` run only in the kit graph `figure-out@1`,
    // exactly as built in (proposal figure-out-graph §5): any other graph,
    // a copy that differs in one byte included, is refused them.
    let kit_figure_out = is_figure_out(exp);
    for n in &g.nodes {
        let exempt = n.kind.figure_out_only() && kit_figure_out;
        if n.kind.stage() > 1 && !exempt {
            let message = if n.kind == Kind::Findings {
                "kind findings runs only in the kit graph figure-out@1 at stage 1".to_owned()
            } else {
                format!(
                    "kind {} needs stage {} (this kit runs stage 1)",
                    n.kind.name(),
                    n.kind.stage()
                )
            };
            out.push(finding("V12", &format!("nodes.{}", n.name), message, &[]));
        }
        if n.scope == Scope::Task {
            out.push(finding(
                "V12",
                &format!("nodes.{}.scope", n.name),
                "task scope exists only inside fan_out.each".into(),
                &[],
            ));
        }
        if n.kind == Kind::AgentStep && n.param_str("workspace").is_some_and(|w| w != "integration")
        {
            out.push(finding(
                "V12",
                &format!("nodes.{}.workspace", n.name),
                "stage 1 agent_step runs in the integration workspace".into(),
                &[],
            ));
        }
    }

    // V03: declared keys are emits of their kind; stale keys are never declared.
    let mut seen: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for e in &g.edges {
        let path = format!("routes.{}.{}", e.from, e.key);
        let Some(from) = g.node(&e.from) else {
            out.push(finding(
                "V03",
                &path,
                format!("edge from unknown node {:?}", e.from),
                &["#287"],
            ));
            continue;
        };
        if e.key == STALE_SPEC || e.key == STALE_PLAN {
            out.push(finding(
                "V03",
                &path,
                format!("{} edges are generated by the loader, not declared", e.key),
                &["#287"],
            ));
            continue;
        }
        if !from.kind.emits().contains(&e.key.as_str()) {
            out.push(finding(
                "V03",
                &path,
                format!(
                    "{} cannot emit {:?} (emits {})",
                    from.kind.name(),
                    e.key,
                    from.kind.emits().join(", ")
                ),
                &["#287"],
            ));
        }
        if e.to != BLOCKED && !names.contains(e.to.as_str()) {
            out.push(finding(
                "V05",
                &path,
                format!("target {:?} is not a node", e.to),
                &["#287"],
            ));
        }
        *seen.entry((e.from.as_str(), e.key.as_str())).or_insert(0) += 1;
    }

    // V04: every emit key (and every generated stale key) has exactly one edge.
    for n in &g.nodes {
        for key in n.kind.emits() {
            let count = seen.get(&(n.name.as_str(), key)).copied().unwrap_or(0);
            if count != 1 {
                out.push(finding(
                    "V04",
                    &format!("routes.{}.{key}", n.name),
                    if count == 0 {
                        format!("{}.{key} has no edge", n.name)
                    } else {
                        format!("{}.{key} has {count} edges", n.name)
                    },
                    &[],
                ));
            }
        }
    }
    let mut stale: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for e in exp.edges.iter().filter(|e| e.generated) {
        *stale.entry((e.from.as_str(), e.key.as_str())).or_insert(0) += 1;
    }
    for ((from, key), count) in &stale {
        if *count != 1 {
            out.push(finding(
                "V04",
                &format!("routes.{from}.{key}"),
                format!("{from}.{key} has {count} edges"),
                &[],
            ));
        }
    }

    // V05: reachability.
    let all = adjacency(g, exp.edges.iter().filter(|e| !e.generated));
    if g.node(&g.entry).is_some() {
        let from_entry = reachable(&all, &g.entry);
        for n in &g.nodes {
            if !from_entry.contains(&n.name) {
                out.push(finding(
                    "V05",
                    &format!("nodes.{}", n.name),
                    format!("{} is unreachable from the entry", n.name),
                    &["#287"],
                ));
            }
        }
    }
    if let [done] = dones.as_slice() {
        for n in &g.nodes {
            if !reachable(&all, &n.name).contains(&done.name) {
                out.push(finding(
                    "V05",
                    &format!("nodes.{}", n.name),
                    format!("{} cannot reach done", n.name),
                    &["#287"],
                ));
            }
        }
    }

    // V11 (§10.5, the parameters of a figure-out approval): a person
    // decides (`authorized_by_allowed ⊆ {human}`), a CI run blocks
    // (`ci: block`) and the display is a findings node of the graph.
    for n in g.nodes.iter().filter(|n| n.kind == Kind::Approval) {
        let path = format!("nodes.{}", n.name);
        let humans = n
            .params
            .get("authorized_by_allowed")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty() && a.iter().all(|v| v.as_str() == Some("human")));
        if !humans {
            out.push(finding(
                "V11",
                &join(&path, "authorized_by_allowed"),
                "authorized_by_allowed is a non-empty list of human".into(),
                &[],
            ));
        }
        if n.param_str("ci") != Some("block") {
            out.push(finding(
                "V11",
                &join(&path, "ci"),
                "ci is block (nobody approves for a CI run)".into(),
                &[],
            ));
        }
        let shown = n
            .param_str("display")
            .and_then(|d| g.node(d))
            .is_some_and(|d| d.kind == Kind::Findings);
        if !shown {
            out.push(finding(
                "V11",
                &join(&path, "display"),
                "display names a findings node of this graph".into(),
                &[],
            ));
        }
    }

    // V07: the residual graph (forward edges) is a DAG.
    let residual = adjacency(g, exp.edges.iter().filter(|e| e.class == Class::Forward));
    for cycle in cycles(&residual) {
        let members: BTreeSet<&str> = cycle.iter().map(String::as_str).collect();
        let offenders: Vec<String> = exp
            .edges
            .iter()
            .filter(|e| {
                e.class == Class::Forward
                    && members.contains(e.from.as_str())
                    && members.contains(e.to.as_str())
                    && g.node(&e.from)
                        .is_some_and(|n| n.kind.rework().contains(&e.key.as_str()))
            })
            .map(|e| format!("{}.{} → {} (not a collector)", e.from, e.key, e.to))
            .collect();
        let mut message = format!(
            "cycle without a rework edge into a collector: {}",
            cycle.join(" → ")
        );
        if offenders.is_empty() {
            message.push_str(" (entered by forward keys only)");
        } else {
            message.push_str(&format!(
                "; rework key edge(s) to a non-collector target: {}",
                offenders.join(", ")
            ));
        }
        let mut f = finding(
            "V07",
            &format!("nodes.{}", cycle[0]),
            message,
            &["#178", "#287", "#406", "#182"],
        );
        f.cycle = Some(cycle);
        out.push(f);
    }

    // V14: collectors carry a valid round cap; non-collectors none.
    for n in &g.nodes {
        let path = format!("nodes.{}.rounds_max", n.name);
        match (&n.rounds_max, n.collector) {
            (None, true) => out.push(finding(
                "V14",
                &path,
                format!("collector {} has no rounds_max", n.name),
                &["#178"],
            )),
            (Some(_), false) => out.push(finding(
                "V14",
                &path,
                format!("{} is not a collector", n.name),
                &["#178"],
            )),
            (Some(Rounds::Policy(key)), true) if !ROUND_KEYS.contains(&key.as_str()) => {
                out.push(finding(
                    "V14",
                    &path,
                    format!("rounds_max {key:?} is not one of {}", ROUND_KEYS.join(", ")),
                    &["#178"],
                ))
            }
            (Some(Rounds::Fixed(v)), true) if *v == 0 || *v > 10 => {
                out.push(finding(
                    "V14",
                    &path,
                    format!("rounds_max {v} is outside 1..10"),
                    &["#178"],
                ));
            }
            _ => {}
        }
    }
    if let Some(limits) = limits
        && let Some(max) = limits.max_node_invocations
        && u64::from(max) > exp.fuel_bound(limits)
    {
        out.push(finding(
            "V14",
            "policy.max_node_invocations",
            format!(
                "max_node_invocations {max} exceeds the structural bound {}",
                exp.fuel_bound(limits)
            ),
            &["#178"],
        ));
    }

    // Dominance checks (V08·V09·V10·V20·V21) need a well-formed entry.
    if g.node(&g.entry).is_none() {
        return out;
    }
    let dom = dominators(&all, &g.entry);
    let dominated_by = |n: &str, kind: Kind| -> bool {
        dom.get(n).is_some_and(|ds| {
            ds.iter().any(|d| {
                d != n
                    && g.node(d)
                        .is_some_and(|m| m.kind == kind && m.scope == Scope::Run)
            })
        })
    };

    // V08: requires are produced on every path (a dominating producer).
    for n in &g.nodes {
        for need in n.requires() {
            let ok = dom.get(&n.name).is_some_and(|ds| {
                ds.iter().any(|d| {
                    d != &n.name && g.node(d).is_some_and(|m| m.kind.produces().contains(need))
                })
            });
            if !ok {
                out.push(finding(
                    "V08",
                    &format!("nodes.{}", n.name),
                    format!(
                        "{} requires {need}, not produced on every path to it",
                        n.name
                    ),
                    &[],
                ));
            }
        }
    }

    if let [done] = dones.as_slice() {
        // V09·V10 bind the code-completion `done` (`disposition: pr`); a
        // `report` done is V10r instead (proposal figure-out-graph §3.3).
        let pr = done.disposition() == Disposition::Pr;
        // V09: a run-scope verify dominates done.
        if pr && !dominated_by(&done.name, Kind::Verify) {
            out.push(finding(
                "V09",
                &format!("nodes.{}", done.name),
                "no run-scope verify dominates done".into(),
                &[],
            ));
        }
        // V09′: nothing moves HEAD after the last run-scope verify.
        let forward = adjacency(g, exp.edges.iter().filter(|e| e.class == Class::Forward));
        for v in g
            .nodes
            .iter()
            .filter(|n| n.kind == Kind::Verify && n.scope == Scope::Run)
        {
            for m in reachable(&forward, &v.name) {
                let Some(node) = g.node(&m) else { continue };
                if !node.kind.moves_head() {
                    continue;
                }
                // done reachable from m without passing a verify again?
                let mut without: Adj = forward.clone();
                for n in g.nodes.iter().filter(|n| n.kind == Kind::Verify) {
                    without.insert(n.name.clone(), Vec::new());
                }
                if reachable(&without, &m).contains(&done.name) {
                    out.push(finding(
                        "V09′",
                        &format!("nodes.{m}"),
                        format!("{m} moves HEAD after verify {} on a path to done", v.name),
                        &[],
                    ));
                }
            }
        }
        // V10: the done premise is fixed.
        if done.requires.is_some() {
            out.push(finding(
                "V10",
                &format!("nodes.{}.requires", done.name),
                "the done premise cannot be edited".into(),
                &["#25", "#28", "#30", "#118", "#134"],
            ));
        }
        for kind in [Kind::Review, Kind::SpecCheck] {
            if pr && !dominated_by(&done.name, kind) {
                out.push(finding(
                    "V10",
                    &format!("nodes.{}", done.name),
                    format!("no run-scope {} dominates done", kind.name()),
                    &["#25", "#28", "#30", "#118", "#134"],
                ));
            }
        }
        for r in g.nodes.iter().filter(|n| n.kind == Kind::Review) {
            if r.param_u64("min_approvals").unwrap_or(2) < 2 {
                out.push(finding(
                    "V10",
                    &format!("nodes.{}.min_approvals", r.name),
                    "min_approvals < 2".into(),
                    &["#25", "#28", "#30"],
                ));
            }
        }
        // V10r (proposal figure-out-graph §3.3): a report ends in a person's
        // decision on the bound report — (a) a run-scope findings and an
        // approval dominate done, (b) nothing moves HEAD after the last
        // findings on a path to done, (c) no code-completion kind.
        if !pr {
            for kind in [Kind::Findings, Kind::Approval] {
                if !dominated_by(&done.name, kind) {
                    out.push(finding(
                        "V10r",
                        &format!("nodes.{}", done.name),
                        format!(
                            "a report done needs a run-scope {} on every path to it",
                            kind.name()
                        ),
                        &[],
                    ));
                }
            }
            let forward = adjacency(g, exp.edges.iter().filter(|e| e.class == Class::Forward));
            for f in g
                .nodes
                .iter()
                .filter(|n| n.kind == Kind::Findings && n.scope == Scope::Run)
            {
                for m in reachable(&forward, &f.name) {
                    let Some(node) = g.node(&m) else { continue };
                    if !node.kind.moves_head() {
                        continue;
                    }
                    let mut without: Adj = forward.clone();
                    for n in g.nodes.iter().filter(|n| n.kind == Kind::Findings) {
                        without.insert(n.name.clone(), Vec::new());
                    }
                    if reachable(&without, &m).contains(&done.name) {
                        out.push(finding(
                            "V10r",
                            &format!("nodes.{m}"),
                            format!("{m} moves HEAD after findings {} on a path to done", f.name),
                            &[],
                        ));
                    }
                }
            }
            for n in g.nodes.iter().filter(|n| {
                matches!(
                    n.kind,
                    Kind::Verify | Kind::Review | Kind::SpecCheck | Kind::FanOut | Kind::Integrate
                )
            }) {
                out.push(finding(
                    "V10r",
                    &format!("nodes.{}", n.name),
                    format!(
                        "a report graph carries no code-completion kind ({} is {})",
                        n.name,
                        n.kind.name()
                    ),
                    &[],
                ));
            }
        }
        // V21: revision targets.
        let specs: Vec<&Node> = g
            .nodes
            .iter()
            .filter(|n| n.kind == Kind::Spec && n.scope == Scope::Run)
            .collect();
        let plans: Vec<&Node> = g
            .nodes
            .iter()
            .filter(|n| n.kind == Kind::Plan && n.scope == Scope::Run)
            .collect();
        if specs.len() != 1 {
            out.push(finding(
                "V21",
                "nodes",
                format!(
                    "a graph has exactly one run-scope spec node, found {}",
                    specs.len()
                ),
                &[],
            ));
        }
        if plans.len() > 1 {
            out.push(finding(
                "V21",
                "nodes",
                format!(
                    "a graph has at most one run-scope plan node, found {}",
                    plans.len()
                ),
                &[],
            ));
        }
        for kind in [Kind::Spec, Kind::Plan] {
            if g.nodes.iter().any(|n| n.kind == kind) && !dominated_by(&done.name, kind) {
                out.push(finding(
                    "V21",
                    &format!("nodes.{}", done.name),
                    format!("the {} node does not dominate done", kind.name()),
                    &[],
                ));
            }
        }
    }
    out
}

// --- the built-in graphs ------------------------------------------------------------------------

fn node(name: &str, kind: Kind, phase: Option<&str>) -> Node {
    Node {
        name: name.to_owned(),
        kind,
        phase: phase.map(str::to_owned),
        scope: Scope::Run,
        collector: false,
        rounds_max: None,
        params: Map::new(),
        requires: None,
    }
}

fn with(mut n: Node, key: &str, value: Value) -> Node {
    n.params.insert(key.to_owned(), value);
    n
}

fn collector(mut n: Node, rounds: &str) -> Node {
    n.collector = true;
    n.rounds_max = Some(Rounds::Policy(rounds.to_owned()));
    n
}

fn edge(from: &str, key: &str, to: &str) -> Edge {
    Edge {
        from: from.to_owned(),
        key: key.to_owned(),
        to: to.to_owned(),
    }
}

/// `core-stage1@1` (design §10.3) as data.
pub fn core_stage1() -> Graph {
    Graph {
        id: "core-stage1".into(),
        version: 1,
        kind: "graph".into(),
        entry: "spec".into(),
        nodes: vec![
            node("spec", Kind::Spec, Some("spec_pending")),
            collector(
                with(
                    node("plan", Kind::Plan, Some("planned")),
                    "max_tasks",
                    json!(1),
                ),
                "policy.max_plan_revs",
            ),
            collector(
                with(
                    with(
                        node("work", Kind::AgentStep, Some("executing")),
                        "workspace",
                        json!("integration"),
                    ),
                    "prompt_ref",
                    json!("prompts/work.md"),
                ),
                "policy.review_rounds_max",
            ),
            node("verify", Kind::Verify, Some("verifying")),
            with(
                node("review", Kind::Review, Some("verifying")),
                "min_approvals",
                json!(2),
            ),
            node("spec_check", Kind::SpecCheck, Some("verifying")),
            with(node("done", Kind::Done, None), "disposition", json!("pr")),
        ],
        edges: vec![
            edge("spec", "baselined", "plan"),
            edge("plan", "validated", "work"),
            edge("work", "exited", "verify"),
            edge("verify", "green", "review"),
            edge("verify", "fail", "work"),
            edge("verify", "error", BLOCKED),
            edge("review", "approve", "spec_check"),
            edge("review", "request-changes", "work"),
            edge("spec_check", "met", "done"),
            edge("spec_check", "unmet", "plan"),
        ],
    }
}

/// `bugfix@1`: `core-stage1@1` with a controller `test_first` gate between
/// `work` and `verify` (proposal `bugfix-evidence-graph.md`).
pub fn bugfix_stage1() -> Graph {
    let mut g = core_stage1();
    g.id = "bugfix".into();
    let at = g
        .nodes
        .iter()
        .position(|n| n.name == "verify")
        .expect("verify");
    g.nodes
        .insert(at, node("test_first", Kind::TestFirst, Some("verifying")));
    g.edges = vec![
        edge("spec", "baselined", "plan"),
        edge("plan", "validated", "work"),
        edge("work", "exited", "test_first"),
        edge("test_first", "green", "verify"),
        edge("test_first", "missing", "work"),
        edge("verify", "green", "review"),
        edge("verify", "fail", "work"),
        edge("verify", "error", BLOCKED),
        edge("review", "approve", "spec_check"),
        edge("review", "request-changes", "work"),
        edge("spec_check", "met", "done"),
        edge("spec_check", "unmet", "plan"),
    ];
    g
}

/// `refactor@1`: `core-stage1@1` with a controller `contract` gate between
/// `work` and `verify` (proposal `refactor-contract-graph.md`): the existing
/// test set green at the base and at HEAD, the test closure unchanged.
pub fn refactor_stage1() -> Graph {
    let mut g = core_stage1();
    g.id = "refactor".into();
    let at = g
        .nodes
        .iter()
        .position(|n| n.name == "verify")
        .expect("verify");
    g.nodes
        .insert(at, node("contract", Kind::Contract, Some("verifying")));
    g.edges = vec![
        edge("spec", "baselined", "plan"),
        edge("plan", "validated", "work"),
        edge("work", "exited", "contract"),
        edge("contract", "held", "verify"),
        edge("contract", "broken", "work"),
        edge("contract", "base_red", BLOCKED),
        edge("verify", "green", "review"),
        edge("verify", "fail", "work"),
        edge("verify", "error", BLOCKED),
        edge("review", "approve", "spec_check"),
        edge("review", "request-changes", "work"),
        edge("spec_check", "met", "done"),
        edge("spec_check", "unmet", "plan"),
    ];
    g
}

/// `figure-out@1` (proposal `figure-out-graph.md` §3, candidate): an
/// investigation that ends in a report and a person's decision, never in a
/// code change — `spec → explore → findings → decide(approval) →
/// done(report)`. No plan node (V21), no verify or review (V10r).
pub fn figure_out_stage1() -> Graph {
    Graph {
        id: "figure-out".into(),
        version: 1,
        kind: "graph".into(),
        entry: "spec".into(),
        nodes: vec![
            node("spec", Kind::Spec, Some("spec_pending")),
            collector(
                with(
                    with(
                        node("explore", Kind::AgentStep, Some("executing")),
                        "workspace",
                        json!("integration"),
                    ),
                    "prompt_ref",
                    json!("prompts/explore.md"),
                ),
                "policy.review_rounds_max",
            ),
            node("findings", Kind::Findings, Some("verifying")),
            with(
                with(
                    with(
                        node("decide", Kind::Approval, Some("deciding")),
                        "display",
                        json!("findings"),
                    ),
                    "authorized_by_allowed",
                    json!(["human"]),
                ),
                "ci",
                json!("block"),
            ),
            with(
                node("done", Kind::Done, None),
                "disposition",
                json!("report"),
            ),
        ],
        edges: vec![
            edge("spec", "baselined", "explore"),
            edge("explore", "exited", "findings"),
            edge("findings", "bound", "decide"),
            edge("findings", "unbound", "explore"),
            edge("decide", "approve", "done"),
            edge("decide", "reject", "explore"),
            edge("decide", "skipped", BLOCKED),
        ],
    }
}

/// Whether `exp` is exactly the expansion of the built-in `figure-out@1`
/// (the only graph a stage-1 kit runs `findings` and `approval` in, V12).
pub fn is_figure_out(exp: &Expanded) -> bool {
    exp.graph.id == "figure-out" && exp.graph.version == 1 && *exp == expand(&figure_out_stage1())
}

/// The built-in graph `id@version`, if this kit ships it (V19: the only
/// graphs a stage-1 bundle loads).
pub fn builtin(id: &str, version: u64) -> Option<Graph> {
    match (id, version) {
        ("core-stage1", 1) => Some(core_stage1()),
        ("bugfix", 1) => Some(bugfix_stage1()),
        ("refactor", 1) => Some(refactor_stage1()),
        ("figure-out", 1) => Some(figure_out_stage1()),
        _ => None,
    }
}

/// The node order of the expansion (topological over forward edges, ties
/// by declaration order) — the interpreter's visit order (§6).
pub fn order(exp: &Expanded) -> Vec<String> {
    let g = &exp.graph;
    let forward = adjacency(g, exp.edges.iter().filter(|e| e.class == Class::Forward));
    let mut indegree: BTreeMap<&str, usize> =
        g.nodes.iter().map(|n| (n.name.as_str(), 0)).collect();
    for tos in forward.values() {
        for t in tos {
            if let Some(d) = indegree.get_mut(t.as_str()) {
                *d += 1;
            }
        }
    }
    let mut out = Vec::new();
    let mut done: BTreeSet<&str> = BTreeSet::new();
    while out.len() < g.nodes.len() {
        let next = g
            .nodes
            .iter()
            .find(|n| !done.contains(n.name.as_str()) && indegree[n.name.as_str()] == 0)
            .or_else(|| g.nodes.iter().find(|n| !done.contains(n.name.as_str())));
        let Some(n) = next else { break };
        done.insert(n.name.as_str());
        out.push(n.name.clone());
        for t in forward.get(&n.name).into_iter().flatten() {
            if let Some(d) = indegree.get_mut(t.as_str()) {
                *d = d.saturating_sub(1);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits() -> Limits {
        serde_json::from_value(json!({
            "max_attempts": 3, "max_plan_revs": 2, "review_rounds_max": 3, "max_plan_submissions": 5,
            "max_revisions": 3, "max_revision_acks": 2, "max_node_invocations": null,
            "provider_retry": {"max": 3, "backoff_s": [30, 120, 600]}, "verify": {"rerun_on_fail": 1},
            "changed_paths_max": 4096}))
        .unwrap()
    }

    #[test]
    fn the_builtin_stage1_graph_passes_its_own_validator() {
        let exp = expand(&core_stage1());
        assert_eq!(validate(&exp, Some(&limits())), Vec::new());
        // 10 declared edges: rework 3 (verify.fail → work, review.request-changes
        // → work, spec_check.unmet → plan) + forward 7 (verify.error → @blocked
        // is a rework key outside a collector, §10.2); 11 revision edges.
        assert_eq!(exp.edges.iter().filter(|e| !e.generated).count(), 10);
        assert_eq!(
            exp.edges
                .iter()
                .filter(|e| e.class == Class::Rework)
                .count(),
            3
        );
        assert_eq!(exp.edges.iter().filter(|e| e.generated).count(), 11);
        // fuel_bound = 60 + (3+2) × (6+4) = 110 (§10.3).
        assert_eq!(exp.fuel_bound(&limits()), 110);
        assert_eq!(
            order(&exp),
            [
                "spec",
                "plan",
                "work",
                "verify",
                "review",
                "spec_check",
                "done"
            ]
        );
    }

    #[test]
    fn the_builtin_refactor_graph_passes_its_own_validator() {
        let exp = expand(&refactor_stage1());
        assert_eq!(validate(&exp, Some(&limits())), Vec::new());
        assert_eq!(
            order(&exp),
            [
                "spec",
                "plan",
                "work",
                "contract",
                "verify",
                "review",
                "spec_check",
                "done"
            ]
        );
        // `contract.broken` is a rework edge back to the work collector.
        assert!(exp.edges.iter().any(|e| e.from == "contract"
            && e.key == "broken"
            && e.to == "work"
            && e.class == Class::Rework));
        assert_eq!(builtin("refactor", 1), Some(refactor_stage1()));
        assert_ne!(
            expand(&refactor_stage1()).digest(),
            expand(&bugfix_stage1()).digest()
        );
    }

    #[test]
    fn the_builtin_figure_out_graph_passes_its_own_validator() {
        let exp = expand(&figure_out_stage1());
        assert_eq!(validate(&exp, Some(&limits())), Vec::new());
        assert!(is_figure_out(&exp));
        assert_eq!(
            order(&exp),
            ["spec", "explore", "findings", "decide", "done"]
        );
        // Both cycles enter the explore collector by a rework key.
        for (from, key) in [("findings", "unbound"), ("decide", "reject")] {
            let e = exp.edge(from, key).expect("edge");
            assert_eq!(
                (e.to.as_str(), e.class, e.collector.as_deref()),
                ("explore", Class::Rework, Some("explore"))
            );
        }
        // No plan node: only `stale(spec)` revision edges (4 run-scope nodes).
        assert_eq!(exp.edges.iter().filter(|e| e.generated).count(), 4);
        // fuel_bound = (1 + 4 + 1 + 1 + 1) × (1 + 3) + (3 + 2) × 8 = 72.
        assert_eq!(exp.fuel_bound(&limits()), 72);
        assert_eq!(builtin("figure-out", 1), Some(figure_out_stage1()));
        let done = exp.node("done").expect("done");
        assert_eq!(done.disposition(), Disposition::Report);
        assert_eq!(done.requires(), DONE_REPORT_REQUIRES);
        assert_eq!(
            exp.node("done").map(|n| n.kind.requires()),
            Some(DONE_PR_REQUIRES)
        );
    }

    fn codes(g: &Graph) -> Vec<String> {
        validate(&expand(g), None)
            .into_iter()
            .map(|f| f.code)
            .collect()
    }

    #[test]
    fn report_never_relaxes_a_pr_graph() {
        // A pr graph without verify is still V09 (M2).
        let mut g = core_stage1();
        g.nodes.retain(|n| n.name != "verify");
        g.edges.retain(|e| e.from != "verify");
        for e in g.edges.iter_mut().filter(|e| e.from == "work") {
            e.to = "review".into();
        }
        assert!(codes(&g).contains(&"V09".to_owned()), "{:?}", codes(&g));
        // The pr graph relabelled `report` is V10r on every count.
        let mut g = core_stage1();
        g.nodes[6]
            .params
            .insert("disposition".into(), json!("report"));
        let found = codes(&g);
        assert!(!found.contains(&"V09".to_owned()), "{found:?}");
        assert_eq!(
            found.iter().filter(|c| *c == "V10r").count(),
            5,
            "{found:?}"
        );
    }

    #[test]
    fn findings_and_approval_run_only_in_the_builtin_figure_out_graph() {
        let mut g = figure_out_stage1();
        g.nodes[3].phase = Some("waiting".into());
        assert_eq!(codes(&g), ["V12", "V12"]);
        // Skipping the findings node is V10r (a) (and leaves it unreachable).
        let mut g = figure_out_stage1();
        g.edges[1].to = "decide".into();
        let found = codes(&g);
        assert!(found.contains(&"V10r".to_owned()), "{found:?}");
        // A HEAD-moving node after findings on a path to done is V10r (b).
        let mut g = figure_out_stage1();
        g.nodes.push(with(
            with(
                node("polish", Kind::AgentStep, Some("executing")),
                "workspace",
                json!("integration"),
            ),
            "prompt_ref",
            json!("prompts/explore.md"),
        ));
        g.edges[4].to = "polish".into();
        g.edges.push(edge("polish", "exited", "done"));
        let found = validate(&expand(&g), None);
        assert!(
            found
                .iter()
                .any(|f| f.code == "V10r" && f.path == "nodes.polish"),
            "{found:?}"
        );
        // V11: a person decides, CI blocks, the display is a findings node.
        let mut g = figure_out_stage1();
        g.nodes[3]
            .params
            .insert("authorized_by_allowed".into(), json!(["human", "harness"]));
        g.nodes[3].params.insert("ci".into(), json!("skip"));
        g.nodes[3].params.insert("display".into(), json!("explore"));
        let found = codes(&g);
        assert_eq!(found.iter().filter(|c| *c == "V11").count(), 3, "{found:?}");
    }

    #[test]
    fn a_rework_key_into_a_non_collector_on_a_cycle_is_v07() {
        let mut g = core_stage1();
        g.nodes[2].collector = false;
        g.nodes[2].rounds_max = None;
        let found = validate(&expand(&g), None);
        let v07: Vec<&Finding> = found.iter().filter(|f| f.code == "V07").collect();
        assert!(!v07.is_empty(), "{found:?}");
        assert!(
            v07[0]
                .message
                .contains("verify.fail → work (not a collector)"),
            "{:?}",
            v07[0]
        );
    }

    #[test]
    fn missing_and_duplicate_edges_are_v04() {
        let mut g = core_stage1();
        g.edges
            .retain(|e| !(e.from == "verify" && e.key == "error"));
        g.edges.push(edge("review", "approve", "done"));
        let codes: Vec<String> = validate(&expand(&g), None)
            .into_iter()
            .map(|f| f.code + ":" + &f.path)
            .collect();
        assert!(
            codes.contains(&"V04:routes.verify.error".to_owned()),
            "{codes:?}"
        );
        assert!(
            codes.contains(&"V04:routes.review.approve".to_owned()),
            "{codes:?}"
        );
    }

    #[test]
    fn declared_stale_edges_and_foreign_keys_are_v03() {
        let mut g = core_stage1();
        g.edges.push(edge("work", STALE_SPEC, "spec"));
        g.edges.push(edge("work", "green", "verify"));
        let codes: Vec<String> = validate(&expand(&g), None)
            .into_iter()
            .map(|f| f.code)
            .collect();
        assert_eq!(codes.iter().filter(|c| *c == "V03").count(), 2, "{codes:?}");
    }

    #[test]
    fn the_done_premise_is_fixed() {
        let mut g = core_stage1();
        g.nodes[4].params.insert("min_approvals".into(), json!(1));
        g.nodes[6].requires = Some(json!([]));
        let codes: Vec<String> = validate(&expand(&g), None)
            .into_iter()
            .map(|f| f.code)
            .collect();
        assert_eq!(codes.iter().filter(|c| *c == "V10").count(), 2, "{codes:?}");
    }

    #[test]
    fn expansion_digest_is_stable_and_independent_of_mapping_order() {
        let a = expand(&core_stage1()).digest();
        assert_eq!(a, expand(&core_stage1()).digest());
        let mut g = core_stage1();
        g.edges.swap(0, 1);
        g.nodes.swap(0, 3);
        assert_eq!(a, expand(&g).digest());
        g.edges[0].to = "done".into();
        assert_ne!(a, expand(&g).digest());
    }

    /// The golden `digest_expanded` of `core-stage1@1` the black-box fixture
    /// pins (`tests/ledger_fixture.py`); a change is a treatment change.
    #[test]
    fn core_stage1_expanded_digest_is_the_golden_value() {
        assert_eq!(
            expand(&core_stage1()).digest(),
            "f4227b36f42f26f8dba6a687bfb2944d1ceefc7e5ee91a810a344104ff300642"
        );
    }
}
