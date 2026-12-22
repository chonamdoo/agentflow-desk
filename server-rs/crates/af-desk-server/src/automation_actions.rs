use std::path::Path;
use std::sync::Arc;

use af_desk_db::automation_events::canonical_automation_event_name;
use af_desk_db::{
    AutomationRecord, AutomationRunRecord, DbError, DeskDb, ProjectRecord, UsageInitiatorKind,
};
use af_protocol::policy::AutonomyLevel;
use serde_json::{Value, json};

use crate::automation_engine::{
    AutomationRuntime, PreparedRun, bind_admitted_run_session, build_automation_prompt, jstr,
    render_template_placeholders,
};
use crate::event_hub::Batch4State;
use crate::orchestration::role_wake::{WakeProvenance, message_existing_pm};
use crate::routes_batch1::run_db;
use crate::routes_batch3::Batch3State;
use crate::routes_batch3::sessions_inbox_orch::{
    EnvRoleWakePort, deliver_user_message_to_session, dispatch_error_pair,
};

pub(crate) const PM_MESSAGE_FROM_EXTERNAL_EVENTS: bool = false;

pub(crate) enum ActionPlan {
    Session(Option<Value>),
    WithoutSession(ServerAction),
}

impl ActionPlan {
    pub(crate) fn starts_session(&self) -> bool {
        matches!(self, Self::Session(_))
    }
}

pub(crate) enum ServerAction {
    MessagePm {
        project_id: String,
        provenance: WakeProvenance,
        text: String,
    },
    TriageCard {
        project_id: String,
        number: i64,
        card: Value,
    },
    Fail(Failure),
}

pub(crate) struct PmMessage {
    run_id: String,
    project_id: String,
    provenance: WakeProvenance,
    text: String,
}

pub(crate) struct Failure {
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

fn action_kind(auto: &AutomationRecord) -> &str {
    jstr(&auto.action, "type").unwrap_or("start_session")
}

pub(crate) fn runs_a_session(auto: &AutomationRecord) -> bool {
    !matches!(action_kind(auto), "message_pm" | "triage")
}

fn issue_number(context: Option<&Value>) -> Option<i64> {
    context?["issue"]["number"].as_i64().filter(|&n| n > 0)
}

pub(crate) fn action_skip_reason(
    db: &DeskDb,
    auto: &AutomationRecord,
    project_id: Option<&str>,
    context: Option<&Value>,
) -> Result<Option<&'static str>, DbError> {
    let (Some(pid), Some(number)) = (project_id, issue_number(context)) else {
        return Ok(None);
    };
    if action_kind(auto) != "triage" {
        return Ok(None);
    }
    let project = db.get_project(pid)?;
    if matches!(
        project.autonomy_mode.as_str(),
        "software_factory" | "dark_factory"
    ) {
        return Ok(Some("factory_intake"));
    }
    let busy = db.has_active_session_for_work_key(Some(pid), &issue_work_key(number))?;
    Ok(busy.then_some("overlap"))
}

pub(crate) fn plan_action(
    db: &DeskDb,
    auto: &mut AutomationRecord,
    project_id: Option<&str>,
    triggered_by: &str,
    context: Option<&Value>,
) -> Result<ActionPlan, DbError> {
    let fail = |failure| Ok(ActionPlan::WithoutSession(ServerAction::Fail(failure)));
    match (action_kind(auto), project_id) {
        ("message_pm", project_id) => {
            let Some(provenance) = pm_message_provenance(triggered_by, context) else {
                return fail(PM_MESSAGE_UNAVAILABLE);
            };
            let Some(pid) = project_id else {
                return fail(PROJECT_REQUIRED);
            };
            let text = build_automation_prompt(auto, context);
            if let Some(sid) = db.active_role_session_id("pm", Some(pid))? {
                let pm = db.get_session(&sid)?;
                auto.action["provider"] = json!(pm.provider);
                auto.action["model"] = json!(pm.model);
                auto.action["accountId"] = json!(pm.account_id);
            }
            Ok(ActionPlan::WithoutSession(ServerAction::MessagePm {
                project_id: pid.to_string(),
                provenance,
                text,
            }))
        }
        ("triage", None) => fail(PROJECT_REQUIRED),
        ("triage", Some(pid)) => {
            let Some((context, number)) = context.zip(issue_number(context)) else {
                return fail(ISSUE_REQUIRED);
            };
            let triage = IssueTriage::new(auto, &db.get_project(pid)?, context, number);
            auto.action["provider"] = json!(triage.provider);
            auto.action["model"] = json!(triage.model);
            if !triage.auto_start {
                return Ok(ActionPlan::WithoutSession(ServerAction::TriageCard {
                    project_id: pid.to_string(),
                    number,
                    card: triage.card(),
                }));
            }
            if let Some(level) = triage.autonomy {
                auto.approved_autonomy = Some(level.as_str().to_string());
            }
            auto.action["prompt"] = json!(triage.prompt());
            Ok(ActionPlan::Session(Some(triage.session_fields())))
        }
        _ => Ok(ActionPlan::Session(None)),
    }
}

pub(crate) fn finish_without_session(
    db: &DeskDb,
    run_id: &str,
    action: ServerAction,
) -> Result<PreparedRun, DbError> {
    let failure = match action {
        ServerAction::MessagePm {
            project_id,
            provenance,
            text,
        } => {
            return Ok(PreparedRun::PmMessage(Box::new(PmMessage {
                run_id: run_id.to_string(),
                project_id,
                provenance,
                text,
            })));
        }
        ServerAction::TriageCard {
            project_id,
            number,
            card,
        } => {
            let title = db
                .get_github_issue(&project_id, number)
                .ok()
                .and_then(|issue| issue["title"].as_str().map(ToString::to_string))
                .unwrap_or_default();
            db.report_triage_ready(
                &project_id,
                number,
                &title,
                &card,
                UsageInitiatorKind::Automation,
            )
            .err()
            .map(|err| json!({ "message": err.to_string() }))
        }
        ServerAction::Fail(failure) => {
            Some(json!({ "code": failure.code, "message": failure.message }))
        }
    };
    let status = if failure.is_some() {
        "failed"
    } else {
        "completed"
    };
    let run = bind_admitted_run_session(db, run_id, None, status, true, failure.as_ref())?;
    Ok(PreparedRun::Finished(Box::new(run)))
}

fn issue_work_key(number: i64) -> String {
    format!("issue:{number}")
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

    fn prompt(&self) -> String {
        issue_prompt(
            self.number,
            self.url.as_deref(),
            self.instructions.as_deref(),
        )
    }

    fn session_fields(&self) -> Value {
        json!({
            "role": "agent",
            "startedBy": { "kind": "automation" },
            "title": format!("#{} {}", self.number, self.title),
            "purpose": format!("Resolve #{}: {}", self.number, self.title),
            "workKey": issue_work_key(self.number),
            "issue": self.issue(),
        })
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

pub(crate) async fn deliver_pm_message(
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
    let run_id = message.run_id;
    run_db(&runtime.db, move |db| {
        let error = delivered
            .err()
            .map(|(code, text)| json!({ "code": code, "message": text }));
        let status = if error.is_some() {
            "failed"
        } else {
            "completed"
        };
        bind_admitted_run_session(db, &run_id, None, status, true, error.as_ref())
    })
    .await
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
