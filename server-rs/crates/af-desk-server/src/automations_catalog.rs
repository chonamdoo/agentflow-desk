use crate::approved_recall::RecallProjectScope;
use crate::automation_engine::{
    automation_to_list_item, normalize_trigger_for_contract, parse_markdown_automation_item,
    slugify, validate_trigger_spec,
};
use crate::features::read_api::registry::Registry;
pub use crate::mobile_project_scope::retain_automations;
use crate::schedule::ParsedCron;
use af_desk_db::models::AutomationRecord;
use af_desk_db::{DbError, DeskDb, read_automations_enabled, read_settings_json};
use chrono::SecondsFormat;
use hyper::StatusCode;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

const MAX_GLOBAL_TEMPLATE_BYTES: u64 = 128 * 1024;
const UPCOMING_HORIZON_MS: i64 = 90 * 24 * 60 * 60 * 1000;

fn jstr<'a>(val: &'a Value, key: &str) -> Option<&'a str> {
    val.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn default_guards_for_trigger(trigger: &Value) -> Value {
    let is_event = trigger
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|t| t.eq_ignore_ascii_case("event"));
    let max_per_day = if is_event { Value::Null } else { json!(1) };
    json!({
        "overlapPolicy": "skip-if-running",
        "maxConcurrent": 1,
        "maxPerDay": max_per_day,
        "quietHours": Value::Null,
        "catchUpMissed": false,
    })
}

fn builtin_templates() -> Vec<Value> {
    let specs: &[(&str, &str, &str, Value, bool, bool)] = &[
        (
            "security-audit",
            "Security audit",
            "Weekly vulnerability review.",
            json!({ "type": "cron", "expression": "0 3 * * 1" }),
            true,
            false,
        ),
        (
            "dependency-updates",
            "Dependency updates",
            "Patch and minor bumps.",
            json!({ "type": "cron", "expression": "0 6 * * 1" }),
            true,
            false,
        ),
        (
            "test-coverage",
            "Test coverage gaps",
            "Add tests where they matter.",
            json!({ "type": "cron", "expression": "0 4 * * 3" }),
            false,
            false,
        ),
        (
            "refactor-sweep",
            "Refactor sweep",
            "Small, safe cleanups.",
            json!({ "type": "cron", "expression": "0 3 * * 6" }),
            false,
            false,
        ),
        (
            "ui-review",
            "UI review",
            "Screenshots and accessibility.",
            json!({ "type": "event", "event": "pr.opened" }),
            false,
            false,
        ),
        (
            "issue-triage",
            "Issue triage",
            "Classify new issues.",
            json!({ "type": "event", "event": "issue.opened" }),
            true,
            true,
        ),
        (
            "stale-pr-follow-up",
            "Stale PR follow-up",
            "Nudge idle PRs.",
            json!({ "type": "cron", "expression": "0 10 * * *" }),
            true,
            true,
        ),
    ];

    specs
        .iter()
        .map(|(id, name, desc, trigger, starter, requires_github)| {
            let action = if *id == "issue-triage" {
                json!({ "type": "triage", "policy": { "comment": false } })
            } else {
                json!({
                    "type": "start_session",
                    "prompt": format!("Run the {} of {{{{project.name}}}}.", name.to_lowercase()),
                })
            };
            json!({
                "id": id,
                "name": name,
                "description": desc,
                "source": "builtin",
                "path": Value::Null,
                "trigger": trigger,
                "action": action,
                "guards": default_guards_for_trigger(trigger),
                "workKey": format!("automation:{id}"),
                "starter": starter,
                "requiresGithub": requires_github,
            })
        })
        .collect()
}

