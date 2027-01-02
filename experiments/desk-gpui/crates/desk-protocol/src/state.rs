use std::cmp::Ordering;
use std::collections::HashMap;

use serde::Deserialize;
use serde_json::Value;

use crate::inbox::InboxItem;
use crate::types::{Project, RawEventEnvelope, Session, Snapshot};

/// Connection lifecycle state for `/ws` realtime synchronization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    Disconnected,
    Connecting,
    Open,
}

/// Client mirror of Desk's server-projected state, updated strictly via snapshot and `/ws`.
#[derive(Debug, Clone, PartialEq)]
pub struct DeskState {
    pub snapshot: Option<Snapshot>,
    pub inbox: Vec<InboxItem>,
    pub last_seq: u64,
    pub connection: ConnectionState,
    pub resync_count: u64,
    pub last_error: Option<String>,
}

impl Default for DeskState {
    fn default() -> Self {
        Self {
            snapshot: None,
            inbox: Vec::new(),
            last_seq: 0,
            connection: ConnectionState::Disconnected,
            resync_count: 0,
            last_error: None,
        }
    }
}

/// Outcome of applying a single `RawEventEnvelope` to `Snapshot`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppliedEvent {
    /// Domain event updated the snapshot.
    Applied,
    /// Event sequence number was already covered by the current snapshot.
    StaleSkipped,
    /// Unknown or non-domain event type skipped without error.
    UnknownSkipped,
}

/// Compares two projects using Desk's canonical order (`pinned`, `sortOrder`, `name`, `id`).
pub fn compare_projects(a: &Project, b: &Project) -> Ordering {
    b.pinned
        .cmp(&a.pinned)
        .then_with(|| a.sort_order.cmp(&b.sort_order))
        .then_with(|| a.name.cmp(&b.name))
        .then_with(|| a.id.cmp(&b.id))
}

/// Sorts projects in Desk's canonical order.
pub fn sort_projects(projects: &mut [Project]) {
    projects.sort_by(compare_projects);
}

/// Applies a single `/ws` event envelope to `Snapshot`, mirroring `snapshot-reducer.ts`.
///
/// Unknown event types or malformed payloads are skipped gracefully without failing.
pub fn apply_domain_event(snapshot: &mut Snapshot, raw: &RawEventEnvelope) -> AppliedEvent {
    if raw.seq <= snapshot.seq {
        return AppliedEvent::StaleSkipped;
    }

    let applied = match raw.event_type.as_str() {
        "project.created" | "project.updated" => apply_project_upsert(snapshot, &raw.payload),
        "project.rekeyed" => apply_project_rekeyed(snapshot, &raw.payload),
        "project.archived" | "project.removed" | "project.deleted" => {
            apply_project_removed(snapshot, &raw.payload)
        }
        "projects.reordered" => apply_projects_reordered(snapshot, &raw.payload),
        "session.created" => apply_session_event(snapshot, &raw.payload, true),
        "session.updated" | "session.unarchived" => {
            apply_session_event(snapshot, &raw.payload, false)
        }
        "session.archived" => apply_session_archived(snapshot, raw),
        "inbox.created" | "inbox.updated" => apply_inbox_upsert(snapshot, &raw.payload),
        "session.request.responded" => apply_session_request_responded(snapshot, &raw.payload),
        "automation.saved" | "automation.created" | "automation.updated" => {
            apply_value_upsert(&mut snapshot.automations, &raw.payload, "automation")
        }
        "automation.deleted" => apply_automation_deleted(snapshot, &raw.payload),
        "settings.updated" => apply_settings_updated(snapshot, &raw.payload),
        "host.mode_changed" => apply_host_mode_changed(snapshot, &raw.payload),
        _ => false,
    };

    snapshot.seq = raw.seq;
    if applied {
        AppliedEvent::Applied
    } else {
        AppliedEvent::UnknownSkipped
    }
}

