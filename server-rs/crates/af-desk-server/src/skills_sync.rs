use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use af_skills_sync::{
    AfApplier, AfOutcome, BotSkillPin, CycleReport, RunRefusal, SkillsSync, TrustAnchors,
    TrustKeyError,
};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::sync::watch;

use crate::approved_recall::RecallProjectScope;
use crate::routes_batch1::run_db;
use crate::routes_batch2::af_cli::{AfCallKind, AfInvokeOptions, invoke_af_with_options};
use crate::routes_batch2::{Batch2Context, parse_json_body};
use crate::routes_wave0::{json_error_opts, json_response_opts};

const IDLE_POLL: Duration = Duration::from_secs(60);
const BUSY_RETRY: Duration = Duration::from_secs(5);
const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";

pub struct AfCliApplier {
    home_dir: PathBuf,
    runtime: Handle,
}

impl AfCliApplier {
    pub fn new(home_dir: &Path, runtime: Handle) -> Self {
        Self {
            home_dir: home_dir.to_path_buf(),
            runtime,
        }
    }

    fn invoke(&self, argv: Vec<String>, human: bool) -> Result<AfOutcome, String> {
        let call = invoke_af_with_options(AfInvokeOptions {
            home_dir: &self.home_dir,
            cwd: &self.home_dir,
            argv: &argv,
            kind: AfCallKind::Write,
            human,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: None,
        });
        match self.runtime.block_on(call) {
            Ok(done) => Ok(AfOutcome {
                code: done.code,
                stdout: done.stdout,
                stderr: done.stderr,
                timed_out: done.timed_out,
            }),
            Err(err) => Err(format!("{}: {}", err.code, err.message)),
        }
    }
}

fn argv(words: &[&str], tail: &[&Path]) -> Vec<String> {
    words
        .iter()
        .map(|word| (*word).to_string())
        .chain(tail.iter().map(|path| path.display().to_string()))
        .collect()
}

impl AfApplier for AfCliApplier {
    fn put(&self, name: &str, from: &Path, signature: &Path) -> Result<AfOutcome, String> {
        let mut call = argv(&["skill", "user", "put", name, "--from"], &[from]);
        call.push("--signature".to_string());
        call.push(signature.display().to_string());
        self.invoke(call, false)
    }

    fn remove(&self, name: &str) -> Result<AfOutcome, String> {
        self.invoke(argv(&["skill", "user", "remove", name], &[]), false)
    }

    fn trust_key_add(&self, key_file: &Path) -> Result<AfOutcome, String> {
        self.invoke(
            argv(&["skill", "user", "trust-key", "add"], &[key_file]),
            true,
        )
    }
}

fn class_b_off_from(value: Option<&str>) -> bool {
    value == Some("1")
}

pub fn class_b_is_off() -> bool {
    class_b_off_from(std::env::var(CLASS_B_OFF_ENV).ok().as_deref())
}

pub fn build(data_dir: &Path, anchors: TrustAnchors, runtime: Handle) -> Arc<SkillsSync> {
    let applier = Arc::new(AfCliApplier::new(data_dir, runtime));
    Arc::new(SkillsSync::new(
        data_dir,
        anchors,
        applier,
        class_b_is_off(),
    ))
}

pub fn spawn_loop(sync: Arc<SkillsSync>, mut shutdown: watch::Receiver<bool>) {
    if sync.is_switched_off() {
        return;
    }
    tokio::spawn(async move {
        loop {
            let worker = Arc::clone(&sync);
            let delay = match tokio::task::spawn_blocking(move || worker.run_once()).await {
                Ok(Ok(_)) => sync.next_delay(),
                Ok(Err(RunRefusal::Busy)) => BUSY_RETRY,
                _ => IDLE_POLL,
            };
            tokio::select! {
                () = tokio::time::sleep(delay) => {}
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
            }
        }
    });
}

fn respond(status: StatusCode, payload: &Value, ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    json_response_opts(status, payload, ctx.csp_host, ctx.skip_csp)
}

fn refuse(
    status: StatusCode,
    code: &str,
    message: &str,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    json_error_opts(status, code, message, ctx.csp_host, ctx.skip_csp)
}

fn report_json(report: &CycleReport) -> Value {
    json!({
        "revision": report.revision,
        "applied": report.applied,
        "removed": report.removed,
        "rejected": report.rejected,
        "fault": report.fault,
    })
}

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let route = path.strip_prefix("/skills/sync")?;
    let sync = ctx.server_state.as_ref()?.skills_sync.clone()?;
    match (method, route) {
        (&Method::GET, "/status") => Some(respond(
            StatusCode::OK,
            &serde_json::to_value(sync.status()).unwrap_or(Value::Null),
            ctx,
        )),
        (&Method::POST, "/run") => Some(run_now(sync, ctx).await),
        (&Method::GET, "/proposals") => Some(proposals(sync, ctx).await),
        (&Method::POST, "/trust-key") => Some(trust_key(sync, ctx).await),
        _ => None,
    }
}

