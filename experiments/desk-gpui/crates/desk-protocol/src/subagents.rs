use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::transcript::{Item, ItemStatus, SessionSnapshot, SubagentStats, Thread, TurnStatus};
use crate::types::LiveStreamSupport;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SubagentAutonomyLevel {
    ReadOnly = 0,
    Supervised = 1,
    Full = 2,
}

impl SubagentAutonomyLevel {
    pub fn from_raw(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "full" | "yolo" | "auto" => Self::Full,
            "supervised" | "ask" | "confirm" | "workspace_write" | "standard" => Self::Supervised,
            _ => Self::ReadOnly,
        }
    }
}

pub const fn clamp_child_autonomy(
    parent: SubagentAutonomyLevel,
    requested: SubagentAutonomyLevel,
) -> SubagentAutonomyLevel {
    if (requested as u8) <= (parent as u8) {
        requested
    } else {
        parent
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubagentControlCapability {
    ObservationOnly,
    IndividuallyControllable { control_id: String },
}

impl SubagentControlCapability {
    pub fn control_id(&self) -> Option<&str> {
        match self {
            Self::ObservationOnly => None,
            Self::IndividuallyControllable { control_id } => Some(control_id.as_str()),
        }
    }

    pub fn is_observation_only(&self) -> bool {
        matches!(self, Self::ObservationOnly)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentStopContext {
    pub session_id: String,
    pub parent_thread_id: String,
    pub parent_autonomy: SubagentAutonomyLevel,
    pub is_read_only_client: bool,
    pub auth_revoked: bool,
    pub connected: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubagentStopDenial {
    ObservationOnly,
    WrongSession,
    WrongParentThread,
    ChildNotFound,
    ChildNotRunning(ItemStatus),
    ReadOnly,
    AuthRevoked,
    Offline,
    AlreadyStopping,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentStopPlan {
    pub session_id: String,
    pub item_id: String,
    pub control_id: String,
    pub child_thread_id: String,
    pub parent_thread_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentChildToolSummary {
    pub item_id: String,
    pub tool_name: String,
    pub status: ItemStatus,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentReturnBreadcrumb {
    pub session_id: String,
    pub parent_thread_id: String,
    pub parent_title: String,
    pub child_thread_id: String,
    pub child_title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentChildProjection {
    pub item_id: String,
    pub turn_id: String,
    pub session_id: String,
    pub parent_thread_id: String,
    pub child_thread_id: String,
    pub title: String,
    pub agent_type: Option<String>,
    pub status: ItemStatus,
    pub unconfirmed: bool,
    pub summary: Option<String>,
    pub stats: Option<SubagentStats>,
    pub control: SubagentControlCapability,
    pub tool_calls: Vec<SubagentChildToolSummary>,
    pub latest_activity: Option<String>,
    pub autonomy: SubagentAutonomyLevel,
}

impl SubagentChildProjection {
    pub fn evaluate_stop(
        &self,
        ctx: &SubagentStopContext,
    ) -> Result<SubagentStopPlan, SubagentStopDenial> {
        if self.session_id != ctx.session_id {
            return Err(SubagentStopDenial::WrongSession);
        }
        if self.parent_thread_id != ctx.parent_thread_id {
            return Err(SubagentStopDenial::WrongParentThread);
        }
        if ctx.auth_revoked {
            return Err(SubagentStopDenial::AuthRevoked);
        }
        if !ctx.connected {
            return Err(SubagentStopDenial::Offline);
        }
        if ctx.is_read_only_client || ctx.parent_autonomy == SubagentAutonomyLevel::ReadOnly {
            return Err(SubagentStopDenial::ReadOnly);
        }
        if self.unconfirmed {
            return Err(SubagentStopDenial::ChildNotRunning(ItemStatus::Unknown));
        }
        if self.status != ItemStatus::InProgress {
            return Err(SubagentStopDenial::ChildNotRunning(self.status));
        }
        let Some(control_id) = self.control.control_id() else {
            return Err(SubagentStopDenial::ObservationOnly);
        };
        let control_id = control_id.trim();
        if control_id.is_empty() || control_id == self.session_id.trim() {
            return Err(SubagentStopDenial::ObservationOnly);
        }
        Ok(SubagentStopPlan {
            session_id: self.session_id.clone(),
            item_id: self.item_id.clone(),
            control_id: control_id.to_string(),
            child_thread_id: self.child_thread_id.clone(),
            parent_thread_id: self.parent_thread_id.clone(),
        })
    }

    pub fn shows_stop_control(&self, ctx: &SubagentStopContext) -> bool {
        self.evaluate_stop(ctx).is_ok()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentParentProjection {
    pub session_id: String,
    pub parent_title: String,
    pub root_thread_id: String,
    snapshot_seq: u64,
    pub provider_support: LiveStreamSupport,
    pub parent_autonomy: SubagentAutonomyLevel,
    pub parent_tool_calls: Vec<SubagentChildToolSummary>,
    pub parent_final_result: Option<String>,
    pub children: Vec<SubagentChildProjection>,
    child_entries: Vec<SubagentChildProjection>,
}

fn clean_non_empty(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn summarize_tool_call(
    tool_name: &str,
    title: Option<&str>,
    command: Option<&str>,
    path: Option<&str>,
) -> String {
    if let Some(t) = clean_non_empty(title) {
        return t;
    }
    if let Some(c) = clean_non_empty(command) {
        return c;
    }
    if let Some(p) = clean_non_empty(path) {
        return p;
    }
    clean_non_empty(Some(tool_name)).unwrap_or_else(|| "도구".to_string())
}

fn resolve_non_cyclic_parent(
    child_thread_id: &str,
    declared_parent: Option<&str>,
    fallback_parent: &str,
    threads_by_id: &HashMap<&str, &Thread>,
) -> String {
    let candidate = declared_parent
        .map(str::trim)
        .filter(|p| !p.is_empty() && *p != child_thread_id)
        .unwrap_or(fallback_parent);
    let mut visited = HashSet::new();
    visited.insert(child_thread_id);
    let mut cursor = candidate;
    loop {
        if !visited.insert(cursor) {
            return fallback_parent.to_string();
        }
        let Some(thread) = threads_by_id.get(cursor) else {
            break;
        };
        match thread
            .parent_thread_id
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
        {
            Some(next) => cursor = next,
            None => break,
        }
    }
    candidate.to_string()
}

impl SubagentParentProjection {
    pub fn from_snapshot(
        snapshot: &SessionSnapshot,
        provider_support: LiveStreamSupport,
        parent_autonomy: SubagentAutonomyLevel,
    ) -> Self {
        let session_id = snapshot.session.id.clone();
        let parent_title = clean_non_empty(snapshot.session.title.as_deref())
            .or_else(|| clean_non_empty(Some(snapshot.session.purpose.as_str())))
            .unwrap_or_else(|| "부모 대화".to_string());

        let threads_by_id: HashMap<&str, &Thread> = snapshot
            .threads
            .iter()
            .filter(|t| t.session_id == session_id)
            .map(|t| (t.id.as_str(), t))
            .collect();

        let turn_status_by_id: HashMap<&str, TurnStatus> = snapshot
            .turns
            .iter()
            .filter(|t| t.session_id == session_id)
            .map(|t| (t.id.as_str(), t.status))
            .collect();

        let root_thread_id = snapshot
            .threads
            .iter()
            .find(|t| {
                t.session_id == session_id
                    && t.parent_thread_id
                        .as_deref()
                        .map(str::trim)
                        .is_none_or(str::is_empty)
            })
            .map(|t| t.id.clone())
            .or_else(|| {
                snapshot
                    .items
                    .iter()
                    .find(|rec| rec.session_id == session_id)
                    .map(|rec| rec.thread_id.clone())
            })
            .unwrap_or_default();

        let mut tools_by_thread: HashMap<String, Vec<SubagentChildToolSummary>> = HashMap::new();
        let mut latest_text_by_thread: HashMap<String, String> = HashMap::new();
        let mut parent_final_result: Option<String> = None;

        for rec in &snapshot.items {
            if rec.session_id != session_id {
                continue;
            }
            match &rec.item {
                Item::ToolCall(tc) => {
                    let summary = summarize_tool_call(
                        &tc.tool_name,
                        tc.title.as_deref(),
                        tc.command.as_deref(),
                        tc.path.as_deref(),
                    );
                    tools_by_thread
                        .entry(rec.thread_id.clone())
                        .or_default()
                        .push(SubagentChildToolSummary {
                            item_id: tc.id.clone(),
                            tool_name: tc.tool_name.clone(),
                            status: tc.status,
                            summary: summary.clone(),
                        });
                    latest_text_by_thread.insert(rec.thread_id.clone(), summary);
                }
                Item::AssistantMessage(msg) => {
                    if let Some(trimmed) = clean_non_empty(Some(&msg.text)) {
                        if rec.thread_id == root_thread_id {
                            parent_final_result = Some(trimmed.clone());
                        }
                        latest_text_by_thread.insert(rec.thread_id.clone(), trimmed);
                    }
                }
                _ => {}
            }
        }

        let parent_tool_calls = tools_by_thread.remove(&root_thread_id).unwrap_or_default();

        let mut children: Vec<SubagentChildProjection> = Vec::new();
        let mut child_entries: Vec<SubagentChildProjection> = Vec::new();
        let mut seen_child_ids: HashMap<String, usize> = HashMap::new();

        for rec in &snapshot.items {
            if rec.session_id != session_id {
                continue;
            }
            let Some(sub) = rec.item.as_subagent() else {
                continue;
            };
            let thread_meta = threads_by_id.get(sub.child_thread_id.as_str()).copied();
            let resolved_parent = resolve_non_cyclic_parent(
                &sub.child_thread_id,
                thread_meta
                    .and_then(|t| t.parent_thread_id.as_deref())
                    .or(Some(rec.thread_id.as_str())),
                &root_thread_id,
                &threads_by_id,
            );
            let title = clean_non_empty(sub.description.as_deref())
                .or_else(|| thread_meta.and_then(|t| clean_non_empty(t.title.as_deref())))
                .or_else(|| clean_non_empty(sub.agent_type.as_deref()))
                .unwrap_or_else(|| "하위 작업".to_string());
            let agent_type = clean_non_empty(sub.agent_type.as_deref())
                .or_else(|| thread_meta.and_then(|t| clean_non_empty(t.agent_type.as_deref())));
            let control = match (sub.controllable, clean_non_empty(sub.control_id.as_deref())) {
                (Some(true), Some(control_id)) => {
                    SubagentControlCapability::IndividuallyControllable { control_id }
                }
                _ => SubagentControlCapability::ObservationOnly,
            };
            let child_tools = tools_by_thread
                .get(&sub.child_thread_id)
                .cloned()
                .unwrap_or_default();
            let latest_activity = clean_non_empty(sub.summary.as_deref())
                .or_else(|| latest_text_by_thread.get(&sub.child_thread_id).cloned());
            let child_autonomy =
                clamp_child_autonomy(parent_autonomy, SubagentAutonomyLevel::ReadOnly);
            let parent_turn_ended = turn_status_by_id
                .get(rec.turn_id.as_str())
                .is_some_and(|st| {
                    matches!(
                        st,
                        TurnStatus::Completed | TurnStatus::Failed | TurnStatus::Interrupted
                    )
                });
            let unconfirmed = sub.unconfirmed == Some(true)
                || (sub.status == ItemStatus::InProgress && parent_turn_ended);

            let projection = SubagentChildProjection {
                item_id: sub.id,
                turn_id: rec.turn_id.clone(),
                session_id: session_id.clone(),
                parent_thread_id: resolved_parent,
                child_thread_id: sub.child_thread_id.clone(),
                title,
                agent_type,
                status: sub.status,
                unconfirmed,
                summary: clean_non_empty(sub.summary.as_deref()),
                stats: sub.stats,
                control,
                tool_calls: child_tools,
                latest_activity,
                autonomy: child_autonomy,
            };

            child_entries.push(projection.clone());
            if let Some(&existing_ix) = seen_child_ids.get(&sub.child_thread_id) {
                children[existing_ix] = projection;
            } else {
                let ix = children.len();
                seen_child_ids.insert(sub.child_thread_id, ix);
                children.push(projection);
            }
        }

        Self {
            session_id,
            parent_title,
            root_thread_id,
            snapshot_seq: snapshot.seq,
            provider_support,
            parent_autonomy,
            parent_tool_calls,
            parent_final_result,
            children,
            child_entries,
        }
        .validated_controls()
    }

    fn validated_controls(mut self) -> Self {
        let mut targets = HashMap::new();
        for target in self.children.iter().filter_map(|c| c.control.control_id()) {
            *targets.entry(target.trim().to_owned()).or_insert(0usize) += 1;
        }
        for child in self
            .children
            .iter_mut()
            .chain(self.child_entries.iter_mut())
        {
            if let Some(target) = child.control.control_id() {
                let target = target.trim();
                if target.is_empty()
                    || target == self.session_id.trim()
                    || targets.get(target) != Some(&1)
                {
                    child.control = SubagentControlCapability::ObservationOnly;
                }
            }
        }
        self
    }

    pub fn child(&self, child_thread_id: &str) -> Option<&SubagentChildProjection> {
        self.children
            .iter()
            .find(|c| c.child_thread_id == child_thread_id)
    }

    pub fn child_by_item_id(&self, item_id: &str) -> Option<&SubagentChildProjection> {
        let wanted = item_id.trim();
        if wanted.is_empty() {
            return None;
        }
        self.child_entries
            .iter()
            .rev()
            .find(|c| c.item_id == wanted)
    }

    pub fn child_for_target(
        &self,
        item_id: Option<&str>,
        turn_id: Option<&str>,
        child_thread_id: &str,
    ) -> Option<&SubagentChildProjection> {
        if let Some(wanted_item) = item_id.map(str::trim).filter(|s| !s.is_empty())
            && let Some(found) = self.child_by_item_id(wanted_item)
        {
            return Some(found);
        }
        if let Some(wanted_turn) = turn_id.map(str::trim).filter(|s| !s.is_empty())
            && let Some(found) = self
                .child_entries
                .iter()
                .rev()
                .find(|c| c.child_thread_id == child_thread_id && c.turn_id == wanted_turn)
        {
            return Some(found);
        }
        self.child(child_thread_id)
    }

    pub fn running_children_count(&self) -> usize {
        self.children
            .iter()
            .filter(|c| c.status == ItemStatus::InProgress)
            .count()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentControlCoordinator {
    projection: SubagentParentProjection,
    active_child_thread_id: Option<String>,
    active_child_item_id: Option<String>,
    pending_stop_children: HashMap<String, Arc<SubagentStopPlan>>,
    side_effect_count: usize,
    connected: bool,
    expired_controls: HashSet<String>,
}

impl SubagentControlCoordinator {
    pub fn from_snapshot(
        snapshot: &SessionSnapshot,
        provider_support: LiveStreamSupport,
        parent_autonomy: SubagentAutonomyLevel,
    ) -> Self {
        Self {
            projection: SubagentParentProjection::from_snapshot(
                snapshot,
                provider_support,
                parent_autonomy,
            ),
            active_child_thread_id: None,
            active_child_item_id: None,
            pending_stop_children: HashMap::new(),
            side_effect_count: 0,
            connected: true,
            expired_controls: HashSet::new(),
        }
    }

    pub fn from_projection(projection: SubagentParentProjection) -> Self {
        Self {
            projection: projection.validated_controls(),
            active_child_thread_id: None,
            active_child_item_id: None,
            pending_stop_children: HashMap::new(),
            side_effect_count: 0,
            connected: true,
            expired_controls: HashSet::new(),
        }
    }

    pub fn set_provider_support(&mut self, provider_support: LiveStreamSupport) {
        self.projection.provider_support = provider_support;
    }

    pub fn set_connected(&mut self, connected: bool) {
        if !connected {
            for child in &mut self.projection.children {
                if let Some(id) = child.control.control_id() {
                    self.expired_controls.insert(id.trim().to_owned());
                    child.control = SubagentControlCapability::ObservationOnly;
                }
            }
            self.pending_stop_children.clear();
            self.projection.snapshot_seq = 0;
        }
        self.connected = connected;
    }

    pub fn projection(&self) -> &SubagentParentProjection {
        &self.projection
    }

    pub fn side_effect_count(&self) -> usize {
        self.side_effect_count
    }

    pub fn is_stopping(&self, child_thread_id: &str) -> bool {
        self.pending_stop_children.contains_key(child_thread_id)
    }

    pub fn is_connected(&self) -> bool {
        self.connected
    }

    pub fn open_child(&mut self, child_thread_id: &str) -> Option<SubagentReturnBreadcrumb> {
        let child = self.projection.child(child_thread_id)?;
        self.active_child_thread_id = Some(child.child_thread_id.clone());
        self.active_child_item_id = None;
        Some(SubagentReturnBreadcrumb {
            session_id: child.session_id.clone(),
            parent_thread_id: child.parent_thread_id.clone(),
            parent_title: self.projection.parent_title.clone(),
            child_thread_id: child.child_thread_id.clone(),
            child_title: child.title.clone(),
        })
    }

    pub fn open_child_target(
        &mut self,
        item_id: Option<&str>,
        turn_id: Option<&str>,
        child_thread_id: &str,
    ) -> Option<SubagentReturnBreadcrumb> {
        let child = self
            .projection
            .child_for_target(item_id, turn_id, child_thread_id)?;
        self.active_child_thread_id = Some(child.child_thread_id.clone());
        let pinned_specific = item_id.is_some_and(|s| !s.trim().is_empty())
            || turn_id.is_some_and(|s| !s.trim().is_empty());
        self.active_child_item_id = pinned_specific.then(|| child.item_id.clone());
        Some(SubagentReturnBreadcrumb {
            session_id: child.session_id.clone(),
            parent_thread_id: child.parent_thread_id.clone(),
            parent_title: self.projection.parent_title.clone(),
            child_thread_id: child.child_thread_id.clone(),
            child_title: child.title.clone(),
        })
    }

    pub fn active_child(&self) -> Option<&SubagentChildProjection> {
        if let Some(active_item) = self.active_child_item_id.as_deref()
            && let Some(found) = self.projection.child_by_item_id(active_item)
        {
            return Some(found);
        }
        let active_id = self.active_child_thread_id.as_deref()?;
        self.projection.child(active_id)
    }

    pub fn active_return_breadcrumb(&self) -> Option<SubagentReturnBreadcrumb> {
        let child = self.active_child()?;
        Some(SubagentReturnBreadcrumb {
            session_id: child.session_id.clone(),
            parent_thread_id: child.parent_thread_id.clone(),
            parent_title: self.projection.parent_title.clone(),
            child_thread_id: child.child_thread_id.clone(),
            child_title: child.title.clone(),
        })
    }

    pub fn return_to_parent(&mut self) {
        self.active_child_thread_id = None;
        self.active_child_item_id = None;
    }

    pub fn request_stop_child(
        &mut self,
        child_thread_id: &str,
        ctx: &SubagentStopContext,
    ) -> Result<Arc<SubagentStopPlan>, SubagentStopDenial> {
        if !self.connected || !ctx.connected {
            return Err(SubagentStopDenial::Offline);
        }
        if self.pending_stop_children.contains_key(child_thread_id) {
            return Err(SubagentStopDenial::AlreadyStopping);
        }
        let Some(child) = self.projection.child(child_thread_id) else {
            return Err(SubagentStopDenial::ChildNotFound);
        };
        let plan = Arc::new(child.evaluate_stop(ctx)?);
        self.pending_stop_children
            .insert(plan.child_thread_id.clone(), plan.clone());
        self.side_effect_count = self.side_effect_count.saturating_add(1);
        Ok(plan)
    }

    pub fn stop_failed(&mut self, plan: &Arc<SubagentStopPlan>) -> bool {
        let Some(current) = self.pending_stop_children.get(&plan.child_thread_id) else {
            return false;
        };
        if !Arc::ptr_eq(current, plan) {
            return false;
        }
        self.pending_stop_children.remove(&plan.child_thread_id);
        true
    }

    pub fn invalidate_sent_control(&mut self, plan: &Arc<SubagentStopPlan>) -> bool {
        if self.projection.session_id != plan.session_id {
            return false;
        }
        self.expired_controls
            .insert(plan.control_id.trim().to_owned());
        if !self.stop_failed(plan) {
            return false;
        }
        if let Some(child) = self.projection.children.iter_mut().find(|child| {
            child.item_id == plan.item_id
                && child.child_thread_id == plan.child_thread_id
                && child.control.control_id().map(str::trim) == Some(plan.control_id.trim())
        }) {
            child.control = SubagentControlCapability::ObservationOnly;
        }
        true
    }

    pub fn on_disconnected(&mut self) {
        self.set_connected(false);
    }

    pub fn reconcile_snapshot(
        &mut self,
        snapshot: &SessionSnapshot,
        provider_support: LiveStreamSupport,
        parent_autonomy: SubagentAutonomyLevel,
    ) {
        self.reconcile_projection(SubagentParentProjection::from_snapshot(
            snapshot,
            provider_support,
            parent_autonomy,
        ));
    }

    pub fn reconcile_projection(&mut self, next: SubagentParentProjection) {
        let mut next = next.validated_controls();
        let prev_session = self.projection.session_id.clone();
        if next.session_id != prev_session {
            self.expired_controls.clear();
            self.active_child_thread_id = None;
            self.active_child_item_id = None;
            self.pending_stop_children.clear();
        } else {
            if next.snapshot_seq < self.projection.snapshot_seq {
                return;
            }
            if let Some(active_item) = self.active_child_item_id.as_deref()
                && next.child_by_item_id(active_item).is_none()
            {
                self.active_child_item_id = None;
                self.active_child_thread_id = None;
            }
            let by_id: HashMap<_, _> = next
                .children
                .iter()
                .map(|child| (child.child_thread_id.as_str(), child))
                .collect();
            for previous in &self.projection.children {
                let id = previous.child_thread_id.as_str();
                let same_item = by_id.get(id).filter(|child| {
                    child.parent_thread_id == previous.parent_thread_id
                        && child.item_id == previous.item_id
                });
                if same_item.is_none()
                    && self.active_child_item_id.is_none()
                    && self.active_child_thread_id.as_deref() == Some(id)
                {
                    self.active_child_thread_id = None;
                }
                let Some(control) = previous.control.control_id().map(str::trim) else {
                    continue;
                };
                if !same_item.is_some_and(|child| {
                    child.status == ItemStatus::InProgress
                        && child.control.control_id().map(str::trim) == Some(control)
                }) {
                    self.expired_controls.insert(control.to_owned());
                    self.pending_stop_children.remove(id);
                }
            }
            for child in &mut next.children {
                if child
                    .control
                    .control_id()
                    .is_some_and(|id| self.expired_controls.contains(id.trim()))
                {
                    child.control = SubagentControlCapability::ObservationOnly;
                }
            }
        }
        self.projection = next;
    }

    pub fn on_reconnected(
        &mut self,
        snapshot: &SessionSnapshot,
        provider_support: LiveStreamSupport,
        parent_autonomy: SubagentAutonomyLevel,
    ) {
        self.connected = true;
        self.reconcile_snapshot(snapshot, provider_support, parent_autonomy);
    }

    pub fn close_and_reopen(
        &mut self,
        snapshot: &SessionSnapshot,
        provider_support: LiveStreamSupport,
        parent_autonomy: SubagentAutonomyLevel,
    ) {
        self.on_disconnected();
        self.connected = true;
        self.reconcile_snapshot(snapshot, provider_support, parent_autonomy);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::transcript::{AssistantMessageFields, ItemRecord, ToolCallItemFields, ToolKind};
    use crate::types::Session;

    fn make_session(id: &str, title: &str) -> Session {
        serde_json::from_value(json!({
            "id": id,
            "projectId": "proj-1",
            "provider": "claude",
            "role": "agent",
            "status": "running",
            "title": title,
            "autonomy": "supervised"
        }))
        .expect("parse test session")
    }

    fn make_thread(
        session_id: &str,
        id: &str,
        parent_thread_id: Option<&str>,
        title: &str,
    ) -> Thread {
        Thread {
            id: id.to_string(),
            session_id: session_id.to_string(),
            parent_thread_id: parent_thread_id.map(str::to_string),
            parent_item_id: parent_thread_id.map(|_| format!("sub-{id}")),
            title: Some(title.to_string()),
            agent_type: Some("research".to_string()),
            created_at: "2026-12-13T00:00:00Z".to_string(),
        }
    }

    fn make_subagent_record(
        session_id: &str,
        parent_thread_id: &str,
        child_thread_id: &str,
        status: &str,
        description: &str,
        summary: Option<&str>,
        control_id: Option<&str>,
    ) -> ItemRecord {
        let mut obj = json!({
            "id": format!("sub-{child_thread_id}"),
            "kind": "subagent",
            "status": status,
            "childThreadId": child_thread_id,
            "agentType": "research",
            "description": description,
            "stats": {
                "totalTokens": 1200,
                "toolUses": 3,
                "durationMs": 4500
            }
        });
        if let Some(sum) = summary {
            obj["summary"] = json!(sum);
        }
        if let Some(csid) = control_id {
            obj["controllable"] = json!(true);
            obj["controlId"] = json!(csid);
        }
        ItemRecord {
            session_id: session_id.to_string(),
            thread_id: parent_thread_id.to_string(),
            turn_id: "turn-1".to_string(),
            position: 1,
            item: serde_json::from_value(obj).expect("parse subagent item"),
            created_at: "2026-12-13T00:00:00Z".to_string(),
            updated_at: "2026-12-13T00:00:00Z".to_string(),
        }
    }

    fn make_tool_record(
        session_id: &str,
        thread_id: &str,
        item_id: &str,
        tool_name: &str,
        title: &str,
    ) -> ItemRecord {
        ItemRecord {
            session_id: session_id.to_string(),
            thread_id: thread_id.to_string(),
            turn_id: "turn-1".to_string(),
            position: 2,
            item: Item::ToolCall(Box::new(ToolCallItemFields {
                id: item_id.to_string(),
                status: ItemStatus::Completed,
                tool_name: tool_name.to_string(),
                tool_kind: ToolKind::Search,
                title: Some(title.to_string()),
                input: None,
                output: None,
                error: None,
                duration_ms: Some(120),
                command: None,
                cwd: None,
                exit_code: None,
                path: None,
                query: None,
                url: None,
                server: None,
                tool: None,
                action: None,
                changes: None,
            })),
            created_at: "2026-12-13T00:00:00Z".to_string(),
            updated_at: "2026-12-13T00:00:00Z".to_string(),
        }
    }

    fn make_assistant_record(
        session_id: &str,
        thread_id: &str,
        item_id: &str,
        text: &str,
    ) -> ItemRecord {
        ItemRecord {
            session_id: session_id.to_string(),
            thread_id: thread_id.to_string(),
            turn_id: "turn-1".to_string(),
            position: 3,
            item: Item::AssistantMessage(AssistantMessageFields {
                id: item_id.to_string(),
                status: ItemStatus::Completed,
                text: text.to_string(),
                file_evidence: None,
                genui_blocks: Vec::new(),
            }),
            created_at: "2026-12-13T00:00:00Z".to_string(),
            updated_at: "2026-12-13T00:00:00Z".to_string(),
        }
    }

    fn base_ctx(session_id: &str, parent_thread_id: &str) -> SubagentStopContext {
        SubagentStopContext {
            session_id: session_id.to_string(),
            parent_thread_id: parent_thread_id.to_string(),
            parent_autonomy: SubagentAutonomyLevel::Supervised,
            is_read_only_client: false,
            auth_revoked: false,
            connected: true,
        }
    }

    #[test]
    fn subagent_parent_and_ambiguous_stop_targets_are_observation_only() {
        let snapshot = SessionSnapshot {
            seq: 1,
            session: make_session("parent", "부모"),
            project_archived: false,
            threads: vec![make_thread("parent", "root", None, "부모")],
            turns: Vec::new(),
            items: [
                ("a", " parent "),
                ("b", "shared"),
                ("c", " shared "),
                ("d", "child-d"),
                ("e", "child-e"),
            ]
            .into_iter()
            .map(|(child, target)| {
                make_subagent_record(
                    "parent",
                    "root",
                    child,
                    "in_progress",
                    child,
                    None,
                    Some(target),
                )
            })
            .collect(),
            work_items: Vec::new(),
            earlier_turns: 0,
            has_more_turns: None,
            focused: None,
        };
        let mut coord = SubagentControlCoordinator::from_snapshot(
            &snapshot,
            LiveStreamSupport::Supported,
            SubagentAutonomyLevel::Supervised,
        );
        let ctx = base_ctx("parent", "root");
        for id in ["a", "b", "c"] {
            assert!(
                coord
                    .projection()
                    .child(id)
                    .unwrap()
                    .control
                    .is_observation_only()
            );
            assert_eq!(
                coord.request_stop_child(id, &ctx),
                Err(SubagentStopDenial::ObservationOnly)
            );
        }
        assert_eq!(coord.side_effect_count(), 0);
        let d = coord.request_stop_child("d", &ctx).unwrap();
        let e = coord.request_stop_child("e", &ctx).unwrap();
        assert!(coord.stop_failed(&d));
        assert!(coord.is_stopping("e"));
        let retry = coord.request_stop_child("d", &ctx).unwrap();
        assert!(!coord.stop_failed(&d));
        assert!(coord.is_stopping("d"));
        assert!(coord.stop_failed(&retry));
        assert!(coord.stop_failed(&e));
        let old = coord.request_stop_child("e", &ctx).unwrap();
        let mut refreshed = coord.projection().clone();
        let child = refreshed
            .children
            .iter_mut()
            .find(|c| c.child_thread_id == "e")
            .unwrap();
        child.control = SubagentControlCapability::IndividuallyControllable {
            control_id: " child-e ".to_string(),
        };
        coord.reconcile_projection(refreshed);
        assert!(coord.is_stopping("e"));
        assert_eq!(
            coord.request_stop_child("e", &ctx),
            Err(SubagentStopDenial::AlreadyStopping)
        );
        coord.on_disconnected();
        assert!(!coord.is_stopping("e"));
        coord.on_reconnected(
            &snapshot,
            LiveStreamSupport::Supported,
            SubagentAutonomyLevel::Supervised,
        );
        assert_eq!(
            coord.request_stop_child("e", &ctx),
            Err(SubagentStopDenial::ObservationOnly)
        );
        let mut current = snapshot.clone();
        current.items[4] = make_subagent_record(
            "parent",
            "root",
            "e",
            "in_progress",
            "e",
            None,
            Some("fresh-e"),
        );
        coord.reconcile_snapshot(
            &current,
            LiveStreamSupport::Supported,
            SubagentAutonomyLevel::Supervised,
        );
        let pending = coord.request_stop_child("e", &ctx).unwrap();
        assert!(!coord.stop_failed(&old));
        assert!(coord.invalidate_sent_control(&pending));
        coord.reconcile_snapshot(
            &current,
            LiveStreamSupport::Supported,
            SubagentAutonomyLevel::Supervised,
        );
        assert_eq!(
            coord.request_stop_child("e", &ctx),
            Err(SubagentStopDenial::ObservationOnly)
        );
        coord.close_and_reopen(
            &snapshot,
            LiveStreamSupport::Supported,
            SubagentAutonomyLevel::Supervised,
        );
        assert!(!coord.stop_failed(&pending));
        assert_eq!(
            coord.request_stop_child("e", &ctx),
            Err(SubagentStopDenial::ObservationOnly)
        );
    }

    #[test]
    fn subagent_delayed_stop_error_retires_only_the_original_control() {
        let snapshot = |seq, control: &str| SessionSnapshot {
            seq,
            session: make_session("parent", "parent"),
            project_archived: false,
            threads: vec![make_thread("parent", "root", None, "root")],
            turns: Vec::new(),
            items: vec![make_subagent_record(
                "parent",
                "root",
                "child",
                "in_progress",
                "child",
                None,
                Some(control),
            )],
            work_items: Vec::new(),
            earlier_turns: 0,
            has_more_turns: None,
            focused: None,
        };
        let projection = |seq, control: &str| {
            SubagentParentProjection::from_snapshot(
                &snapshot(seq, control),
                LiveStreamSupport::Supported,
                SubagentAutonomyLevel::Supervised,
            )
        };
        let ctx = base_ctx("parent", "root");
        let mut coord = SubagentControlCoordinator::from_projection(projection(1, "first"));
        let previous = coord.request_stop_child("child", &ctx).unwrap();
        coord.reconcile_projection(projection(2, "second"));
        assert!(!coord.invalidate_sent_control(&previous));
        coord.reconcile_projection(projection(1, "first"));
        let current = coord.request_stop_child("child", &ctx).unwrap();
        assert_eq!(current.control_id, "second");
        assert!(!coord.invalidate_sent_control(&previous));
        assert!(coord.is_stopping("child"));
        coord.reconcile_projection(projection(3, "first"));
        assert_eq!(
            coord.request_stop_child("child", &ctx),
            Err(SubagentStopDenial::ObservationOnly)
        );
        assert_eq!(coord.side_effect_count(), 2);
    }

    #[test]
    fn subagent_reused_child_rejects_the_previous_items_control_immediately() {
        let snapshot = SessionSnapshot {
            seq: 1,
            session: make_session("parent", "parent"),
            project_archived: false,
            threads: vec![make_thread("parent", "root", None, "root")],
            turns: Vec::new(),
            items: ["child", "sibling"]
                .map(|id| {
                    make_subagent_record("parent", "root", id, "in_progress", id, None, Some(id))
                })
                .into(),
            work_items: Vec::new(),
            earlier_turns: 0,
            has_more_turns: None,
            focused: None,
        };
        let mut coord = SubagentControlCoordinator::from_snapshot(
            &snapshot,
            LiveStreamSupport::Supported,
            SubagentAutonomyLevel::Supervised,
        );
        let ctx = base_ctx("parent", "root");
        coord.open_child("child").unwrap();
        let mut idle = coord.clone();
        let first = coord.request_stop_child("child", &ctx).unwrap();
        let mut replacement = coord.projection().clone();
        replacement.snapshot_seq += 1;
        replacement.children[0].item_id = "new-item".into();
        idle.reconcile_projection(replacement.clone());
        assert!(idle.active_return_breadcrumb().is_none());
        assert_eq!(
            idle.request_stop_child("child", &ctx),
            Err(SubagentStopDenial::ObservationOnly)
        );
        assert_eq!(idle.side_effect_count(), 0);
        coord.reconcile_projection(replacement.clone());
        assert!(!coord.is_stopping("child"));
        assert_eq!(
            coord.request_stop_child("child", &ctx),
            Err(SubagentStopDenial::ObservationOnly)
        );
        assert_eq!(coord.side_effect_count(), 1);
        assert!(
            coord
                .projection()
                .child("sibling")
                .unwrap()
                .shows_stop_control(&ctx)
        );
        replacement.snapshot_seq += 1;
        replacement.children[0].control = SubagentControlCapability::IndividuallyControllable {
            control_id: "fresh".into(),
        };
        coord.reconcile_projection(replacement);
        assert!(!coord.invalidate_sent_control(&first));
        let next = coord.request_stop_child("child", &ctx).unwrap();
        assert_eq!(next.control_id, "fresh");
        assert_eq!(next.item_id, "new-item");
        assert_eq!(coord.side_effect_count(), 2);
    }

    #[test]
    fn subagent_replay_preserves_activity_without_exposing_the_live_control() {
        let item = make_subagent_record(
            "parent",
            "root",
            "child",
            "in_progress",
            "description",
            None,
            Some("opaque"),
        );
        assert_eq!(
            item.item.as_subagent().unwrap().control_id.as_deref(),
            Some("opaque")
        );
        let saved = serde_json::to_value(&item).unwrap();
        let body = &saved["item"]["Other"];
        assert_eq!(body["childThreadId"], "child");
        assert_eq!(body["description"], "description");
        assert!(body.get("controlId").is_none());
        assert!(body.get("controllable").is_none());
        let raw = Item::Other(json!({
            "kind": " SUBAGENT ",
            "control_id": "stale",
            "control_session_id": "legacy",
            "controlSessionId": "legacy",
            "description": "activity"
        }));
        let saved = serde_json::to_value(raw).unwrap();
        assert_eq!(
            saved["Other"],
            json!({"kind":" SUBAGENT ","description":"activity"})
        );
    }

    #[test]
    fn subagent_parent_cycle_is_detected_without_child_metadata() {
        let parent = make_thread("parent", "peer", Some("missing"), "형제");
        let threads = HashMap::from([("peer", &parent)]);
        assert_eq!(
            resolve_non_cyclic_parent("missing", Some("peer"), "root", &threads),
            "root"
        );
    }

    #[test]
    fn stopping_one_of_two_children_preserves_parent_and_sibling_across_close_reopen() {
        let initial_snap = SessionSnapshot {
            seq: 10,
            session: make_session("sess-parent", "부모 조사 세션"),
            project_archived: false,
            threads: vec![
                make_thread("sess-parent", "thr-root", None, "부모 조사 세션"),
                make_thread("sess-parent", "thr-child-a", Some("thr-root"), "자식 A"),
                make_thread("sess-parent", "thr-child-b", Some("thr-root"), "자식 B"),
            ],
            turns: Vec::new(),
            items: vec![
                make_tool_record("sess-parent", "thr-root", "tool-root", "rg", "부모 검색"),
                make_subagent_record(
                    "sess-parent",
                    "thr-root",
                    "thr-child-a",
                    "in_progress",
                    "코드 탐색 A",
                    None,
                    Some("sess-child-a"),
                ),
                make_subagent_record(
                    "sess-parent",
                    "thr-root",
                    "thr-child-b",
                    "in_progress",
                    "코드 탐색 B",
                    None,
                    Some("sess-child-b"),
                ),
                make_tool_record(
                    "sess-parent",
                    "thr-child-a",
                    "tool-a",
                    "read",
                    "A 파일 읽기",
                ),
                make_tool_record(
                    "sess-parent",
                    "thr-child-b",
                    "tool-b",
                    "grep",
                    "B 심볼 검색",
                ),
            ],
            work_items: Vec::new(),
            earlier_turns: 0,
            has_more_turns: None,
            focused: None,
        };

        let mut coord = SubagentControlCoordinator::from_snapshot(
            &initial_snap,
            LiveStreamSupport::Supported,
            SubagentAutonomyLevel::Supervised,
        );
        let ctx = base_ctx("sess-parent", "thr-root");

        assert_eq!(coord.projection().parent_tool_calls.len(), 1);
        assert_eq!(
            coord
                .projection()
                .child("thr-child-a")
                .unwrap()
                .tool_calls
                .len(),
            1
        );
        assert_eq!(
            coord
                .projection()
                .child("thr-child-b")
                .unwrap()
                .tool_calls
                .len(),
            1
        );

        let crumb = coord.open_child("thr-child-a").expect("open child a");
        assert_eq!(crumb.parent_thread_id, "thr-root");
        assert_eq!(crumb.parent_title, "부모 조사 세션");

        let plan = coord
            .request_stop_child("thr-child-a", &ctx)
            .expect("stop child a");
        assert_eq!(plan.control_id, "sess-child-a");
        assert_eq!(plan.session_id, "sess-parent");
        assert_eq!(plan.item_id, "sub-thr-child-a");
        assert_eq!(plan.child_thread_id, "thr-child-a");
        assert_eq!(coord.side_effect_count(), 1);
        assert!(coord.is_stopping("thr-child-a"));
        assert!(!coord.is_stopping("thr-child-b"));

        assert_eq!(
            coord.request_stop_child("thr-child-a", &ctx),
            Err(SubagentStopDenial::AlreadyStopping)
        );
        assert_eq!(coord.side_effect_count(), 1);

        coord.on_disconnected();
        assert_eq!(
            coord.request_stop_child("thr-child-b", &ctx),
            Err(SubagentStopDenial::Offline)
        );
        assert_eq!(coord.side_effect_count(), 1);

        let reopened_snap = SessionSnapshot {
            seq: 20,
            session: make_session("sess-parent", "부모 조사 세션"),
            project_archived: false,
            threads: initial_snap.threads.clone(),
            turns: Vec::new(),
            items: vec![
                make_tool_record("sess-parent", "thr-root", "tool-root", "rg", "부모 검색"),
                make_subagent_record(
                    "sess-parent",
                    "thr-root",
                    "thr-child-a",
                    "cancelled",
                    "코드 탐색 A",
                    Some("사용자가 중지함"),
                    Some("sess-child-a"),
                ),
                make_subagent_record(
                    "sess-parent",
                    "thr-root",
                    "thr-child-b",
                    "completed",
                    "코드 탐색 B",
                    Some("형제 B 결과 완료"),
                    Some("sess-child-b"),
                ),
                make_tool_record(
                    "sess-parent",
                    "thr-child-a",
                    "tool-a",
                    "read",
                    "A 파일 읽기",
                ),
                make_tool_record(
                    "sess-parent",
                    "thr-child-b",
                    "tool-b",
                    "grep",
                    "B 심볼 검색",
                ),
                make_assistant_record(
                    "sess-parent",
                    "thr-root",
                    "asst-final",
                    "부모 최종 보고서 완성",
                ),
            ],
            work_items: Vec::new(),
            earlier_turns: 0,
            has_more_turns: None,
            focused: None,
        };

        coord.close_and_reopen(
            &reopened_snap,
            LiveStreamSupport::Supported,
            SubagentAutonomyLevel::Supervised,
        );
        assert!(!coord.is_stopping("thr-child-a"));
        let child_a = coord.projection().child("thr-child-a").unwrap();
        let child_b = coord.projection().child("thr-child-b").unwrap();
        assert_eq!(child_a.status, ItemStatus::Cancelled);
        assert_eq!(child_a.parent_thread_id, "thr-root");
        assert_eq!(child_b.status, ItemStatus::Completed);
        assert_eq!(child_b.summary.as_deref(), Some("형제 B 결과 완료"));
        assert_eq!(child_b.parent_thread_id, "thr-root");
        assert_eq!(
            coord.projection().parent_final_result.as_deref(),
            Some("부모 최종 보고서 완성")
        );
        assert_eq!(
            coord.active_return_breadcrumb().unwrap().parent_thread_id,
            "thr-root"
        );
        coord.return_to_parent();
        assert!(coord.active_return_breadcrumb().is_none());
    }

    #[test]
    fn observation_only_cross_parent_readonly_revoked_offline_and_escalation_guards() {
        let snap = SessionSnapshot {
            seq: 5,
            session: make_session("sess-a", "부모 A"),
            project_archived: false,
            threads: vec![
                make_thread("sess-a", "thr-root-a", None, "부모 A"),
                make_thread("sess-a", "thr-obs", Some("thr-root-a"), "관찰 자식"),
                make_thread("sess-a", "thr-ctrl", Some("thr-root-a"), "제어 자식"),
            ],
            turns: Vec::new(),
            items: vec![
                make_subagent_record(
                    "sess-a",
                    "thr-root-a",
                    "thr-obs",
                    "in_progress",
                    "관찰 전용 자식",
                    None,
                    None,
                ),
                make_subagent_record(
                    "sess-a",
                    "thr-root-a",
                    "thr-ctrl",
                    "in_progress",
                    "개별 제어 자식",
                    None,
                    Some("sess-child-ctrl"),
                ),
            ],
            work_items: Vec::new(),
            earlier_turns: 0,
            has_more_turns: None,
            focused: None,
        };

        let mut coord = SubagentControlCoordinator::from_snapshot(
            &snap,
            LiveStreamSupport::Supported,
            SubagentAutonomyLevel::Supervised,
        );
        let ok_ctx = base_ctx("sess-a", "thr-root-a");

        assert!(
            !coord
                .projection()
                .child("thr-obs")
                .unwrap()
                .shows_stop_control(&ok_ctx)
        );
        assert!(
            coord
                .projection()
                .child("thr-ctrl")
                .unwrap()
                .shows_stop_control(&ok_ctx)
        );
        assert_eq!(
            coord.request_stop_child("thr-obs", &ok_ctx),
            Err(SubagentStopDenial::ObservationOnly)
        );

        let wrong_parent_ctx = base_ctx("sess-a", "thr-root-b");
        assert!(
            !coord
                .projection()
                .child("thr-ctrl")
                .unwrap()
                .shows_stop_control(&wrong_parent_ctx)
        );
        assert_eq!(
            coord.request_stop_child("thr-ctrl", &wrong_parent_ctx),
            Err(SubagentStopDenial::WrongParentThread)
        );

        let wrong_session_ctx = base_ctx("sess-other", "thr-root-a");
        assert_eq!(
            coord.request_stop_child("thr-ctrl", &wrong_session_ctx),
            Err(SubagentStopDenial::WrongSession)
        );

        let readonly_ctx = SubagentStopContext {
            is_read_only_client: true,
            ..ok_ctx.clone()
        };
        assert!(
            !coord
                .projection()
                .child("thr-ctrl")
                .unwrap()
                .shows_stop_control(&readonly_ctx)
        );
        assert_eq!(
            coord.request_stop_child("thr-ctrl", &readonly_ctx),
            Err(SubagentStopDenial::ReadOnly)
        );

        let revoked_ctx = SubagentStopContext {
            auth_revoked: true,
            ..ok_ctx.clone()
        };
        assert!(
            !coord
                .projection()
                .child("thr-ctrl")
                .unwrap()
                .shows_stop_control(&revoked_ctx)
        );
        assert_eq!(
            coord.request_stop_child("thr-ctrl", &revoked_ctx),
            Err(SubagentStopDenial::AuthRevoked)
        );

        let offline_ctx = SubagentStopContext {
            connected: false,
            ..ok_ctx.clone()
        };
        assert!(
            !coord
                .projection()
                .child("thr-ctrl")
                .unwrap()
                .shows_stop_control(&offline_ctx)
        );
        assert_eq!(
            coord.request_stop_child("thr-ctrl", &offline_ctx),
            Err(SubagentStopDenial::Offline)
        );

        assert_eq!(coord.side_effect_count(), 0);

        assert_eq!(
            clamp_child_autonomy(SubagentAutonomyLevel::ReadOnly, SubagentAutonomyLevel::Full),
            SubagentAutonomyLevel::ReadOnly
        );
        assert_eq!(
            clamp_child_autonomy(
                SubagentAutonomyLevel::Supervised,
                SubagentAutonomyLevel::Full
            ),
            SubagentAutonomyLevel::Supervised
        );
    }

    #[test]
    fn duplicate_titles_stay_separate_and_cyclic_parent_falls_back_to_root() {
        let snap = SessionSnapshot {
            seq: 8,
            session: make_session("sess-dup", "중복 제목 부모"),
            project_archived: false,
            threads: vec![
                make_thread("sess-dup", "thr-root", None, "중복 제목 부모"),
                make_thread("sess-dup", "thr-1", Some("thr-2"), "같은 이름"),
                make_thread("sess-dup", "thr-2", Some("thr-1"), "같은 이름"),
            ],
            turns: Vec::new(),
            items: vec![
                make_subagent_record(
                    "sess-dup",
                    "thr-root",
                    "thr-1",
                    "in_progress",
                    "같은 이름",
                    None,
                    None,
                ),
                make_subagent_record(
                    "sess-dup",
                    "thr-root",
                    "thr-2",
                    "completed",
                    "같은 이름",
                    Some("둘째 완료"),
                    None,
                ),
            ],
            work_items: Vec::new(),
            earlier_turns: 0,
            has_more_turns: None,
            focused: None,
        };

        let proj = SubagentParentProjection::from_snapshot(
            &snap,
            LiveStreamSupport::Supported,
            SubagentAutonomyLevel::Supervised,
        );
        assert_eq!(proj.children.len(), 2);
        assert_eq!(proj.child("thr-1").unwrap().parent_thread_id, "thr-root");
        assert_eq!(proj.child("thr-2").unwrap().parent_thread_id, "thr-root");
        assert!(!proj.child("thr-1").unwrap().unconfirmed);

        let ended_turn_snap = SessionSnapshot {
            turns: vec![crate::transcript::Turn {
                id: "turn-1".to_string(),
                thread_id: "thr-root".to_string(),
                session_id: "sess-dup".to_string(),
                status: TurnStatus::Completed,
                started_at: String::new(),
                row_id: None,
                completed_at: Some("2026-01-01T00:00:00Z".to_string()),
                error: None,
                fork_point: None,
                kind: None,
            }],
            ..snap
        };
        let ended_proj = SubagentParentProjection::from_snapshot(
            &ended_turn_snap,
            LiveStreamSupport::Supported,
            SubagentAutonomyLevel::Supervised,
        );
        assert!(ended_proj.child("thr-1").unwrap().unconfirmed);
        assert!(!ended_proj.child("thr-2").unwrap().unconfirmed);

        for non_terminal in [TurnStatus::Queued, TurnStatus::Unknown] {
            let non_terminal_snap = SessionSnapshot {
                turns: vec![crate::transcript::Turn {
                    id: "turn-1".to_string(),
                    thread_id: "thr-root".to_string(),
                    session_id: "sess-dup".to_string(),
                    status: non_terminal,
                    started_at: String::new(),
                    row_id: None,
                    completed_at: None,
                    error: None,
                    fork_point: None,
                    kind: None,
                }],
                ..ended_turn_snap.clone()
            };
            let non_terminal_proj = SubagentParentProjection::from_snapshot(
                &non_terminal_snap,
                LiveStreamSupport::Supported,
                SubagentAutonomyLevel::Supervised,
            );
            assert!(
                !non_terminal_proj.child("thr-1").unwrap().unconfirmed,
                "{non_terminal:?} must not mark in-progress subagent unconfirmed"
            );
        }
    }
}