#[derive(Deserialize)]
struct ProjectPayload {
    project: Project,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectRekeyPayload {
    from_id: String,
    to_id: String,
    #[serde(default)]
    path: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectsReorderedPayload {
    project_ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionPayload {
    session: Session,
    #[serde(default)]
    original_project_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AutomationDeletedPayload {
    automation_id: String,
}

#[derive(Deserialize)]
struct SettingsPayload {
    settings: Value,
}

fn remove_project_from_snapshot(snapshot: &mut Snapshot, project_id: &str) {
    snapshot.projects.retain(|p| p.id != project_id);
    if let Some(af) = snapshot.af.as_mut() {
        af.projects.retain(|p| p.id != project_id);
    }
}

fn extract_project_id_from_payload(payload: &Value) -> Option<&str> {
    payload
        .get("projectId")
        .or_else(|| payload.get("id"))
        .or_else(|| payload.get("project").and_then(|p| p.get("id")))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn apply_project_upsert(snapshot: &mut Snapshot, payload: &Value) -> bool {
    let Ok(parsed) = serde_json::from_value::<ProjectPayload>(payload.clone()) else {
        return false;
    };
    let mut project = parsed.project;
    if project.archived_at.is_some() {
        remove_project_from_snapshot(snapshot, &project.id);
        return true;
    }
    if let Some(af) = snapshot.af.as_ref()
        && let Some(matching_af) = af.projects.iter().find(|p| p.id == project.id)
    {
        project.id = matching_af.id.clone();
        project.path = matching_af.path.clone();
    }
    upsert_by_id(&mut snapshot.projects, project, |p| p.id.as_str());
    sort_projects(&mut snapshot.projects);
    true
}

fn apply_project_rekeyed(snapshot: &mut Snapshot, payload: &Value) -> bool {
    let Ok(rekey) = serde_json::from_value::<ProjectRekeyPayload>(payload.clone()) else {
        return false;
    };

    if let Some(af) = snapshot.af.as_ref() {
        let matching_af = af.projects.iter().find(|p| p.id == rekey.to_id);
        let already_has_target = snapshot.projects.iter().any(|p| p.id == rekey.to_id);
        if let Some(target_af) = matching_af
            && !already_has_target
        {
            for p in &mut snapshot.projects {
                if p.id == rekey.from_id {
                    p.id = target_af.id.clone();
                    p.path = target_af.path.clone();
                }
            }
        } else {
            snapshot.projects.retain(|p| p.id != rekey.from_id);
        }
    } else {
        let already_has_target = snapshot.projects.iter().any(|p| p.id == rekey.to_id);
        if already_has_target {
            snapshot.projects.retain(|p| p.id != rekey.from_id);
            if let Some(path) = rekey.path.as_ref() {
                for p in &mut snapshot.projects {
                    if p.id == rekey.to_id {
                        p.path = path.clone();
                    }
                }
            }
        } else {
            for p in &mut snapshot.projects {
                if p.id == rekey.from_id {
                    p.id = rekey.to_id.clone();
                    if let Some(path) = rekey.path.as_ref() {
                        p.path = path.clone();
                    }
                }
            }
        }
        sort_projects(&mut snapshot.projects);
    }

    for session in &mut snapshot.sessions {
        if session.project_id.as_deref() == Some(rekey.from_id.as_str()) {
            session.project_id = Some(rekey.to_id.clone());
        }
        if let Some(scope) = session.scope.as_mut()
            && let Some(obj) = scope.as_object_mut()
            && obj.get("projectId").and_then(Value::as_str) == Some(rekey.from_id.as_str())
        {
            obj.insert("projectId".to_string(), Value::String(rekey.to_id.clone()));
        }
    }

    if let Some(moved) = snapshot.archived_session_counts.remove(&rekey.from_id) {
        let combined = snapshot
            .archived_session_counts
            .get(&rekey.to_id)
            .copied()
            .unwrap_or(0)
            + moved;
        if combined > 0 {
            snapshot
                .archived_session_counts
                .insert(rekey.to_id.clone(), combined);
        }
    }

    for item in &mut snapshot.inbox {
        if item.project_id.as_deref() == Some(rekey.from_id.as_str()) {
            item.project_id = Some(rekey.to_id.clone());
        }
    }
    true
}

#[derive(Deserialize)]
struct InboxItemPayload {
    item: InboxItem,
}

fn apply_inbox_upsert(snapshot: &mut Snapshot, payload: &Value) -> bool {
    let Ok(parsed) = serde_json::from_value::<InboxItemPayload>(payload.clone()) else {
        return false;
    };
    upsert_by_id(&mut snapshot.inbox, parsed.item, |i| i.id.as_str());
    true
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionRequestRespondedPayload {
    session_id: String,
    request_id: String,
    #[serde(default)]
    inbox_id: Option<String>,
    #[serde(default)]
    response: Option<Value>,
}

fn apply_session_request_responded(snapshot: &mut Snapshot, payload: &Value) -> bool {
    let Ok(parsed) = serde_json::from_value::<SessionRequestRespondedPayload>(payload.clone())
    else {
        return false;
    };
    let next_status = match parsed
        .response
        .as_ref()
        .and_then(|v| v.get("kind"))
        .and_then(Value::as_str)
    {
        Some("cancel") => crate::inbox::InboxItemStatus::Dismissed,
        Some("approval")
            if parsed
                .response
                .as_ref()
                .and_then(|v| v.get("decision"))
                .and_then(Value::as_str)
                == Some("deny") =>
        {
            crate::inbox::InboxItemStatus::Dismissed
        }
        _ => crate::inbox::InboxItemStatus::Resolved,
    };
    let mut updated = false;
    for item in &mut snapshot.inbox {
        if item.is_af_managed() || item.status != crate::inbox::InboxItemStatus::Open {
            continue;
        }
        let id_matches = parsed
            .inbox_id
            .as_deref()
            .is_none_or(|expected| item.id == expected);
        if id_matches
            && item.session_id.as_deref() == Some(parsed.session_id.as_str())
            && item.request_id.as_deref() == Some(parsed.request_id.as_str())
        {
            item.status = next_status;
            if let Some(resp) = parsed.response.clone() {
                item.resolution = Some(resp);
            }
            updated = true;
        }
    }
    updated
}

fn apply_project_removed(snapshot: &mut Snapshot, payload: &Value) -> bool {
    let Some(project_id) = extract_project_id_from_payload(payload) else {
        return false;
    };
    remove_project_from_snapshot(snapshot, project_id);
    true
}

fn apply_projects_reordered(snapshot: &mut Snapshot, payload: &Value) -> bool {
    let Ok(parsed) = serde_json::from_value::<ProjectsReorderedPayload>(payload.clone()) else {
        return false;
    };
    if snapshot.af.is_some() {
        return true;
    }
    let positions: HashMap<&str, usize> = parsed
        .project_ids
        .iter()
        .enumerate()
        .map(|(idx, id)| (id.as_str(), idx))
        .collect();
    for project in &mut snapshot.projects {
        if let Some(&idx) = positions.get(project.id.as_str()) {
            project.sort_order = idx as u64;
        }
    }
    sort_projects(&mut snapshot.projects);
    true
}

fn autonomy_rank(raw: &str) -> Option<u8> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "read_only" | "readonly" | "read-only" => Some(0),
        "supervised" | "ask" | "ask_first" => Some(1),
        "auto" | "workspace" => Some(2),
        "full" | "full_access" | "autonomous" => Some(3),
        _ => None,
    }
}

fn cap_preserved_effective_autonomy(
    previous_effective: Option<&str>,
    next_autonomy: Option<&str>,
) -> Option<String> {
    let prev_eff = previous_effective?.trim();
    if prev_eff.is_empty() {
        return None;
    }
    let Some(next_raw) = next_autonomy.map(str::trim).filter(|s| !s.is_empty()) else {
        return Some(prev_eff.to_string());
    };
    let Some(next_rank) = autonomy_rank(next_raw) else {
        return Some("read_only".to_string());
    };
    let Some(prev_rank) = autonomy_rank(prev_eff) else {
        return Some("read_only".to_string());
    };
    if next_rank < prev_rank {
        Some(next_raw.to_string())
    } else {
        Some(prev_eff.to_string())
    }
}

fn apply_session_event(snapshot: &mut Snapshot, payload: &Value, created: bool) -> bool {
    let Ok(parsed) = serde_json::from_value::<SessionPayload>(payload.clone()) else {
        return false;
    };
    let session = parsed.session;
    let prev = snapshot
        .sessions
        .iter()
        .find(|s| s.id == session.id)
        .cloned();

    if prev.is_none() && !created && session.archived_at.is_some() {
        return true;
    }

    let was_archived = match prev.as_ref() {
        Some(existing) => existing.archived_at.is_some(),
        None => !created,
    };
    let is_archived = session.archived_at.is_some();
    let delta: i64 = i64::from(is_archived) - i64::from(was_archived);

    let archived_project_id = prev
        .as_ref()
        .and_then(|p| p.project_id.clone())
        .or_else(|| {
            parsed
                .original_project_id
                .as_ref()
                .filter(|orig| snapshot.archived_session_counts.contains_key(*orig))
                .cloned()
        })
        .or_else(|| session.project_id.clone());

    let has_limit_resume_key = payload
        .get("session")
        .and_then(Value::as_object)
        .is_some_and(|obj| obj.contains_key("limitResume"));
    let has_limit_notification_key = payload
        .get("session")
        .and_then(Value::as_object)
        .is_some_and(|obj| obj.contains_key("limitNotification"));
    let has_context_handoff_key = payload
        .get("session")
        .and_then(Value::as_object)
        .is_some_and(|obj| obj.contains_key("contextHandoff"));
    let mut next_session = session.clone();
    next_session.host_login_in_use = (next_session.account_id.is_none()
        && next_session.host_login_in_use == Some(true))
    .then_some(true);
    if !has_context_handoff_key
        && next_session.context_handoff.is_none()
        && let Some(existing) = prev.as_ref()
    {
        next_session.context_handoff = existing.context_handoff.clone();
    }
    if next_session.effective_autonomy.is_none()
        && let Some(existing) = prev.as_ref()
    {
        next_session.effective_autonomy = cap_preserved_effective_autonomy(
            existing.effective_autonomy.as_deref(),
            next_session.autonomy.as_deref(),
        );
    }
    if !has_limit_resume_key
        && next_session.limit_resume.is_none()
        && let Some(existing) = prev.as_ref()
    {
        next_session.limit_resume = existing.limit_resume.clone();
    }
    if !has_limit_notification_key
        && !has_limit_resume_key
        && next_session.limit_notification.is_none()
        && let Some(existing) = prev.as_ref()
    {
        next_session.limit_notification = existing.limit_notification.clone();
    }
    if parsed.original_project_id.is_some()
        && let Some(existing) = prev.as_ref()
        && existing.archived_at.is_some()
        && session.archived_at.is_some()
    {
        next_session.project_id = existing.project_id.clone();
    }

    if session.role != "orchestrator" {
        let count_project = if delta < 0 {
            archived_project_id.as_deref()
        } else {
            session.project_id.as_deref()
        };
        shift_archived_count(&mut snapshot.archived_session_counts, count_project, delta);
    }

    if next_session.role == "orchestrator"
        && next_session.archived_at.is_none()
        && let Some(role_sessions) = snapshot
            .role_sessions
            .as_mut()
            .and_then(Value::as_object_mut)
    {
        role_sessions.insert(
            "orchestrator".to_string(),
            Value::String(next_session.id.clone()),
        );
    }

    upsert_by_id(&mut snapshot.sessions, next_session, |s| s.id.as_str());
    true
}

fn apply_session_archived(snapshot: &mut Snapshot, raw: &RawEventEnvelope) -> bool {
    if raw.payload.get("session").is_some() {
        return apply_session_event(snapshot, &raw.payload, false);
    }
    let session_id = raw
        .payload
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            raw.session_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });
    let Some(session_id) = session_id else {
        return false;
    };
    let Some(existing) = snapshot.sessions.iter_mut().find(|s| s.id == session_id) else {
        return true;
    };
    if existing.archived_at.is_some() {
        existing.pinned_at = None;
        existing.host_login_in_use = None;
        return true;
    }
    let archived_at = raw
        .payload
        .get("archivedAt")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(raw.ts.as_str())
        .to_string();
    existing.archived_at = Some(archived_at);
    existing.pinned_at = None;
    existing.host_login_in_use = None;
    let role_is_orch = existing.role == "orchestrator";
    let project_id = existing.project_id.clone();
    if !role_is_orch {
        shift_archived_count(
            &mut snapshot.archived_session_counts,
            project_id.as_deref(),
            1,
        );
    }
    true
}

fn shift_archived_count(counts: &mut HashMap<String, u64>, project_id: Option<&str>, delta: i64) {
    let Some(project_id) = project_id else {
        return;
    };
    if delta == 0 || project_id.is_empty() {
        return;
    }
    let current = counts.get(project_id).copied().unwrap_or(0) as i64;
    let next = (current + delta).max(0) as u64;
    if next > 0 {
        counts.insert(project_id.to_string(), next);
    } else {
        counts.remove(project_id);
    }
}

fn apply_value_upsert(list: &mut Vec<Value>, payload: &Value, key: &str) -> bool {
    let Some(item) = payload.get(key) else {
        return false;
    };
    let Some(id) = item.get("id").and_then(Value::as_str) else {
        return false;
    };
    if let Some(existing) = list
        .iter_mut()
        .find(|v| v.get("id").and_then(Value::as_str) == Some(id))
    {
        *existing = item.clone();
    } else {
        list.push(item.clone());
    }
    true
}

fn apply_automation_deleted(snapshot: &mut Snapshot, payload: &Value) -> bool {
    let Ok(parsed) = serde_json::from_value::<AutomationDeletedPayload>(payload.clone()) else {
        return false;
    };
    snapshot
        .automations
        .retain(|a| a.get("id").and_then(Value::as_str) != Some(parsed.automation_id.as_str()));
    true
}

fn apply_settings_updated(snapshot: &mut Snapshot, payload: &Value) -> bool {
    let Ok(parsed) = serde_json::from_value::<SettingsPayload>(payload.clone()) else {
        return false;
    };
    snapshot.settings = parsed.settings;
    true
}

fn apply_host_mode_changed(snapshot: &mut Snapshot, payload: &Value) -> bool {
    let Some(mode_val) = payload.get("mode") else {
        return false;
    };
    let Ok(mode) = serde_json::from_value::<crate::types::HostMode>(mode_val.clone()) else {
        return false;
    };
    snapshot.host_mode = Some(mode);
    true
}

fn upsert_by_id<T>(list: &mut Vec<T>, item: T, id_of: impl Fn(&T) -> &str) {
    let target_id = id_of(&item);
    if let Some(existing) = list.iter_mut().find(|entry| id_of(entry) == target_id) {
        *existing = item;
    } else {
        list.push(item);
    }
}

#[cfg(test)]
mod pin_archive_tests {
    use super::*;

    #[test]
    fn minimal_session_archived_event_clears_pinned_at() {
        let mut snap: Snapshot = serde_json::from_value(serde_json::json!({
            "seq": 1,
            "runner": { "state": "connected" }
        }))
        .expect("snapshot");
        let session: Session = serde_json::from_value(serde_json::json!({
            "id": "s-pin",
            "status": "idle",
            "pinnedAt": "2026-12-28T10:00:00Z"
        }))
        .expect("session");
        snap.sessions.push(session);
        let ev = RawEventEnvelope {
            seq: 2,
            session_id: Some("s-pin".to_string()),
            event_type: "session.archived".to_string(),
            payload: serde_json::json!({ "sessionId": "s-pin" }),
            ts: "2026-12-28T11:00:00Z".to_string(),
        };
        assert!(apply_session_archived(&mut snap, &ev));
        assert!(snap.sessions[0].archived_at.is_some());
        assert!(snap.sessions[0].pinned_at.is_none());
    }
}