fn global_file_templates(data_dir: &Path) -> Vec<Value> {
    let dir = data_dir.join("automations");
    let Ok(dir_meta) = fs::symlink_metadata(&dir) else {
        return Vec::new();
    };
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return Vec::new();
    }
    let Ok(canon_dir) = fs::canonicalize(&dir) else {
        return Vec::new();
    };
    let Ok(read_dir) = fs::read_dir(&canon_dir) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for entry in read_dir.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.to_ascii_lowercase().ends_with(".md") {
            files.push((name, entry.path()));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut out = Vec::new();
    for (fname, path) in files {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink()
            || !meta.is_file()
            || meta.len() > MAX_GLOBAL_TEMPLATE_BYTES
        {
            continue;
        }
        let Ok(canon_path) = fs::canonicalize(&path) else {
            continue;
        };
        if !canon_path.starts_with(&canon_dir) {
            continue;
        }
        let Ok(content) = fs::read_to_string(&canon_path) else {
            continue;
        };
        let parsed = parse_markdown_automation_item(&fname, &content);
        let Some(auto) = parsed.get("automation").and_then(Value::as_object) else {
            continue;
        };
        let stem = fname.rsplit_once('.').map_or(fname.as_str(), |(s, _)| s);
        let id = stem.to_string();
        let name = auto
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(&id)
            .to_string();
        let description = auto.get("description").cloned().unwrap_or(Value::Null);
        let trigger = auto
            .get("trigger")
            .map(normalize_trigger_for_contract)
            .unwrap_or_else(|| json!({ "type": "manual" }));
        let action = auto
            .get("action")
            .cloned()
            .unwrap_or_else(|| json!({ "type": "start_session", "prompt": name }));
        let guards = auto
            .get("guards")
            .cloned()
            .unwrap_or_else(|| default_guards_for_trigger(&trigger));
        let work_key = auto
            .get("workKey")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("automation:{}", slugify(&id)));
        out.push(json!({
            "id": id,
            "name": name,
            "description": description,
            "source": "global_file",
            "path": canon_path.to_string_lossy(),
            "trigger": trigger,
            "action": action,
            "guards": guards,
            "workKey": work_key,
            "starter": false,
            "requiresGithub": false,
        }));
    }
    out
}

pub fn list_templates(data_dir: &Path) -> Vec<Value> {
    let mut items = builtin_templates();
    for custom in global_file_templates(data_dir) {
        let cid = jstr(&custom, "id").unwrap_or_default().to_string();
        if let Some(pos) = items
            .iter()
            .position(|it| jstr(it, "id").is_some_and(|id| id == cid))
        {
            items[pos] = custom;
        } else {
            items.push(custom);
        }
    }
    items
}

fn fill_missing_field(obj: &mut Map<String, Value>, key: &str, value: Value) {
    let missing = obj.get(key).is_none_or(Value::is_null);
    if missing && !value.is_null() {
        obj.insert(key.to_string(), value);
    }
}

pub fn resolve_create_automation_payload(
    body: &Value,
    data_dir: &Path,
) -> Result<Value, (StatusCode, &'static str, String)> {
    let mut obj = body.as_object().cloned().ok_or_else(|| {
        (
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "JSON object expected".to_string(),
        )
    })?;
    if let Some(tid) = jstr(body, "templateId") {
        let templates = list_templates(data_dir);
        if let Some(tmpl) = templates.into_iter().find(|t| jstr(t, "id") == Some(tid)) {
            fill_missing_field(&mut obj, "name", tmpl["name"].clone());
            if obj.get("description").is_none() {
                obj.insert("description".to_string(), tmpl["description"].clone());
            }
            fill_missing_field(&mut obj, "trigger", tmpl["trigger"].clone());
            fill_missing_field(&mut obj, "action", tmpl["action"].clone());
            fill_missing_field(&mut obj, "guards", tmpl["guards"].clone());
            fill_missing_field(&mut obj, "workKey", tmpl["workKey"].clone());
            fill_missing_field(&mut obj, "source", json!("database"));
            fill_missing_field(&mut obj, "createdBy", json!("user"));
            if !obj.contains_key("enabled") {
                obj.insert("enabled".to_string(), json!(false));
            }
            if obj.get("target").is_none_or(Value::is_null) {
                let target = match jstr(body, "projectId") {
                    Some(pid) => json!({ "type": "project", "projectId": pid }),
                    None => json!({ "type": "all_projects" }),
                };
                obj.insert("target".to_string(), target);
            }
        } else if jstr(body, "name").is_none() {
            return Err((
                StatusCode::NOT_FOUND,
                "template_not_found",
                format!("No automation template {tid}"),
            ));
        }
    }
    let mut resolved = Value::Object(obj);
    if let Some(trig) = resolved.get_mut("trigger") {
        if let Err(msg) = validate_trigger_spec(trig) {
            return Err((StatusCode::BAD_REQUEST, "invalid_request", msg));
        }
        if let Some(ev) = trig.get("event").and_then(Value::as_str) {
            let canonical =
                crate::automation_engine::canonical_automation_event_name(ev).to_string();
            if canonical != ev
                && let Some(tobj) = trig.as_object_mut()
            {
                tobj.insert("event".to_string(), json!(canonical));
            }
        }
    }
    if let Some(guards) = resolved.get("guards")
        && let Err(msg) = crate::automation_engine::validate_guards_spec(guards)
    {
        return Err((StatusCode::BAD_REQUEST, "invalid_request", msg));
    }
    Ok(resolved)
}

