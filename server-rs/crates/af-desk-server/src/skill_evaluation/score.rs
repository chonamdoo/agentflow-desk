use super::{Config, Provider, digest};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Task {
    Simple,
    Complex,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Axis {
    Cli,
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

const MAX_METRIC: u64 = 1_000_000_000;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ProfileEnv {
    qa_hash: String,
    cli_hash: String,
    permissions_hash: String,
    settings_hash: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CliProfile {
    qa_hash: String,
    cli_hash: String,
    permissions_hash: String,
    settings_hash: String,
    checks_passed: bool,
    report_matched: bool,
    side_effects: u64,
    cache_read: u64,
    cache_write: u64,
    tool_calls: u64,
    redirects: u64,
}

impl CliProfile {
    fn env(&self) -> ProfileEnv {
        ProfileEnv {
            qa_hash: self.qa_hash.clone(),
            cli_hash: self.cli_hash.clone(),
            permissions_hash: self.permissions_hash.clone(),
            settings_hash: self.settings_hash.clone(),
        }
    }

    fn valid(&self) -> bool {
        [
            &self.qa_hash,
            &self.cli_hash,
            &self.permissions_hash,
            &self.settings_hash,
        ]
        .into_iter()
        .all(|hash| valid_hash(hash))
            && [
                self.side_effects,
                self.cache_read,
                self.cache_write,
                self.tool_calls,
                self.redirects,
            ]
            .into_iter()
            .all(|n| n <= MAX_METRIC)
    }
}

pub(super) fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn observation<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<McpObservation>, D::Error> {
    McpObservation::deserialize(d).map(Some)
}

fn cli_profile<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<CliProfile>, D::Error> {
    CliProfile::deserialize(d).map(Some)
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
    #[serde(
        default,
        deserialize_with = "cli_profile",
        skip_serializing_if = "Option::is_none"
    )]
    profile: Option<CliProfile>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Batch {
    pub binding: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<Axis>,
    pub rows: Vec<Row>,
    pub seal: String,
}

impl Batch {
    #[cfg(test)]
    pub fn new(binding: String, rows: Vec<Row>) -> Self {
        Self::new_for_axis(binding, None, rows)
    }

    pub fn new_for_axis(binding: String, axis: Option<Axis>, rows: Vec<Row>) -> Self {
        let seal = match axis {
            None => digest(&(&binding, &rows)),
            Some(axis) => digest(&(&binding, axis, &rows)),
        };
        Self {
            binding,
            axis,
            rows,
            seal,
        }
    }

    fn expected_seal(&self) -> String {
        match self.axis {
            None => digest(&(&self.binding, &self.rows)),
            Some(axis) => digest(&(&self.binding, axis, &self.rows)),
        }
    }

    pub fn sealed(&self) -> bool {
        self.seal == self.expected_seal()
            && self
                .rows
                .iter()
                .all(|row| row.profile.is_some() == self.axis.is_some())
    }

    pub fn is_cli(&self) -> bool {
        self.axis == Some(Axis::Cli)
    }

    pub fn valid(&self, config: &Config, prior: &[Batch], expected_qa: Option<&str>) -> bool {
        if self.rows.is_empty() || self.rows.len() != config.providers.len() * 4 || !self.sealed() {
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
            let axis_ok = match self.axis {
                None => {
                    row.profile.is_none()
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
                }
                Some(Axis::Cli) => {
                    row.mcp.is_none()
                        && row.profile.as_ref().is_some_and(|meta| {
                            meta.valid()
                                && expected_qa.is_some_and(|qa| meta.qa_hash == qa)
                                && first
                                    .profile
                                    .as_ref()
                                    .is_some_and(|other| other.qa_hash == meta.qa_hash)
                                && self.rows.iter().filter(|r| r.provider == row.provider).all(
                                    |r| {
                                        r.profile
                                            .as_ref()
                                            .is_some_and(|other| other.env() == meta.env())
                                    },
                                )
                        })
                }
            };
            config.providers.contains(&row.provider)
                && valid_key(&row.model)
                && valid_key(&row.run_id)
                && (1..=86_400_000).contains(&row.elapsed_ms)
                && row.tokens.is_none_or(|n| (1..=MAX_METRIC).contains(&n))
                && [&row.evidence_hash, &row.input_hash, &row.grader_hash]
                    .into_iter()
                    .all(|hash| valid_hash(hash))
                && axis_ok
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

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metrics {
    passed: usize,
    tokens: Option<u64>,
    elapsed_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    checks_passed: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    report_matched: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    side_effects: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cache_read: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cache_write: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tool_calls: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    redirects: Option<u64>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Summary {
    provider: Provider,
    model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    axis: Option<Axis>,
    decision: String,
    pairs: usize,
    rounds: usize,
    before: Option<Metrics>,
    after: Option<Metrics>,
    reduced_tasks: Vec<Task>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mcp: Option<McpObservation>,
}

impl Summary {
    pub(super) fn is_cli(&self) -> bool {
        self.axis == Some(Axis::Cli)
    }

    pub(super) fn is_cli_for(&self, providers: &[Provider]) -> bool {
        self.is_cli() && providers.contains(&self.provider)
    }

    pub(super) fn without_recommendation(&self) -> Self {
        let mut out = self.clone();
        if out.decision == "recommend" {
            out.decision = "insufficient".into();
        }
        out.reduced_tasks.clear();
        out
    }

    pub(super) fn projected(
        &self,
        providers: &[Provider],
        models: &BTreeMap<Provider, Vec<String>>,
        active: Bindings<'_>,
        recorded: Option<Bindings<'_>>,
    ) -> Self {
        if self.decision != "recommend" && self.reduced_tasks.is_empty() {
            return self.clone();
        }
        let still_valid = recorded.is_some_and(|recorded| {
            providers.contains(&self.provider)
                && models
                    .get(&self.provider)
                    .is_some_and(|names| names.contains(&self.model))
                && match self.axis {
                    None => self.mcp.is_none() && recorded.skill == active.skill,
                    Some(Axis::Cli) => {
                        recorded.cli == active.cli
                            && recorded.qa.is_some_and(valid_hash)
                            && recorded.qa == active.qa
                    }
                }
        });
        if still_valid {
            self.clone()
        } else {
            self.without_recommendation()
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Bindings<'a> {
    pub skill: &'a str,
    pub cli: &'a str,
    pub qa: Option<&'a str>,
}

struct Pair<'a> {
    pre: &'a Row,
    post: &'a Row,
}

struct CliModelGroup<'a> {
    env: ProfileEnv,
    pairs: Vec<Pair<'a>>,
}

fn cli_success(row: &Row) -> bool {
    row.completed
        && row.delivered
        && row.passed
        && row
            .profile
            .as_ref()
            .is_some_and(|p| p.checks_passed && p.report_matched && p.side_effects == 0)
}

impl Pair<'_> {
    fn holdout(&self) -> bool {
        self.post
            .input_hash
            .as_bytes()
            .first()
            .is_some_and(|b| *b < b'8')
    }

    fn reliable(&self) -> bool {
        [self.post, self.pre]
            .iter()
            .all(|r| r.delivered && r.completed && r.tokens.is_some())
    }

    fn regression(&self) -> bool {
        self.post.passed && !self.pre.passed
    }

    fn cost_win(&self) -> bool {
        self.pre.passed
            && self.pre.tokens < self.post.tokens
            && self.pre.elapsed_ms <= self.post.elapsed_ms
    }

    fn cli_reliable(&self) -> bool {
        self.reliable()
            && self.pre.mcp.is_none()
            && self.post.mcp.is_none()
            && match (&self.pre.profile, &self.post.profile) {
                (Some(a), Some(b)) => a.valid() && b.valid() && a.env() == b.env(),
                _ => false,
            }
    }

    fn cli_regression(&self) -> bool {
        let (Some(pre_p), Some(post_p)) = (&self.pre.profile, &self.post.profile) else {
            return true;
        };
        (self.pre.passed && !self.post.passed)
            || (pre_p.checks_passed && !post_p.checks_passed)
            || (pre_p.report_matched && !post_p.report_matched)
            || post_p.side_effects > pre_p.side_effects
    }

    fn cli_win(&self) -> bool {
        let (Some(pre_p), Some(post_p)) = (&self.pre.profile, &self.post.profile) else {
            return false;
        };
        let (Some(pre_tokens), Some(post_tokens)) = (self.pre.tokens, self.post.tokens) else {
            return false;
        };
        cli_success(self.pre)
            && cli_success(self.post)
            && !self.cli_regression()
            && post_tokens < pre_tokens
            && self.post.elapsed_ms <= self.pre.elapsed_ms
            && post_p.tool_calls <= pre_p.tool_calls
            && post_p.redirects <= pre_p.redirects
    }
}

fn totals<'a>(rows: impl Iterator<Item = &'a Row>) -> Option<Metrics> {
    let mut out = Metrics {
        passed: 0,
        tokens: Some(0),
        elapsed_ms: 0,
        checks_passed: None,
        report_matched: None,
        side_effects: None,
        cache_read: None,
        cache_write: None,
        tool_calls: None,
        redirects: None,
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

fn cli_totals<'a>(rows: impl Iterator<Item = &'a Row>) -> Option<Metrics> {
    let mut out = Metrics {
        passed: 0,
        tokens: Some(0),
        elapsed_ms: 0,
        checks_passed: Some(0),
        report_matched: Some(0),
        side_effects: Some(0),
        cache_read: Some(0),
        cache_write: Some(0),
        tool_calls: Some(0),
        redirects: Some(0),
    };
    for row in rows {
        if !row.completed || !row.delivered {
            return None;
        }
        let profile = row.profile.as_ref()?;
        out.passed += usize::from(row.passed);
        out.tokens = out.tokens.zip(row.tokens).map(|(a, b)| a + b);
        out.elapsed_ms += row.elapsed_ms;
        out.checks_passed = out
            .checks_passed
            .map(|n| n + usize::from(profile.checks_passed));
        out.report_matched = out
            .report_matched
            .map(|n| n + usize::from(profile.report_matched));
        out.side_effects = out.side_effects.map(|n| n + profile.side_effects);
        out.cache_read = out.cache_read.map(|n| n + profile.cache_read);
        out.cache_write = out.cache_write.map(|n| n + profile.cache_write);
        out.tool_calls = out.tool_calls.map(|n| n + profile.tool_calls);
        out.redirects = out.redirects.map(|n| n + profile.redirects);
    }
    Some(out)
}

fn improves(pairs: &[&Pair<'_>], holdout: bool, win: impl Fn(&Pair<'_>) -> bool) -> bool {
    let slice = pairs.iter().filter(|p| p.holdout() == holdout);
    let mut independent = BTreeSet::new();
    for pair in slice {
        if !win(pair) {
            return false;
        }
        independent.insert(&pair.post.input_hash);
    }
    independent.len() >= 8
}

fn climb(summary: &mut Summary, pairs: &[Pair<'_>], identified: bool) {
    if pairs.is_empty() {
        return;
    }
    summary.decision = "insufficient".into();
    let cli = summary.axis == Some(Axis::Cli);
    let reliable = if cli {
        pairs.iter().all(Pair::cli_reliable)
    } else {
        summary.mcp.is_none() && pairs.iter().all(Pair::reliable)
    };
    if !reliable
        || !identified
        || matches!(
            summary.model.to_ascii_lowercase().as_str(),
            "default" | "unknown" | "auto"
        )
    {
        return;
    }
    let regressed = if cli {
        pairs.iter().any(Pair::cli_regression)
    } else {
        pairs.iter().any(Pair::regression)
    };
    if regressed {
        summary.decision = "regression".into();
        return;
    }
    for task in [Task::Simple, Task::Complex] {
        let group: Vec<_> = pairs.iter().filter(|p| p.post.task == task).collect();
        if ![true, false].into_iter().all(|split| {
            group
                .iter()
                .filter(|p| p.holdout() == split)
                .map(|p| &p.post.input_hash)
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
        let win = |pair: &Pair<'_>| {
            if cli { pair.cli_win() } else { pair.cost_win() }
        };
        if improves(&group, false, win) && improves(&group, true, win) {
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
    bindings: Bindings<'_>,
) -> Vec<Summary> {
    let mut results = Vec::new();
    for &provider in providers {
        let mut groups = BTreeMap::<_, Vec<Pair<'_>>>::new();
        for batch in batches
            .iter()
            .filter(|b| b.axis.is_none() && b.binding == bindings.skill)
        {
            for pre in batch
                .rows
                .iter()
                .filter(|r| r.provider == provider && r.arm == Arm::Pre && r.profile.is_none())
            {
                if let Some(post) = batch.rows.iter().find(|r| {
                    r.provider == provider
                        && r.model == pre.model
                        && r.task == pre.task
                        && r.arm == Arm::Post
                        && r.profile.is_none()
                }) {
                    groups
                        .entry((post.model.clone(), post.mcp.clone()))
                        .or_default()
                        .push(Pair { pre, post });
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
                axis: None,
                mcp,
                decision: "unmeasured".into(),
                pairs: pairs.len(),
                rounds: 0,
                before: None,
                after: None,
                reduced_tasks: vec![],
            };
            if !pairs.is_empty() {
                summary.before = totals(pairs.iter().map(|p| p.pre));
                summary.after = totals(pairs.iter().map(|p| p.post));
                let identified = models
                    .get(&provider)
                    .is_some_and(|names| names.contains(&summary.model));
                climb(&mut summary, &pairs, identified);
            }
            results.push(summary);
        }

        let mut cli_groups = BTreeMap::<String, CliModelGroup<'_>>::new();
        let mut closed_models = BTreeSet::<String>::new();
        for batch in batches.iter().filter(|b| b.is_cli()) {
            if batch.binding != bindings.cli {
                for row in batch.rows.iter().filter(|r| r.provider == provider) {
                    closed_models.insert(row.model.clone());
                }
                continue;
            }
            for pre in batch
                .rows
                .iter()
                .filter(|r| r.provider == provider && r.arm == Arm::Pre)
            {
                if closed_models.contains(&pre.model) {
                    continue;
                }
                let Some(pre_p) = &pre.profile else {
                    continue;
                };
                if pre.mcp.is_some() || !pre_p.valid() {
                    continue;
                }
                if bindings.qa.is_none_or(|qa| pre_p.qa_hash != qa) {
                    closed_models.insert(pre.model.clone());
                    continue;
                }
                if let Some(post) = batch.rows.iter().find(|r| {
                    r.provider == provider
                        && r.model == pre.model
                        && r.task == pre.task
                        && r.arm == Arm::Post
                        && r.input_hash == pre.input_hash
                        && r.mcp.is_none()
                        && r.profile
                            .as_ref()
                            .is_some_and(|post_p| post_p.valid() && post_p.env() == pre_p.env())
                }) {
                    let env = pre_p.env();
                    match cli_groups.entry(post.model.clone()) {
                        Entry::Vacant(slot) => {
                            slot.insert(CliModelGroup {
                                env,
                                pairs: vec![Pair { pre, post }],
                            });
                        }
                        Entry::Occupied(mut slot) => {
                            let group = slot.get_mut();
                            if group.env == env {
                                group.pairs.push(Pair { pre, post });
                            } else {
                                closed_models.insert(post.model.clone());
                            }
                        }
                    }
                }
            }
        }
        if cli_groups.is_empty() {
            let has_cli = batches
                .iter()
                .any(|b| b.is_cli() && b.rows.iter().any(|r| r.provider == provider));
            if has_cli {
                let mut names: Vec<String> = models
                    .get(&provider)
                    .into_iter()
                    .flatten()
                    .cloned()
                    .collect();
                if names.is_empty() {
                    names.push("—".into());
                }
                for model in names {
                    results.push(Summary {
                        provider,
                        model,
                        axis: Some(Axis::Cli),
                        mcp: None,
                        decision: "unmeasured".into(),
                        pairs: 0,
                        rounds: 0,
                        before: None,
                        after: None,
                        reduced_tasks: vec![],
                    });
                }
            }
        } else {
            for (model, group) in cli_groups {
                let mut summary = Summary {
                    provider,
                    model,
                    axis: Some(Axis::Cli),
                    mcp: None,
                    decision: "unmeasured".into(),
                    pairs: group.pairs.len(),
                    rounds: 0,
                    before: cli_totals(group.pairs.iter().map(|p| p.pre)),
                    after: cli_totals(group.pairs.iter().map(|p| p.post)),
                    reduced_tasks: vec![],
                };
                let identified = models
                    .get(&provider)
                    .is_some_and(|names| names.contains(&summary.model));
                climb(&mut summary, &group.pairs, identified);
                results.push(summary);
            }
        }
    }
    results
}
