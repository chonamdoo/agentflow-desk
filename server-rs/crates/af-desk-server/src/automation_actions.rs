use std::path::Path;
use std::sync::Arc;

use af_desk_db::automation_events::canonical_automation_event_name;
use af_desk_db::write::AutomationRunSpec;
use af_desk_db::{
    AutomationRecord, AutomationRunRecord, DbError, DeskDb, ProjectRecord, UsageInitiatorKind,
};
use af_protocol::policy::AutonomyLevel;
use serde_json::{Value, json};

use crate::automation_engine::{
    AutomationExecuteError, AutomationRuntime, build_automation_prompt, jstr, lock_admission,
    render_template_placeholders, resolve_effective_project_id,
};
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::orchestration::role_wake::{WakeProvenance, message_existing_pm};
use crate::routes_batch1::run_db;
use crate::routes_batch3::Batch3State;
use crate::routes_batch3::sessions_inbox_orch::{
    EnvRoleWakePort, deliver_user_message_to_session, dispatch_error_pair,
};

pub(crate) const PM_MESSAGE_FROM_EXTERNAL_EVENTS: bool = false;

#[derive(Clone)]
pub(crate) struct ActionRequest {
    pub automation_id: String,
    pub project_id: Option<String>,
    pub triggered_by: String,
    pub context: Option<Value>,
    pub slot_work_key: Option<String>,
}

pub(crate) struct IssueSession {
    pub work_key: String,
    pub action: Value,
    pub autonomy: Option<AutonomyLevel>,
    pub session: Value,
}

pub(crate) enum ActionPlan {
    Session,
    IssueSession(Box<IssueSession>),
    Done(Box<AutomationRunRecord>),
}

struct PmMessage {
    run: AutomationRunRecord,
    project_id: String,
    provenance: WakeProvenance,
    text: String,
}

enum Prepared {
    Plan(ActionPlan),
    Message(Box<PmMessage>),
}

struct Failure {
    code: &'static str,
    message: &'static str,
}

const PM_MESSAGE_UNAVAILABLE: Failure = Failure {
    code: "capability_unavailable",
    message: "automations.pm_message_external is not available: a schedule or a GitHub event cannot message the PM",
};
const PROJECT_REQUIRED: Failure = Failure {
    code: "project_required",
    message: "This action needs a project",
};
const ISSUE_REQUIRED: Failure = Failure {
    code: "triage_issue_required",
    message: "Issue triage needs an issue event",
};

fn pm_message_provenance(triggered_by: &str, context: Option<&Value>) -> Option<WakeProvenance> {
    if triggered_by == "manual" {
        return Some(WakeProvenance::User);
    }
    let from_session = triggered_by == "event"
        && context
            .and_then(|ctx| jstr(ctx, "event"))
            .is_some_and(|name| canonical_automation_event_name(name).starts_with("session."));
    (from_session || PM_MESSAGE_FROM_EXTERNAL_EVENTS).then_some(WakeProvenance::TransitionNotice)
}

pub(crate) fn event_limit(
    db: &DeskDb,
    auto: &AutomationRecord,
    triggered_by: &str,
) -> Result<Option<&'static str>, DbError> {
    if triggered_by != "event" {
        return Ok(None);
    }
    db.automation_event_limit(
        &auto.id,
        auto.guards["maxPerDay"].as_i64(),
        auto.guards["maxConcurrent"].as_i64(),
    )
}

struct Admitted<'a> {
    db: &'a DeskDb,
    auto: &'a AutomationRecord,
    project_id: Option<&'a str>,
    request: &'a ActionRequest,
}