async fn run_now(sync: Arc<SkillsSync>, ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let worker = Arc::clone(&sync);
    let outcome = tokio::task::spawn_blocking(move || worker.run_once()).await;
    match outcome {
        Ok(Ok(report)) => respond(
            StatusCode::OK,
            &json!({ "ran": true, "report": report_json(&report), "status": sync.status() }),
            ctx,
        ),
        Ok(Err(RunRefusal::Disabled(reason))) => {
            refuse(StatusCode::CONFLICT, "sync_disabled", &reason, ctx)
        }
        Ok(Err(RunRefusal::Busy)) => refuse(
            StatusCode::CONFLICT,
            "sync_running",
            "a sync is already running",
            ctx,
        ),
        Err(err) => refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            "sync_failed",
            &err.to_string(),
            ctx,
        ),
    }
}

fn skill_key(name: &str, skill_id: &str) -> String {
    let is_identifier = !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if is_identifier { name } else { skill_id }.to_string()
}

fn pins_of(
    db: &af_desk_db::DeskDb,
    scope: &RecallProjectScope,
) -> Result<Vec<BotSkillPin>, af_desk_db::DbError> {
    let mut pins = Vec::new();
    let mut bots = db.list_bots()?;
    crate::mobile_project_scope::retain_rows_in_scope(db, scope, &mut bots)?;
    for bot in bots {
        let Some(bot_id) = bot["botId"].as_str() else {
            continue;
        };
        let Ok(skills) = db.list_bot_skills(bot_id) else {
            continue;
        };
        for skill in skills {
            pins.push(BotSkillPin {
                bot_id: bot_id.to_string(),
                bot_name: bot["displayName"].as_str().map(str::to_string),
                skill: skill_key(
                    skill["name"].as_str().unwrap_or_default(),
                    skill["skillId"].as_str().unwrap_or_default(),
                ),
                pinned_version: skill["version"].as_str().map(str::to_string),
                pinned_by: skill["pinnedBy"].as_str().unwrap_or_default().to_string(),
            });
        }
    }
    Ok(pins)
}

async fn proposals(sync: Arc<SkillsSync>, ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let scope = crate::mobile_project_guard::actor_read_scope(ctx.actor);
    let pins = match run_db(ctx.db, move |db| pins_of(db, &scope)).await {
        Ok(pins) => pins,
        Err(err) => {
            return refuse(
                StatusCode::INTERNAL_SERVER_ERROR,
                "pins_unreadable",
                &err.to_string(),
                ctx,
            );
        }
    };
    let status = sync.status();
    respond(
        StatusCode::OK,
        &json!({
            "channel": status.channel,
            "lastAcceptedRevision": status.last_accepted_revision,
            "proposals": sync.proposals(&pins),
        }),
        ctx,
    )
}

async fn trust_key(sync: Arc<SkillsSync>, ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let body = match parse_json_body(ctx.body, ctx) {
        Ok(body) => body,
        Err(response) => return *response,
    };
    let Some(key_id) = body["keyId"].as_str().map(str::to_string) else {
        return refuse(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "keyId is required",
            ctx,
        );
    };
    if body["human"].as_bool() != Some(true) {
        return refuse(
            StatusCode::BAD_REQUEST,
            "human_required",
            "registering a trusted key is a person's step; send human: true from the owner screen",
            ctx,
        );
    }
    let worker = Arc::clone(&sync);
    let id = key_id.clone();
    let outcome = tokio::task::spawn_blocking(move || worker.trust_key_add(&id)).await;
    match outcome {
        Ok(Ok(done)) if done.succeeded_with(&["added", "same"]) => respond(
            StatusCode::OK,
            &json!({ "keyId": key_id, "status": done.status() }),
            ctx,
        ),
        Ok(Ok(done)) => refuse(
            StatusCode::CONFLICT,
            "af_refused",
            &done.failure_reason(),
            ctx,
        ),
        Ok(Err(TrustKeyError::UnknownKey)) => refuse(
            StatusCode::BAD_REQUEST,
            "unknown_key",
            "this key is not in the trusted list of this build",
            ctx,
        ),
        Ok(Err(TrustKeyError::Disabled(reason))) => {
            refuse(StatusCode::CONFLICT, "sync_disabled", &reason, ctx)
        }
        Ok(Err(TrustKeyError::Failed(reason))) => {
            refuse(StatusCode::BAD_GATEWAY, "af_unavailable", &reason, ctx)
        }
        Err(err) => refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            "sync_failed",
            &err.to_string(),
            ctx,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_value_one_switches_the_extension_off() {
        assert!(class_b_off_from(Some("1")));
        for other in [None, Some("0"), Some(""), Some("true"), Some("1 ")] {
            assert!(!class_b_off_from(other), "{other:?}");
        }
    }

    #[test]
    fn pins_are_keyed_by_the_skill_name_when_it_is_an_identifier() {
        assert_eq!(skill_key("alpha-2", "skill-1"), "alpha-2");
        assert_eq!(skill_key("Skill One", "skill-1"), "skill-1");
        assert_eq!(skill_key("", "skill-1"), "skill-1");
    }
}
