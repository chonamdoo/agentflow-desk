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
use score::{Batch, Row, Summary};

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
    cli: BTreeMap<Provider, String>,
    models: BTreeMap<Provider, Vec<String>>,
    failures: BTreeMap<Provider, String>,
}

impl Signals {
    fn binding(&self) -> String {
        digest(&(&self.skill, &self.cli))
    }

    fn changed(&self, previous: &Self, config: &Config) -> Option<Reason> {
        if config.on_skill && self.skill != previous.skill {
            Some(Reason::Skill)
        } else if config.on_cli && self.cli != previous.cli {
            Some(Reason::Cli)
        } else if config.on_model && self.models != previous.models {
            Some(Reason::Model)
        } else if config.on_failure
            && self
                .failures
                .iter()
                .any(|(key, value)| previous.failures.get(key) != Some(value))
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
struct Run {
    at: DateTime<Utc>,
    reason: Reason,
    results: Vec<Summary>,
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

    fn response(&self) -> Value {
        json!({"revision":self.revision,"config":self.config,"canRestore":self.previous.is_some(),"used":self.used,
            "pending":self.pending.is_some(),"disabled":is_class_b_disabled(),"planId":self.plan.as_ref().map(|p| &p.id),
            "plan":self.plan,"history":self.history})
    }

    fn has_capacity(&self) -> bool {
        self.used + u16::from(self.plan.is_some()) < self.config.monthly_limit
    }

    fn run(&mut self, reason: Reason, now: DateTime<Utc>) -> Outcome<()> {
        if !self.has_capacity() {
            return Err("monthly_limit");
        }
        let results = score::evaluate(
            &self.config.providers,
            &self.signals.models,
            &self.batches,
            &self.signals.binding(),
        );
        self.history.insert(
            0,
            Run {
                at: now,
                reason,
                results,
            },
        );
        self.history.truncate(12);
        self.used += 1;
        self.pending = None;
        Ok(())
    }

    fn observe(&mut self, signals: Signals) {
        if let Some(reason) = signals.changed(&self.signals, &self.config) {
            self.pending = Some(reason);
        }
        if signals.binding() != self.signals.binding() {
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
                });
                return Ok(());
            }
            Action::Import { plan_id, rows } => {
                let plan = self.plan.as_ref().ok_or("plan_required")?;
                if plan.id != plan_id
                    || plan.expires_at <= now
                    || plan.project_id != pid
                    || plan.providers != self.config.providers
                    || plan.binding != self.signals.binding()
                {
                    return Err("stale_plan");
                }
                let batch = Batch::new(plan.binding.clone(), rows);
                if !batch.valid(&self.config, &self.batches) {
                    return Err("invalid_evidence");
                }
                self.batches.insert(0, batch);
                self.batches.truncate(32);
                self.plan = None;
                return self.run(Reason::Records, now);
            }
        }
        self.pending = self.config.enabled.then_some(Reason::Enabled);
        self.plan = None;
        Ok(())
    }
}

fn skill_hash() -> Outcome<String> {
    let releases = af_skill_bundle::registry::reviewed_releases().map_err(|_| "skill_missing")?;
    let r = releases
        .iter()
        .rev()
        .find(|r| {
            r.id == af_skill_bundle::auto_resolve::MANDATORY_CODING_PRINCIPLES_SKILL_ID
                && !r.release.revoked
                && !r.release.purged
        })
        .ok_or("skill_missing")?;
    Ok(r.release.tree.sha256.clone())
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

pub(super) async fn handle(
    ctx: &Batch3Context<'_>,
    method: &Method,
    pid: &str,
) -> Response<Full<Bytes>> {
    if !crate::oncall_repro::is_owner_approval_actor(ctx.actor) {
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
    let result = tokio::task::spawn_blocking(move || {
        evaluation_store::access(&dir, &db, &pid, observed, request, false)
    })
    .await
    .unwrap_or(Err("storage_error"));
    match result {
        Ok(value) => json_response_opts(StatusCode::OK, &value, ctx.csp_host, ctx.skip_csp),
        Err(code) => {
            let status = match code {
                "project_missing" => StatusCode::NOT_FOUND,
                "storage_error" | "skill_missing" => StatusCode::SERVICE_UNAVAILABLE,
                "invalid_config" | "invalid_evidence" => StatusCode::BAD_REQUEST,
                _ => StatusCode::CONFLICT,
            };
            ctx.err(status, code, code)
        }
    }
}

pub(crate) fn spawn(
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

#[cfg(test)]
mod tests;