impl Admitted<'_> {
    fn record(
        &self,
        status: &str,
        skip_reason: Option<&str>,
    ) -> Result<AutomationRunRecord, DbError> {
        self.db
            .create_automation_run_with_details(AutomationRunSpec {
                automation_id: &self.auto.id,
                project_id: self.project_id,
                triggered_by: &self.request.triggered_by,
                status,
                session_id: None,
                skip_reason,
                work_key_override: self.request.slot_work_key.as_deref(),
            })
    }

    fn skip(&self, reason: &str) -> Result<Prepared, DbError> {
        Ok(done(self.record("skipped", Some(reason))?))
    }

    fn fail(&self, failure: &Failure) -> Result<Prepared, DbError> {
        let run = self.record("running", None)?;
        let error = json!({ "code": failure.code, "message": failure.message });
        Ok(done(self.db.update_automation_run_state(
            &run.id,
            "failed",
            None,
            Some(&error),
            true,
        )?))
    }

    fn pm_message(&self) -> Result<Prepared, DbError> {
        let context = self.request.context.as_ref();
        let Some(provenance) = pm_message_provenance(&self.request.triggered_by, context) else {
            return self.fail(&PM_MESSAGE_UNAVAILABLE);
        };
        let Some(project_id) = self.project_id else {
            return self.fail(&PROJECT_REQUIRED);
        };
        Ok(Prepared::Message(Box::new(PmMessage {
            run: self.record("running", None)?,
            project_id: project_id.to_string(),
            provenance,
            text: build_automation_prompt(self.auto, context),
        })))
    }

    fn triage(&self) -> Result<Prepared, DbError> {
        let null = Value::Null;
        let context = self.request.context.as_ref().unwrap_or(&null);
        let Some(project_id) = self.project_id else {
            return self.fail(&PROJECT_REQUIRED);
        };
        let Some(number) = context["issue"]["number"].as_i64().filter(|&n| n > 0) else {
            return self.fail(&ISSUE_REQUIRED);
        };
        let project = self.db.get_project(project_id)?;
        if matches!(
            project.autonomy_mode.as_str(),
            "software_factory" | "dark_factory"
        ) {
            return self.skip("factory_intake");
        }
        let triage = IssueTriage::new(self.auto, &project, context, number);
        if triage.auto_start {
            return Ok(Prepared::Plan(ActionPlan::IssueSession(Box::new(
                triage.session(),
            ))));
        }
        let title = self
            .db
            .get_github_issue(project_id, number)
            .ok()
            .and_then(|issue| issue["title"].as_str().map(ToString::to_string))
            .unwrap_or_default();
        let (reported, _) = self.db.report_triage_ready(
            project_id,
            number,
            &title,
            &triage.card(),
            UsageInitiatorKind::Automation,
        )?;
        if reported["status"] == "already_running" {
            return self.skip("overlap");
        }
        Ok(done(self.record("completed", None)?))
    }
}

struct IssueTriage {
    number: i64,
    url: Option<String>,
    title: String,
    instructions: Option<String>,
    provider: Option<String>,
    model: Option<String>,
    autonomy: Option<AutonomyLevel>,
    auto_start: bool,
}

impl IssueTriage {
    fn new(auto: &AutomationRecord, project: &ProjectRecord, context: &Value, number: i64) -> Self {
        let policy = &auto.action["policy"];
        let trusted = context["authorTrusted"].as_bool() == Some(true);
        let approved = AutonomyLevel::from_str_lossy(auto.approved_autonomy.as_deref())
            .unwrap_or(AutonomyLevel::Supervised);
        let owned = |raw: Option<&str>| raw.map(ToString::to_string);
        Self {
            number,
            url: owned(context["issue"]["url"].as_str()),
            title: context["issue"]["title"]
                .as_str()
                .filter(|_| trusted)
                .map_or_else(|| format!("Issue #{number}"), ToString::to_string),
            instructions: jstr(&auto.action, "instructions")
                .map(|raw| render_template_placeholders(raw, context)),
            provider: owned(jstr(policy, "provider")),
            model: owned(jstr(policy, "model")),
            autonomy: AutonomyLevel::from_str_lossy(jstr(policy, "autonomy"))
                .map(|level| level.min(approved)),
            auto_start: policy["autoStart"].as_bool() == Some(true)
                && trusted
                && project.autonomy_mode != "manual",
        }
    }

    fn issue(&self) -> Value {
        json!({ "number": self.number, "url": self.url, "title": self.title })
    }

    fn session(self) -> IssueSession {
        let work_key = format!("issue:{}", self.number);
        IssueSession {
            action: json!({
                "type": "start_session",
                "prompt": issue_prompt(self.number, self.url.as_deref(), self.instructions.as_deref()),
                "provider": self.provider,
                "model": self.model,
            }),
            autonomy: self.autonomy,
            session: json!({
                "role": "agent",
                "startedBy": { "kind": "automation" },
                "title": format!("#{} {}", self.number, self.title),
                "purpose": format!("Resolve #{}: {}", self.number, self.title),
                "workKey": work_key,
                "issue": self.issue(),
            }),
            work_key,
        }
    }

    fn card(&self) -> Value {
        let mut issue = self.issue();
        issue["triage"] = json!({
            "instructions": self.instructions,
            "provider": self.provider,
            "model": self.model,
            "autonomy": self.autonomy.map(AutonomyLevel::as_str),
        });
        json!({ "summary": self.instructions, "issue": issue, "policyAllowStart": false })
    }
}

fn issue_prompt(number: i64, url: Option<&str>, instructions: Option<&str>) -> String {
    let mut prompt = format!("Resolve GitHub issue #{number}.");
    if let Some(url) = url {
        prompt.push_str(&format!("\nIssue: {url}"));
    }
    if let Some(text) = instructions {
        prompt.push_str(&format!("\n\n{text}"));
    }
    prompt
}

fn done(run: AutomationRunRecord) -> Prepared {
    Prepared::Plan(ActionPlan::Done(Box::new(run)))
}