pub fn create_starter_set(
    db: &DeskDb,
    data_dir: &Path,
    project_id: &str,
    enable: bool,
    actor: &str,
) -> Result<Value, DbError> {
    let project = db.get_project(project_id)?;
    let is_github = project.kind.eq_ignore_ascii_case("github")
        || project.github.as_ref().is_some_and(|v| !v.is_null());
    let existing = db.list_automations()?;
    let templates = list_templates(data_dir);
    let mut created_or_existing = Vec::new();

    for tmpl in templates {
        let is_starter = tmpl
            .get("starter")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let requires_github = tmpl
            .get("requiresGithub")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !is_starter || (requires_github && !is_github) {
            continue;
        }
        let Some(tid) = jstr(&tmpl, "id") else {
            continue;
        };
        let found = existing.iter().find(|auto| {
            auto.template_id.as_deref() == Some(tid)
                && jstr(&auto.target, "projectId") == Some(project_id)
        });
        let record = if let Some(rec) = found {
            if enable && !rec.enabled {
                db.update_automation(&rec.id, &json!({ "enabled": true }))?
            } else {
                rec.clone()
            }
        } else {
            let payload = json!({
                "templateId": tid,
                "name": tmpl["name"],
                "description": tmpl["description"],
                "enabled": enable,
                "source": "database",
                "createdBy": "user",
                "trigger": tmpl["trigger"],
                "action": tmpl["action"],
                "target": { "type": "project", "projectId": project_id },
                "guards": tmpl["guards"],
                "workKey": tmpl["workKey"],
            });
            db.create_automation_with_actor(&payload, actor)?
        };
        let item = automation_to_list_item(db, &record, None)?;
        if let Some(auto_json) = item.get("automation") {
            created_or_existing.push(auto_json.clone());
        }
    }

    Ok(json!({ "automations": created_or_existing }))
}

fn is_valid_work_key_prefix(key: &str) -> bool {
    let Some((prefix, rest)) = key.split_once(':') else {
        return false;
    };
    let mut pchars = prefix.chars();
    let Some(first) = pchars.next() else {
        return false;
    };
    first.is_ascii_lowercase()
        && pchars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        && !rest.is_empty()
        && !rest.starts_with(char::is_whitespace)
}

fn scheduled_work_key(auto: &AutomationRecord) -> String {
    if let Some(wk) = auto.work_key.as_deref().map(str::trim)
        && is_valid_work_key_prefix(wk)
    {
        return wk.to_string();
    }
    let fallback_slug = auto
        .template_id
        .as_deref()
        .map(slugify)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| slugify(&auto.name));
    format!("automation:{fallback_slug}")
}

pub fn list_upcoming_runs(
    db: &DeskDb,
    data_dir: &Path,
    project_id_filter: Option<&str>,
    aliases: &Registry,
    scope: &RecallProjectScope,
    limit: usize,
) -> Result<Value, DbError> {
    if !read_automations_enabled(&read_settings_json(data_dir)) {
        return Ok(json!([]));
    }
    let mut automations = db.list_automations()?;
    retain_automations(db, aliases, scope, &mut automations)?;
    upcoming_for_automations(db, &automations, project_id_filter, aliases, scope, limit)
}

