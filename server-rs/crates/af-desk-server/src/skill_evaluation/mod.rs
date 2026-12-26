mod evaluation_store;
mod score;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::DeskDb;
use af_protocol::providers::ProviderId;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::config::HostMode;
use crate::mcp_schema_compat::is_class_b_disabled;
use crate::model_discovery::ModelDiscoveryCache;
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::{HostModeHandle, json_response_opts};
use score::{Axis, Batch, Bindings, Row, Summary};

type Outcome<T> = Result<T, &'static str>;

fn digest(value: &impl Serialize) -> String {
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(value).expect("evaluation data must serialize"))
    )
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(try_from = "String", into = "&'static str")]
struct Provider(ProviderId);

impl Provider {
    fn id(self) -> &'static str {
        self.0.id()
    }
}

impl TryFrom<String> for Provider {
    type Error = String;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        ProviderId::resolve(&raw)
            .map(Self)
            .ok_or_else(|| format!("{raw} is not a registered provider"))
    }
}

impl From<Provider> for &'static str {
    fn from(provider: Provider) -> Self {
        provider.id()
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Config {
    enabled: bool,
    providers: Vec<Provider>,
    on_model: bool,
    on_cli: bool,
    on_skill: bool,
    on_failure: bool,
    idle_minutes: u16,
    monthly_limit: u16,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            providers: ProviderId::ALL.iter().copied().map(Provider).collect(),
            on_model: true,
            on_cli: true,
            on_skill: true,
            on_failure: true,
            idle_minutes: 10,
            monthly_limit: 12,
        }
    }
}

impl Config {
    fn valid(&self) -> bool {
        !self.providers.is_empty()
            && self.providers.iter().collect::<BTreeSet<_>>().len() == self.providers.len()
            && (1..=120).contains(&self.idle_minutes)
            && (1..=100).contains(&self.monthly_limit)
    }
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Eq)]
struct Signals {
    skill: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    qa: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    settings: Option<String>,
    cli: BTreeMap<Provider, String>,
    models: BTreeMap<Provider, Vec<String>>,
    failures: BTreeMap<Provider, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    confirmed_failures: BTreeMap<Provider, BTreeMap<String, i64>>,
}

impl Signals {
    fn has_new_confirmed_failure(&self, previous: &Self) -> bool {
        self.confirmed_failures.iter().any(|(provider, items)| {
            let prev_items = previous.confirmed_failures.get(provider);
            items.iter().any(|(id, &count)| {
                prev_items
                    .and_then(|map| map.get(id))
                    .is_none_or(|&prev_count| count > prev_count)
            })
        })
    }
    fn binding(&self) -> String {
        digest(&(&self.skill, &self.cli))
    }

    fn cli_context(&self) -> String {
        digest(&(
            "cli",
            &self.skill,
            &self.qa,
            &self.settings,
            &self.cli,
            &self.models,
        ))
    }

    fn cli_binding(&self, epoch: u64) -> String {
        digest(&("cli", epoch, self.cli_context()))
    }

    fn binding_for(&self, axis: Option<Axis>, cli_epoch: u64) -> String {
        match axis {
            None => self.binding(),
            Some(Axis::Cli) => self.cli_binding(cli_epoch),
        }
    }

