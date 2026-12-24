use af_desk_db::{AutomationRecord, DeskDb};
use serde_json::Value;

pub fn jstr<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(crate) fn target_project_id(target: &Value) -> Option<&str> {
    target
        .get("projectId")
        .or_else(|| target.get("project_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(crate) fn is_bot_targeted_automation(target: &Value) -> bool {
    target
        .get("botId")
        .or_else(|| target.get("bot_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .is_some_and(|s| !s.is_empty())
}

pub(crate) fn resolve_effective_project_id(
    db: &DeskDb,
    auto: &AutomationRecord,
    explicit: Option<&str>,
) -> Option<String> {
    explicit
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| jstr(&auto.target, "projectId"))
        .map(ToString::to_string)
        .or_else(|| {
            db.list_projects(false)
                .ok()
                .and_then(|l| l.into_iter().next().map(|p| p.id))
        })
}

pub(crate) fn runs_in_every_project(target: &Value) -> bool {
    target_project_id(target).is_none() && !is_bot_targeted_automation(target)
}