fn prepare(
    db: &DeskDb,
    runtime: &AutomationRuntime,
    request: &ActionRequest,
) -> Result<Prepared, AutomationExecuteError> {
    let auto = db.get_automation(&request.automation_id)?;
    let kind = jstr(&auto.action, "type").unwrap_or("start_session");
    if !matches!(kind, "message_pm" | "triage") {
        return Ok(Prepared::Plan(ActionPlan::Session));
    }
    let project_id = resolve_effective_project_id(db, &auto, request.project_id.as_deref());
    let settings = af_desk_db::read_settings_json(&runtime.data_dir);
    let project_paused = match project_id.as_deref() {
        Some(pid) => db.is_automation_project_paused(&auto.id, pid)?,
        None => false,
    };
    crate::policy_shadow::enforce_stop_policy(
        db,
        runtime.state.current_host_mode(),
        crate::policy_shadow::read_automations_globally_paused(&settings),
        project_paused,
    )
    .map_err(AutomationExecuteError::PolicyDenied)?;
    let _admission = lock_admission(db, &runtime.state)?;
    if let Some(slot) = request.slot_work_key.as_deref()
        && db.has_automation_run_for_work_key(&auto.id, slot)?
    {
        return Err(DbError::InvalidInput {
            code: "automation_slot_taken",
            message: "Automation slot already recorded".to_string(),
        }
        .into());
    }
    let admitted = Admitted {
        db,
        auto: &auto,
        project_id: project_id.as_deref(),
        request,
    };
    if let Some(reason) = event_limit(db, &auto, &request.triggered_by)? {
        return Ok(admitted.skip(reason)?);
    }
    Ok(match kind {
        "message_pm" => admitted.pm_message()?,
        _ => admitted.triage()?,
    })
}

async fn deliver_pm_message(
    runtime: &AutomationRuntime,
    message: PmMessage,
) -> Result<AutomationRunRecord, DbError> {
    let port = EnvRoleWakePort {
        db: Arc::clone(&runtime.db),
        state: Arc::clone(&runtime.state),
        realtime: Arc::clone(&runtime.realtime),
        data_dir: runtime.data_dir.clone(),
    };
    let delivered = message_existing_pm(
        &port,
        &runtime.db,
        message.project_id,
        message.provenance,
        message.text,
    )
    .await
    .map_err(dispatch_error_pair);
    let run_id = message.run.id;
    run_db(&runtime.db, move |db| match delivered {
        Ok(_) => db.update_automation_run_state(&run_id, "completed", None, None, true),
        Err((code, text)) => {
            let error = json!({ "code": code, "message": text });
            db.update_automation_run_state(&run_id, "failed", None, Some(&error), true)
        }
    })
    .await
}

pub(crate) async fn plan_action(
    runtime: &AutomationRuntime,
    request: ActionRequest,
) -> Result<ActionPlan, AutomationExecuteError> {
    let worker = runtime.clone();
    let prepared = tokio::task::spawn_blocking(move || prepare(&worker.db, &worker, &request))
        .await
        .map_err(|err| DbError::Conflict {
            code: "internal_error",
            message: format!("automation action join failed: {err}"),
        })??;
    let plan = match prepared {
        Prepared::Plan(plan) => plan,
        Prepared::Message(message) => {
            ActionPlan::Done(Box::new(deliver_pm_message(runtime, *message).await?))
        }
    };
    if matches!(plan, ActionPlan::Done(_)) {
        sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
    }
    Ok(plan)
}

pub(crate) fn triage_start_defaults(item_issue: Option<&Value>, body: &Value) -> Value {
    let mut merged = body.clone();
    let Some(triage) = item_issue.map(|issue| &issue["triage"]) else {
        return merged;
    };
    let keys: &[&str] = if jstr(body, "provider").is_some() {
        &["autonomy"]
    } else {
        &["provider", "model", "autonomy"]
    };
    for key in keys {
        if jstr(body, key).is_none()
            && let Some(value) = jstr(triage, key)
        {
            merged[*key] = json!(value);
        }
    }
    merged
}

pub(crate) struct TriageStart<'a> {
    pub db: &'a Arc<DeskDb>,
    pub state: &'a Arc<Batch3State>,
    pub realtime: &'a Arc<Batch4State>,
    pub data_dir: &'a Path,
    pub actor: &'a str,
}

impl TriageStart<'_> {
    pub(crate) async fn run(&self, result: &Value) -> Result<(), (String, String)> {
        let start = &result["start"];
        if start["status"] != "started" {
            return Ok(());
        }
        let Some(session_id) = start["sessionId"].as_str() else {
            return Ok(());
        };
        let issue = &start["session"]["issue"];
        let prompt = issue_prompt(
            issue["number"].as_i64().unwrap_or_default(),
            issue["url"].as_str(),
            issue["triage"]["instructions"].as_str(),
        );
        let sent = deliver_user_message_to_session(
            self.db,
            self.state,
            self.realtime,
            self.data_dir,
            session_id,
            &prompt,
            self.actor,
        )
        .await;
        if let Err((code, message)) = sent {
            let sid = session_id.to_string();
            let _ = run_db(self.db, move |db| {
                db.update_session(&sid, &json!({ "status": "failed" }))
            })
            .await;
            return Err((code, message));
        }
        Ok(())
    }
}