pub fn upcoming_for_automations(
    db: &DeskDb,
    automations: &[AutomationRecord],
    project_id_filter: Option<&str>,
    aliases: &Registry,
    scope: &RecallProjectScope,
    limit: usize,
) -> Result<Value, DbError> {
    if !automations
        .iter()
        .any(|auto| jstr(&auto.trigger, "type").is_some_and(|t| t.eq_ignore_ascii_case("cron")))
    {
        return Ok(json!([]));
    }
    let clamped_limit = limit.clamp(1, 100);
    let all_projects = db.list_projects(true)?;
    let mut archived_ids = HashSet::new();
    let mut active_project_ids = Vec::new();
    let mut project_tz: HashMap<String, Option<String>> = HashMap::new();
    for proj in all_projects {
        if proj.archived_at.is_some() {
            archived_ids.insert(proj.id);
        } else {
            project_tz.insert(proj.id.clone(), proj.timezone);
            active_project_ids.push(proj.id);
        }
    }

    let snap = db.load_automation_schedule_snapshot()?;
    let now_ms = chrono::Utc::now().timestamp_millis();
    let start_ms = now_ms.saturating_add(1);
    let end_ms = now_ms.saturating_add(UPCOMING_HORIZON_MS);

    let mut collected: Vec<(i64, String, String, Value)> = Vec::new();
    for auto in automations {
        let is_cron = jstr(&auto.trigger, "type").is_some_and(|t| t.eq_ignore_ascii_case("cron"));
        if !is_cron {
            continue;
        }
        let Some(expr) = jstr(&auto.trigger, "cron").or_else(|| jstr(&auto.trigger, "expression"))
        else {
            continue;
        };
        let Ok(parsed) = ParsedCron::parse(expr) else {
            continue;
        };

        let scopes: Vec<Option<String>> = if let Some(target_pid) = jstr(&auto.target, "projectId")
        {
            if archived_ids.contains(target_pid)
                || project_id_filter.is_some_and(|req| req != target_pid)
            {
                continue;
            }
            vec![Some(target_pid.to_string())]
        } else if let Some(req) = project_id_filter {
            if archived_ids.contains(req) {
                continue;
            }
            vec![Some(req.to_string())]
        } else if !active_project_ids.is_empty() {
            active_project_ids.iter().cloned().map(Some).collect()
        } else {
            vec![None]
        };

        let wk = scheduled_work_key(auto);

        for scope_pid in scopes {
            if !scope.allows_or_projectless(scope_pid.as_deref(), aliases) {
                continue;
            }
            let eff = crate::automation_engine::resolve_project_schedule_state(
                auto,
                scope_pid.as_deref(),
                &snap,
            );
            if !eff.enabled {
                continue;
            }
            let has_skip = eff.has_skip;

            let tz_name = jstr(&auto.trigger, "timezone").or_else(|| {
                scope_pid
                    .as_deref()
                    .and_then(|pid| project_tz.get(pid).and_then(|t| t.as_deref()))
            });
            let want = if has_skip { 2 } else { 1 };
            let is_local = jstr(&auto.trigger, "timezoneRule")
                .is_some_and(|s| s.eq_ignore_ascii_case("local"));
            let timestamps = if is_local {
                parsed.expand_in_range_tz_local(start_ms, end_ms, tz_name, want)
            } else {
                parsed.expand_in_range_tz(start_ms, end_ms, tz_name, want)
            };

            for (idx, ts) in timestamps.into_iter().enumerate() {
                let Some(at) = chrono::DateTime::from_timestamp_millis(ts)
                    .map(|dt| dt.to_rfc3339_opts(SecondsFormat::Millis, true))
                else {
                    continue;
                };
                let sort_pid = scope_pid.clone().unwrap_or_default();
                collected.push((
                    ts,
                    auto.id.clone(),
                    sort_pid,
                    json!({
                        "automationId": auto.id,
                        "projectId": scope_pid,
                        "name": auto.name,
                        "workKey": wk,
                        "at": at,
                        "skipped": idx == 0 && has_skip,
                    }),
                ));
            }
        }
    }

    collected.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    let items: Vec<Value> = collected
        .into_iter()
        .take(clamped_limit)
        .map(|(_, _, _, item)| item)
        .collect();
    Ok(Value::Array(items))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_event_templates_have_no_daily_cap() {
        for tmpl in builtin_templates() {
            let trig_type = tmpl["trigger"]["type"].as_str().unwrap_or("");
            if trig_type == "event" {
                assert!(
                    tmpl["guards"]["maxPerDay"].is_null(),
                    "{} should not cap event runs per day",
                    tmpl["id"]
                );
            } else {
                assert_eq!(tmpl["guards"]["maxPerDay"], json!(1), "{}", tmpl["id"]);
            }
        }
    }
}