    fn changed(&self, previous: &Self, config: &Config) -> Option<Reason> {
        if config.on_skill
            && (self.skill != previous.skill || (previous.qa.is_some() && self.qa != previous.qa))
        {
            Some(Reason::Skill)
        } else if config.on_cli
            && (self.cli != previous.cli
                || (previous.settings.is_some() && self.settings != previous.settings))
        {
            Some(Reason::Cli)
        } else if config.on_model && self.models != previous.models {
            Some(Reason::Model)
        } else if config.on_failure
            && (self
                .failures
                .iter()
                .any(|(key, value)| previous.failures.get(key) != Some(value))
                || self.has_new_confirmed_failure(previous))
        {
            Some(Reason::Failure)
        } else {
            None
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Reason {
    Enabled,
    Model,
    Cli,
    Skill,
    Failure,
    Manual,
    Records,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunBindings {
    skill: String,
    cli: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    qa: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Run {
    at: DateTime<Utc>,
    reason: Reason,
    results: Vec<Summary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bindings: Option<RunBindings>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Plan {
    id: String,
    project_id: String,
    providers: Vec<Provider>,
    skill_hash: String,
    expires_at: DateTime<Utc>,
    binding: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    axis: Option<Axis>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    qa_hash: Option<String>,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

#[derive(Serialize, Deserialize, Default)]
struct State {
    revision: u64,
    config: Config,
    previous: Option<Config>,
    signals: Signals,
    pending: Option<Reason>,
    month: String,
    used: u16,
    history: Vec<Run>,
    plan: Option<Plan>,
    batches: Vec<Batch>,
    #[serde(default, skip_serializing_if = "is_zero")]
    cli_epoch: u64,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Action {
    Save {
        config: Config,
    },
    Restore {},
    Evaluate {},
    Approve {},
    #[serde(rename = "approveprofile")]
    ApproveProfile {},
    Import {
        #[serde(rename = "planId")]
        plan_id: String,
        rows: Vec<Row>,
    },
}

#[derive(Deserialize)]
struct Request {
    revision: u64,
    #[serde(flatten)]
    action: Action,
}

impl State {
    fn refresh(&mut self, now: DateTime<Utc>) {
        let month = now.format("%Y-%m").to_string();
        if month > self.month {
            self.month = month;
            self.used = 0;
        }
        if self.plan.as_ref().is_some_and(|p| p.expires_at <= now) {
            self.plan = None;
        }
    }

    fn has_cli_state(&self) -> bool {
        self.batches.iter().any(Batch::is_cli)
            || self
                .plan
                .as_ref()
                .is_some_and(|p| p.axis == Some(Axis::Cli))
            || self
                .history
                .iter()
                .any(|run| run.results.iter().any(Summary::is_cli))
    }

    fn retire_cli(&mut self) {
        if self.has_cli_state() {
            self.cli_epoch = self.cli_epoch.saturating_add(1);
            retire_all_cli_history(&mut self.history);
        }
        if self
            .plan
            .as_ref()
            .is_some_and(|p| p.axis == Some(Axis::Cli))
        {
            self.plan = None;
        }
    }

    fn sync_signals(&mut self, signals: Signals) {
        if self.signals.cli_context() != signals.cli_context() {
            self.retire_cli();
        }
        self.signals = signals;
    }

    fn plan_matches_signals(&self, plan: &Plan, signals: &Signals) -> bool {
        plan.providers == self.config.providers
            && plan.binding == signals.binding_for(plan.axis, self.cli_epoch)
            && (plan.axis != Some(Axis::Cli)
                || (plan.qa_hash.as_deref().is_some_and(score::valid_hash)
                    && plan.qa_hash == signals.qa))
    }

    #[cfg(test)]
    fn response(&self) -> Value {
        self.response_for(Some(&self.signals), Utc::now())
    }

    fn response_for(&self, current: Option<&Signals>, now: DateTime<Utc>) -> Value {
        let plan = current.and_then(|signals| {
            self.plan
                .as_ref()
                .filter(|plan| plan.expires_at > now && self.plan_matches_signals(plan, signals))
        });
        let active =
            current.map(|signals| (signals.binding(), signals.cli_binding(self.cli_epoch)));
        let history: Vec<Value> = self
            .history
            .iter()
            .map(|run| {
                let recorded = run.bindings.as_ref().map(|b| Bindings {
                    skill: &b.skill,
                    cli: &b.cli,
                    qa: b.qa.as_deref(),
                });
                let results: Vec<Summary> = run
                    .results
                    .iter()
                    .map(|summary| match (current, &active) {
                        (Some(signals), Some((skill, cli))) => summary.projected(
                            &self.config.providers,
                            &signals.models,
                            Bindings {
                                skill,
                                cli,
                                qa: signals.qa.as_deref(),
                            },
                            recorded,
                        ),
                        _ => summary.without_recommendation(),
                    })
                    .collect();
                json!({
                    "at": run.at,
                    "reason": run.reason,
                    "results": results,
                })
            })
            .collect();
        json!({
            "revision": self.revision,
            "config": self.config,
            "canRestore": self.previous.is_some(),
            "used": self.used,
            "pending": self.pending.is_some(),
            "disabled": is_class_b_disabled(),
            "planId": plan.map(|p| &p.id),
            "plan": plan,
            "history": history,
        })
    }

    fn has_capacity(&self) -> bool {
        self.used + u16::from(self.plan.is_some()) < self.config.monthly_limit
    }

    fn run(&mut self, reason: Reason, now: DateTime<Utc>) -> Outcome<()> {
        if !self.has_capacity() {
            return Err("monthly_limit");
        }
        let skill_binding = self.signals.binding();
        let cli_binding = self.signals.cli_binding(self.cli_epoch);
        let results = score::evaluate(
            &self.config.providers,
            &self.signals.models,
            &self.batches,
            Bindings {
                skill: &skill_binding,
                cli: &cli_binding,
                qa: self.signals.qa.as_deref(),
            },
        );
        self.history.insert(
            0,
            Run {
                at: now,
                reason,
                results,
                bindings: Some(RunBindings {
                    skill: skill_binding,
                    cli: cli_binding,
                    qa: self.signals.qa.clone(),
                }),
            },
        );
        self.history.truncate(12);
        self.used += 1;
        self.pending = None;
        Ok(())
    }

    fn observe(&mut self, signals: Signals) {
        let cli_changed = self.signals.cli_context() != signals.cli_context();
        if let Some(reason) = signals.changed(&self.signals, &self.config) {
            self.pending = Some(reason);
        }
        if cli_changed {
            self.retire_cli();
        }
        if self
            .plan
            .as_ref()
            .is_some_and(|plan| !self.plan_matches_signals(plan, &signals))
        {
            self.plan = None;
        }
        self.signals = signals;
    }

    fn apply(&mut self, pid: &str, action: Action, now: DateTime<Utc>) -> Outcome<()> {
        if !self.config.enabled && !matches!(action, Action::Save { .. } | Action::Restore {}) {
            return Err("evaluation_off");
        }
        match action {
            Action::Save { config } => {
                if !config.valid() {
                    return Err("invalid_config");
                }
                self.previous = Some(std::mem::replace(&mut self.config, config));
            }
            Action::Restore {} => {
                let config = self.previous.take().ok_or("nothing_to_restore")?;
                self.previous = Some(std::mem::replace(&mut self.config, config));
            }
            Action::Evaluate {} => return self.run(Reason::Manual, now),
            Action::Approve {} => {
                if self.used >= self.config.monthly_limit {
                    return Err("monthly_limit");
                }
                if self.plan.is_some() {
                    return Err("plan_already_open");
                }
                self.plan = Some(Plan {
                    id: uuid::Uuid::new_v4().to_string(),
                    project_id: pid.into(),
                    providers: self.config.providers.clone(),
                    skill_hash: self.signals.skill.clone(),
                    expires_at: now + chrono::Duration::hours(24),
                    binding: self.signals.binding(),
                    axis: None,
                    qa_hash: None,
                });
                return Ok(());
            }
            Action::ApproveProfile {} => {
                if self.used >= self.config.monthly_limit {
                    return Err("monthly_limit");
                }
                if self.plan.is_some() {
                    return Err("plan_already_open");
                }
                let qa_hash = self
                    .signals
                    .qa
                    .clone()
                    .filter(|hash| score::valid_hash(hash))
                    .ok_or("qa_missing")?;
                self.plan = Some(Plan {
                    id: uuid::Uuid::new_v4().to_string(),
                    project_id: pid.into(),
                    providers: self.config.providers.clone(),
                    skill_hash: self.signals.skill.clone(),
                    expires_at: now + chrono::Duration::hours(24),
                    binding: self.signals.cli_binding(self.cli_epoch),
                    axis: Some(Axis::Cli),
                    qa_hash: Some(qa_hash),
                });
                return Ok(());
            }
            Action::Import { plan_id, rows } => {
                let plan = self.plan.as_ref().ok_or("plan_required")?;
                if plan.id != plan_id
                    || plan.expires_at <= now
                    || plan.project_id != pid
                    || plan.providers != self.config.providers
                {
                    return Err("stale_plan");
                }
                if plan.axis == Some(Axis::Cli)
                    && !self.signals.qa.as_deref().is_some_and(score::valid_hash)
                {
                    return Err("qa_missing");
                }
                if !self.plan_matches_signals(plan, &self.signals) {
                    return Err("stale_plan");
                }
                let batch = Batch::new_for_axis(plan.binding.clone(), plan.axis, rows);
                if !batch.valid(&self.config, &self.batches, plan.qa_hash.as_deref()) {
                    return Err("invalid_evidence");
                }
                let is_cli = batch.is_cli();
                self.batches.insert(0, batch);
                retain_batches(&mut self.batches);
                self.plan = None;
                self.run(Reason::Records, now)?;
                if is_cli && let Some((_, prior)) = self.history.split_first_mut() {
                    retire_cli_history(prior, &self.config.providers);
                }
                return Ok(());
            }
        }
        self.pending = self.config.enabled.then_some(Reason::Enabled);
        self.plan = None;
        Ok(())
    }
}

fn retire_all_cli_history(history: &mut [Run]) {
    for run in history {
        for summary in &mut run.results {
            if summary.is_cli() {
                *summary = summary.without_recommendation();
            }
        }
    }
}

fn retire_cli_history(history: &mut [Run], providers: &[Provider]) {
    for run in history {
        for summary in &mut run.results {
            if summary.is_cli_for(providers) {
                *summary = summary.without_recommendation();
            }
        }
    }
}

fn retain_batches(batches: &mut Vec<Batch>) {
    let mut legacy = 0usize;
    let mut cli = 0usize;
    batches.retain(|batch| {
        let count = if batch.is_cli() {
            &mut cli
        } else {
            &mut legacy
        };
        *count += 1;
        *count <= 32
    });
}

fn bundled_tree_hash(id: &str) -> Outcome<String> {
    let releases = af_skill_bundle::registry::reviewed_releases().map_err(|_| "skill_missing")?;
    let r = releases
        .iter()
        .rev()
        .find(|r| r.id == id && !r.release.revoked && !r.release.purged)
        .ok_or("skill_missing")?;
    Ok(r.release.tree.sha256.clone())
}

fn skill_hash() -> Outcome<String> {
    bundled_tree_hash(af_skill_bundle::auto_resolve::MANDATORY_CODING_PRINCIPLES_SKILL_ID)
}

fn qa_hash() -> Outcome<String> {
    bundled_tree_hash("qa").map_err(|_| "qa_missing")
}

fn discovery(cache: &ModelDiscoveryCache) -> Signals {
    let mut out = Signals::default();
    for provider in Config::default().providers {
        if let Some(entry) = cache
            .get_cached(provider.id())
            .filter(|e| e.status == "live" && !e.models.is_empty())
        {
            let names: BTreeSet<_> = entry
                .models
                .iter()
                .filter_map(|v| {
                    v["resolvedId"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .or_else(|| v["id"].as_str())
                })
                .filter(|s| score::valid_key(s))
                .map(str::to_owned)
                .collect();
            if !names.is_empty() {
                out.cli.insert(provider, digest(&entry.fingerprint));
                out.models
                    .insert(provider, names.into_iter().take(100).collect());
            }
        }
    }
    out
}

fn error_status(code: &str) -> StatusCode {
    match code {
        "project_missing" => StatusCode::NOT_FOUND,
        "storage_error" | "skill_missing" | "qa_missing" => StatusCode::SERVICE_UNAVAILABLE,
        "invalid_config" | "invalid_evidence" => StatusCode::BAD_REQUEST,
        _ => StatusCode::CONFLICT,
    }
}

pub(super) async fn handle(
    ctx: &Batch3Context<'_>,
    method: &Method,
    pid: &str,
) -> Response<Full<Bytes>> {
    if !crate::http_primitives::is_owner_approval_actor(ctx.actor) {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "owner_approval_required",
            "Owner access required",
        );
    }
    let request = match *method {
        Method::GET => None,
        Method::POST => {
            if ctx.host_state.current_mode() != HostMode::Normal || is_class_b_disabled() {
                return ctx.err(
                    StatusCode::FORBIDDEN,
                    "evaluation_disabled",
                    "Evaluation disabled",
                );
            }
            if ctx.body.len() > 65536 {
                return ctx.err(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "too_large",
                    "Request too large",
                );
            }
            match serde_json::from_slice::<Request>(ctx.body) {
                Ok(r) => Some(r),
                Err(_) => {
                    return ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "Invalid evaluation request",
                    );
                }
            }
        }
        _ => {
            return ctx.err(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "Unsupported method",
            );
        }
    };
    let db = Arc::clone(ctx.db);
    let dir = ctx.data_dir.to_owned();
    let pid = pid.to_owned();
    let observed = discovery(ctx.model_discovery);
    let allow_get_write =
        ctx.host_state.current_mode() == HostMode::Normal && !is_class_b_disabled();
    let mode = match request {
        Some(req) => evaluation_store::AccessMode::Request(req),
        None => evaluation_store::AccessMode::Read {
            persist_drift: allow_get_write,
        },
    };
    let result = tokio::task::spawn_blocking(move || {
        evaluation_store::access_for_mode(&dir, &db, &pid, observed, mode)
    })
    .await
    .unwrap_or(Err("storage_error"));
    match result {
        Ok(value) => json_response_opts(StatusCode::OK, &value, ctx.csp_host, ctx.skip_csp),
        Err(code) => ctx.err(error_status(code), code, code),
    }
}

pub fn spawn(
    db: Arc<DeskDb>,
    dir: PathBuf,
    models: Arc<ModelDiscoveryCache>,
    power: Arc<crate::power_gate::PowerGate>,
    host: HostModeHandle,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) {
    if is_class_b_disabled() {
        return;
    }
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _=shutdown.changed()=>break,
                _=tokio::time::sleep(Duration::from_secs(60))=>{}
            }
            if host.current_mode() != HostMode::Normal
                || !power.power().check_full_wake()
                || is_class_b_disabled()
                || !dir.join(evaluation_store::ROOT).is_dir()
            {
                continue;
            }
            let db = db.clone();
            let dir = dir.clone();
            let observed = discovery(&models);
            let _ =
                tokio::task::spawn_blocking(move || evaluation_store::tick(&dir, &db, observed))
                    .await;
        }
    });
}

pub use evaluation_store::{
    notify_project_settings_changed, notify_settings_changed, retire_all_cli_after_tracked_write,
    retire_cli_after_tracked_write, snapshot_project_settings, snapshot_tracked_settings,
};

#[cfg(test)]
mod tests;
