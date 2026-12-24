use super::{Config, Provider, digest};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Task {
    Simple,
    Complex,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Arm {
    Pre,
    Post,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum McpStatus {
    Listed,
    Read,
    Failed,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct McpObservation {
    skill_id: String,
    skill_hash: String,
    status: McpStatus,
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn observation<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<McpObservation>, D::Error> {
    McpObservation::deserialize(d).map(Some)
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Row {
    provider: Provider,
    model: String,
    task: Task,
    arm: Arm,
    passed: bool,
    tokens: Option<u64>,
    elapsed_ms: u64,
    run_id: String,
    input_hash: String,
    grader_hash: String,
    evidence_hash: String,
    delivered: bool,
    completed: bool,
    #[serde(
        default,
        deserialize_with = "observation",
        skip_serializing_if = "Option::is_none"
    )]
    mcp: Option<McpObservation>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Batch {
    pub binding: String,
    pub rows: Vec<Row>,
    pub seal: String,
}

impl Batch {
    pub fn new(binding: String, rows: Vec<Row>) -> Self {
        let seal = digest(&(&binding, &rows));
        Self {
            binding,
            rows,
            seal,
        }
    }

    pub fn valid(&self, config: &Config, prior: &[Batch]) -> bool {
        if self.rows.is_empty()
            || self.rows.len() != config.providers.len() * 4
            || self.seal != digest(&(&self.binding, &self.rows))
        {
            return false;
        }
        let mut ids = BTreeSet::new();
        let mut proofs = BTreeSet::new();
        for row in prior.iter().flat_map(|b| &b.rows).chain(&self.rows) {
            if !ids.insert(&row.run_id) || !proofs.insert(&row.evidence_hash) {
                return false;
            }
        }
        let first = &self.rows[0];
        self.rows.iter().all(|row| {
            let task_ref = self.rows.iter().find(|item| item.task == row.task);
            config.providers.contains(&row.provider)
                && valid_key(&row.model)
                && valid_key(&row.run_id)
                && (1..=86_400_000).contains(&row.elapsed_ms)
                && row.tokens.is_none_or(|n| (1..=1_000_000_000).contains(&n))
                && [&row.evidence_hash, &row.input_hash, &row.grader_hash]
                    .into_iter()
                    .all(|hash| valid_hash(hash))
                && row.mcp.as_ref().is_none_or(|meta| {
                    row.arm == Arm::Post
                        && crate::skill_mcp::is_valid_skill_mcp_name(&meta.skill_id)
                        && valid_hash(&meta.skill_hash)
                        && self
                            .rows
                            .iter()
                            .filter(|r| r.provider == row.provider && r.arm == Arm::Post)
                            .all(|r| {
                                r.mcp.as_ref().is_some_and(|other| {
                                    other.skill_id == meta.skill_id
                                        && other.skill_hash == meta.skill_hash
                                })
                            })
                })
                && task_ref.is_some_and(|r| {
                    r.input_hash == row.input_hash && r.grader_hash == row.grader_hash
                })
                && (first.task == row.task || first.input_hash != row.input_hash)
                && self
                    .rows
                    .iter()
                    .filter(|r| r.provider == row.provider)
                    .all(|r| r.model == row.model)
                && self
                    .rows
                    .iter()
                    .filter(|r| {
                        r.provider == row.provider && r.task == row.task && r.arm == row.arm
                    })
                    .count()
                    == 1
        })
    }
}

pub(super) fn valid_key(s: &str) -> bool {
    !s.is_empty()
        && s.trim() == s
        && s.len() <= 100
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-:/ ".contains(&c))
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metrics {
    passed: usize,
    tokens: Option<u64>,
    elapsed_ms: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Summary {
    provider: Provider,
    model: String,
    decision: String,
    pairs: usize,
    rounds: usize,
    before: Option<Metrics>,
    after: Option<Metrics>,
    reduced_tasks: Vec<Task>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mcp: Option<McpObservation>,
}

struct Pair<'a> {
    without: &'a Row,
    with: &'a Row,
}

impl Pair<'_> {
    fn holdout(&self) -> bool {
        self.with.input_hash.as_bytes()[0] < b'8'
    }

    fn reliable(&self) -> bool {
        [self.with, self.without]
            .iter()
            .all(|r| r.delivered && r.completed && r.tokens.is_some())
    }

    fn regression(&self) -> bool {
        self.with.passed && !self.without.passed
    }

    fn cost_win(&self) -> bool {
        self.without.passed
            && self.without.tokens < self.with.tokens
            && self.without.elapsed_ms <= self.with.elapsed_ms
    }
}

fn totals<'a>(rows: impl Iterator<Item = &'a Row>) -> Option<Metrics> {
    let mut out = Metrics {
        passed: 0,
        tokens: Some(0),
        elapsed_ms: 0,
    };
    for row in rows {
        if !row.completed || !row.delivered {
            return None;
        }
        out.passed += usize::from(row.passed);
        out.tokens = out.tokens.zip(row.tokens).map(|(a, b)| a + b);
        out.elapsed_ms += row.elapsed_ms;
    }
    Some(out)
}

fn improves(pairs: &[&Pair<'_>], holdout: bool) -> bool {
    let slice = pairs.iter().filter(|p| p.holdout() == holdout);
    let mut independent = BTreeSet::new();
    for pair in slice {
        if !pair.cost_win() {
            return false;
        }
        independent.insert(&pair.with.input_hash);
    }
    independent.len() >= 8
}

fn climb(summary: &mut Summary, pairs: &[Pair<'_>], identified: bool) {
    if pairs.is_empty() {
        return;
    }
    summary.decision = "insufficient".into();
    if summary.mcp.is_some()
        || !identified
        || matches!(
            summary.model.to_ascii_lowercase().as_str(),
            "default" | "unknown" | "auto"
        )
        || !pairs.iter().all(Pair::reliable)
    {
        return;
    }
    if pairs.iter().any(Pair::regression) {
        summary.decision = "regression".into();
        return;
    }
    for task in [Task::Simple, Task::Complex] {
        let group: Vec<_> = pairs.iter().filter(|p| p.with.task == task).collect();
        if ![true, false].into_iter().all(|split| {
            group
                .iter()
                .filter(|p| p.holdout() == split)
                .map(|p| &p.with.input_hash)
                .collect::<BTreeSet<_>>()
                .len()
                >= 8
        }) {
            continue;
        }
        if summary.rounds >= crate::hill_climb_value::MAX_HILL_ROUNDS_CAP as usize {
            break;
        }
        summary.rounds += 1;
        if improves(&group, false) && improves(&group, true) {
            summary.reduced_tasks.push(task);
        }
    }
    if summary.rounds > 0 {
        summary.decision = if summary.reduced_tasks.is_empty() {
            "keep"
        } else {
            "recommend"
        }
        .into();
    }
}

pub(super) fn evaluate(
    providers: &[Provider],
    models: &BTreeMap<Provider, Vec<String>>,
    batches: &[Batch],
    binding: &str,
) -> Vec<Summary> {
    let mut results = Vec::new();
    for &provider in providers {
        let mut groups = BTreeMap::<_, Vec<Pair<'_>>>::new();
        for batch in batches.iter().filter(|b| b.binding == binding) {
            for without in batch
                .rows
                .iter()
                .filter(|r| r.provider == provider && r.arm == Arm::Pre)
            {
                if let Some(with) = batch.rows.iter().find(|r| {
                    r.provider == provider
                        && r.model == without.model
                        && r.task == without.task
                        && r.arm == Arm::Post
                }) {
                    groups
                        .entry((with.model.clone(), with.mcp.clone()))
                        .or_default()
                        .push(Pair { without, with });
                }
            }
        }
        for name in models.get(&provider).into_iter().flatten() {
            if !groups.keys().any(|(model, _)| model == name) {
                groups.insert((name.clone(), None), vec![]);
            }
        }
        if groups.is_empty() {
            groups.insert(("—".into(), None), vec![]);
        }
        for ((model, mcp), pairs) in groups {
            let mut summary = Summary {
                provider,
                model,
                mcp,
                decision: "unmeasured".into(),
                pairs: pairs.len(),
                rounds: 0,
                before: None,
                after: None,
                reduced_tasks: vec![],
            };
            if !pairs.is_empty() {
                summary.before = totals(pairs.iter().map(|p| p.without));
                summary.after = totals(pairs.iter().map(|p| p.with));
                let identified = models
                    .get(&provider)
                    .is_some_and(|names| names.contains(&summary.model));
                climb(&mut summary, &pairs, identified);
            }
            results.push(summary);
        }
    }
    results
}
