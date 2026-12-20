use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use af_desk_db::{
    DbError, DeskDb, EventRecord, InsertSubagentStopParams, ItemRecord, SessionRecord,
    SubagentStopState, ThreadRecord,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, oneshot, watch};
use uuid::Uuid;

use crate::approved_recall::RecallProjectScope;
use crate::features::read_api::registry::Registry;
use crate::providers::SupportedProvider;

pub(crate) const CONNECTION_ID_HEADER: &str = "x-af-connection-id";

tokio::task_local! {
    pub(crate) static REQUEST_CONNECTION_ID: Option<String>;
}

pub(crate) fn current_request_connection_id() -> Option<String> {
    REQUEST_CONNECTION_ID.try_with(Clone::clone).ok().flatten()
}

pub(crate) fn extract_connection_id_header(headers: &http::HeaderMap) -> Option<String> {
    let mut values = headers.get_all(CONNECTION_ID_HEADER).iter();
    let first = values.next()?;
    if values.next().is_some() {
        return None;
    }
    let raw = first.to_str().ok()?;
    if raw.is_empty() || raw.trim() != raw {
        return None;
    }
    Some(raw.to_string())
}

pub(crate) const STOP_TASK_RESPONSE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_TRACKED_TURN_VERSIONS: usize = 4096;
const MAX_ISSUED_GRANTS: usize = 4096;
const MAX_EVER_ISSUED_TARGETS: usize = 4096;
const STOP_CMD_CHANNEL_CAPACITY: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StopTaskWireOutcome {
    Success,
    Error,
    Disconnected,
}

pub(crate) struct ClaudeStopTaskCommand {
    pub(crate) request_id: String,
    pub(crate) task_id: String,
    pub(crate) response_timeout: Duration,
    pub(crate) reply_tx: oneshot::Sender<StopTaskWireOutcome>,
}

#[derive(Clone)]
pub(crate) struct ClaudeControlChannelSender {
    cmd_tx: mpsc::Sender<ClaudeStopTaskCommand>,
    stdin_alive: Arc<AtomicBool>,
}

pub(crate) struct ClaudeControlChannelReceiver {
    pub(crate) cmd_rx: mpsc::Receiver<ClaudeStopTaskCommand>,
    pub(crate) stdin_alive: Arc<AtomicBool>,
}

pub(crate) fn claude_control_channel() -> (ClaudeControlChannelSender, ClaudeControlChannelReceiver)
{
    let (cmd_tx, cmd_rx) = mpsc::channel(STOP_CMD_CHANNEL_CAPACITY);
    let stdin_alive = Arc::new(AtomicBool::new(false));
    (
        ClaudeControlChannelSender {
            cmd_tx,
            stdin_alive: Arc::clone(&stdin_alive),
        },
        ClaudeControlChannelReceiver {
            cmd_rx,
            stdin_alive,
        },
    )
}

impl ClaudeControlChannelSender {
    pub(crate) fn is_available(&self) -> bool {
        !self.cmd_tx.is_closed() && self.stdin_alive.load(Ordering::Acquire)
    }

    pub(crate) fn mark_disconnected(&self) {
        self.stdin_alive.store(false, Ordering::Release);
    }

    pub(crate) fn dispatch(
        &self,
        request_id: String,
        task_id: String,
        response_timeout: Duration,
    ) -> Result<oneshot::Receiver<StopTaskWireOutcome>, ()> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.cmd_tx
            .try_send(ClaudeStopTaskCommand {
                request_id,
                task_id,
                response_timeout,
                reply_tx,
            })
            .map_err(|_| ())?;
        Ok(reply_rx)
    }
}

pub(crate) fn build_claude_stop_task_request(request_id: &str, task_id: &str) -> String {
    json!({
        "type": "control_request",
        "request_id": request_id,
        "request": {
            "subtype": "stop_task",
            "task_id": task_id,
        }
    })
    .to_string()
}

pub(crate) fn parse_claude_control_response(val: &Value) -> Option<(&str, StopTaskWireOutcome)> {
    if val.get("type").and_then(Value::as_str) != Some("control_response") {
        return None;
    }
    let response = val.get("response")?.as_object()?;
    let request_id = response
        .get("request_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())?;
    let outcome = match response.get("subtype").and_then(Value::as_str) {
        Some("success") => StopTaskWireOutcome::Success,
        _ => StopTaskWireOutcome::Error,
    };
    Some((request_id, outcome))
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum PrincipalKey {
    Local,
    Attach(String),
    Mobile(String),
}

impl PrincipalKey {
    pub(crate) fn as_storage_key(&self) -> String {
        match self {
            Self::Local => "local".to_string(),
            Self::Attach(id) => format!("attach:{id}"),
            Self::Mobile(id) => format!("mobile:{id}"),
        }
    }
}

#[derive(Clone)]
struct ActiveWsConn {
    principal: PrincipalKey,
    connection_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SubagentTargetBinding {
    pub(crate) project_id: Option<String>,
    pub(crate) session_id: String,
    pub(crate) parent_thread_id: String,
    pub(crate) turn_id: String,
    pub(crate) item_id: String,
    pub(crate) child_thread_id: String,
    pub(crate) provider: String,
    pub(crate) task_id: String,
    pub(crate) execution_gen: u64,
}

#[derive(Clone)]
pub(crate) struct IssuedControlGrant {
    pub(crate) control_id: String,
    pub(crate) principal: PrincipalKey,
    pub(crate) ws_id: u64,
    pub(crate) connection_id: String,
    pub(crate) binding: SubagentTargetBinding,
}

#[derive(Clone)]
struct LiveSubagentHandle {
    binding: SubagentTargetBinding,
    channel: ClaudeControlChannelSender,
    handle_active: bool,
}

pub(crate) struct ActiveGenerationMeta {
    pub(crate) turn_id: String,
    pub(crate) task_id: String,
    pub(crate) execution_gen: u64,
}

pub(crate) struct ReservedStopDispatch {
    pub(crate) request_id: String,
    pub(crate) task_id: String,
    pub(crate) channel: ClaudeControlChannelSender,
    pub(crate) outcome_tx: watch::Sender<Option<SubagentStopState>>,
    pub(crate) outcome_rx: watch::Receiver<Option<SubagentStopState>>,
}

pub(crate) enum ReserveStopOutcome {
    Reserved(ReservedStopDispatch),
    Stale,
    NotFound,
    NotControllable,
    RunnerUnavailable,
    DatabaseError,
}

pub(crate) struct ReserveStopInput<'a> {
    pub(crate) db: &'a DeskDb,
    pub(crate) principal: &'a PrincipalKey,
    pub(crate) caller_connection_id: Option<&'a str>,
    pub(crate) control_id: &'a str,
    pub(crate) binding: &'a SubagentTargetBinding,
}

pub(crate) struct WinningGrantCheck<'a> {
    pub(crate) session_id: &'a str,
    pub(crate) item_id: &'a str,
    pub(crate) control_id: &'a str,
    pub(crate) principal: &'a PrincipalKey,
    pub(crate) caller_connection_id: Option<&'a str>,
    pub(crate) expected: &'a SubagentTargetBinding,
    pub(crate) expected_sha256: &'a str,
}

pub(crate) fn control_id_sha256(control_id: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(control_id.as_bytes());
    format!("{:x}", hasher.finalize())
}

fn generate_opaque_token(prefix: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut raw = [0u8; 16];
    if getrandom::fill(&mut raw).is_ok() {
        let mut out = String::with_capacity(prefix.len() + 32);
        out.push_str(prefix);
        for byte in raw {
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
        return out;
    }
    format!("{prefix}{}", Uuid::new_v4().simple())
}

#[derive(Default)]
struct CoordinatorInner {
    active_ws_conns: HashMap<u64, ActiveWsConn>,
    ws_by_connection_id: HashMap<String, u64>,
    turn_version_supported: HashMap<(String, String), bool>,
    turn_version_order: VecDeque<(String, String)>,
    live_handles: HashMap<(String, String), LiveSubagentHandle>,
    issued_grants: HashMap<String, IssuedControlGrant>,
    issued_grant_order: VecDeque<String>,
    grant_by_target_ws: HashMap<(String, String, u64, PrincipalKey, u64), String>,
    grants_by_ws: HashMap<u64, HashSet<String>>,
    ever_issued_targets: HashSet<(String, String)>,
    ever_issued_order: VecDeque<(String, String)>,
    child_locks: HashMap<(String, String), Arc<tokio::sync::Mutex<()>>>,
    winning_grants: HashMap<(String, String), IssuedControlGrant>,
    in_flight_outcomes: HashMap<(String, String), watch::Receiver<Option<SubagentStopState>>>,
}

impl CoordinatorInner {
    fn remove_grant_indexes(&mut self, control_id: &str, grant: IssuedControlGrant) {
        self.grant_by_target_ws.remove(&(
            grant.binding.session_id,
            grant.binding.item_id,
            grant.binding.execution_gen,
            grant.principal,
            grant.ws_id,
        ));
        if let Some(ws_grants) = self.grants_by_ws.get_mut(&grant.ws_id) {
            ws_grants.remove(control_id);
            if ws_grants.is_empty() {
                self.grants_by_ws.remove(&grant.ws_id);
            }
        }
    }

    fn revoke_grants_for_target(&mut self, session_id: &str, item_id: &str) {
        let stale_ids: HashSet<String> = self
            .issued_grants
            .iter()
            .filter(|(_, grant)| {
                grant.binding.session_id == session_id && grant.binding.item_id == item_id
            })
            .map(|(cid, _)| cid.clone())
            .collect();
        if stale_ids.is_empty() {
            return;
        }
        for cid in &stale_ids {
            if let Some(grant) = self.issued_grants.remove(cid) {
                self.remove_grant_indexes(cid, grant);
            }
        }
        self.issued_grant_order
            .retain(|cid| !stale_ids.contains(cid));
    }

    fn evict_oldest_grants_if_needed(&mut self) {
        while self.issued_grants.len() >= MAX_ISSUED_GRANTS {
            let Some(oldest) = self.issued_grant_order.pop_front() else {
                break;
            };
            if let Some(grant) = self.issued_grants.remove(&oldest) {
                self.remove_grant_indexes(&oldest, grant);
            }
        }
    }
}

pub struct SubagentControlCoordinator {
    next_ws_id: AtomicU64,
    next_execution_gen: AtomicU64,
    inner: Mutex<CoordinatorInner>,
    #[cfg(any(test, feature = "test-support"))]
    force_persist_failure: AtomicBool,
    #[cfg(any(test, feature = "test-support"))]
    response_timeout_override: Mutex<Option<Duration>>,
}

impl Default for SubagentControlCoordinator {
    fn default() -> Self {
        Self {
            next_ws_id: AtomicU64::new(1),
            next_execution_gen: AtomicU64::new(1),
            inner: Mutex::new(CoordinatorInner::default()),
            #[cfg(any(test, feature = "test-support"))]
            force_persist_failure: AtomicBool::new(false),
            #[cfg(any(test, feature = "test-support"))]
            response_timeout_override: Mutex::new(None),
        }
    }
}

pub(crate) struct WsSubagentRegistration {
    coordinator: Arc<SubagentControlCoordinator>,
    ws_id: u64,
    connection_id: String,
}

impl WsSubagentRegistration {
    pub(crate) fn ws_id(&self) -> u64 {
        self.ws_id
    }

    pub(crate) fn connection_id(&self) -> &str {
        &self.connection_id
    }
}

impl Drop for WsSubagentRegistration {
    fn drop(&mut self) {
        self.coordinator.unregister_ws(self.ws_id);
    }
}

pub type WsAccessChecker = Arc<dyn Fn() -> Option<RecallProjectScope> + Send + Sync>;

pub struct WsSubagentControl {
    coordinator: Arc<SubagentControlCoordinator>,
    principal: PrincipalKey,
    registration: WsSubagentRegistration,
    access_check: WsAccessChecker,
}

impl WsSubagentControl {
    pub(crate) fn new(
        coordinator: Arc<SubagentControlCoordinator>,
        principal: PrincipalKey,
        access_check: WsAccessChecker,
    ) -> Self {
        let registration = coordinator.register_ws(principal.clone());
        Self {
            coordinator,
            principal,
            registration,
            access_check,
        }
    }

    pub(crate) fn connection_id(&self) -> &str {
        self.registration.connection_id()
    }
}

#[derive(Clone)]
pub struct HttpSubagentControl {
    pub(crate) coordinator: Arc<SubagentControlCoordinator>,
    pub(crate) principal: Option<PrincipalKey>,
    pub(crate) connection_id: String,
    pub(crate) writable: bool,
    pub(crate) scope: RecallProjectScope,
}

impl HttpSubagentControl {
    pub(crate) fn new(
        coordinator: Arc<SubagentControlCoordinator>,
        principal: Option<PrincipalKey>,
        connection_id: String,
        writable: bool,
        scope: RecallProjectScope,
    ) -> Self {
        Self {
            coordinator,
            principal,
            connection_id,
            writable,
            scope,
        }
    }
}

pub(crate) struct HttpEnrichContext<'a> {
    pub(crate) db: &'a DeskDb,
    pub(crate) data_dir: &'a Path,
    pub(crate) session: &'a SessionRecord,
    pub(crate) raw_project_id: Option<&'a str>,
    pub(crate) aliases: &'a Registry,
    pub(crate) threads: &'a [ThreadRecord],
}

impl SubagentControlCoordinator {
    pub(crate) fn response_timeout(&self) -> Duration {
        #[cfg(any(test, feature = "test-support"))]
        if let Ok(guard) = self.response_timeout_override.lock()
            && let Some(timeout) = *guard
        {
            return timeout;
        }
        STOP_TASK_RESPONSE_TIMEOUT
    }

    pub(crate) fn register_ws(self: &Arc<Self>, principal: PrincipalKey) -> WsSubagentRegistration {
        let ws_id = self.next_ws_id.fetch_add(1, Ordering::Relaxed);
        let connection_id = generate_opaque_token("wsc_");
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.active_ws_conns.insert(
            ws_id,
            ActiveWsConn {
                principal,
                connection_id: connection_id.clone(),
            },
        );
        guard
            .ws_by_connection_id
            .insert(connection_id.clone(), ws_id);
        WsSubagentRegistration {
            coordinator: Arc::clone(self),
            ws_id,
            connection_id,
        }
    }

    fn unregister_ws(&self, ws_id: u64) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(removed) = guard.active_ws_conns.remove(&ws_id) else {
            return;
        };
        guard.ws_by_connection_id.remove(&removed.connection_id);
        let Some(stale_ids) = guard.grants_by_ws.remove(&ws_id) else {
            return;
        };
        if stale_ids.is_empty() {
            return;
        }
        for cid in &stale_ids {
            if let Some(grant) = guard.issued_grants.remove(cid) {
                guard.grant_by_target_ws.remove(&(
                    grant.binding.session_id,
                    grant.binding.item_id,
                    grant.binding.execution_gen,
                    grant.principal,
                    grant.ws_id,
                ));
            }
        }
        guard
            .issued_grant_order
            .retain(|cid| !stale_ids.contains(cid));
    }

    fn resolve_live_ws_for_connection_locked(
        inner: &CoordinatorInner,
        principal: &PrincipalKey,
        connection_id: Option<&str>,
    ) -> Option<u64> {
        let connection_id = connection_id?;
        let &ws_id = inner.ws_by_connection_id.get(connection_id)?;
        let active = inner.active_ws_conns.get(&ws_id)?;
        (active.principal == *principal && active.connection_id == connection_id).then_some(ws_id)
    }

    fn is_ws_alive_locked(
        inner: &CoordinatorInner,
        principal: &PrincipalKey,
        ws_id: u64,
        connection_id: &str,
    ) -> bool {
        inner.active_ws_conns.get(&ws_id).is_some_and(|active| {
            active.principal == *principal && active.connection_id == connection_id
        })
    }

    pub(crate) fn record_turn_version_support(
        &self,
        session_id: &str,
        turn_id: &str,
        supported: bool,
    ) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let key = (session_id.to_string(), turn_id.to_string());
        if !guard.turn_version_supported.contains_key(&key) {
            while guard.turn_version_supported.len() >= MAX_TRACKED_TURN_VERSIONS {
                let Some(oldest) = guard.turn_version_order.pop_front() else {
                    break;
                };
                guard.turn_version_supported.remove(&oldest);
            }
            guard.turn_version_order.push_back(key.clone());
        }
        guard.turn_version_supported.insert(key, supported);
    }

    pub(crate) fn is_turn_version_supported(&self, session_id: &str, turn_id: &str) -> bool {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .turn_version_supported
            .get(&(session_id.to_string(), turn_id.to_string()))
            .copied()
            .unwrap_or(false)
    }

    pub(crate) fn register_local_agent_handle(
        &self,
        mut binding: SubagentTargetBinding,
        channel: ClaudeControlChannelSender,
    ) -> bool {
        if binding.task_id.trim().is_empty()
            || SupportedProvider::from_id(&binding.provider) != Ok(SupportedProvider::Claude)
        {
            return false;
        }
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let key = (binding.session_id.clone(), binding.item_id.clone());
        if let Some(existing) = guard.live_handles.get(&key)
            && existing.binding.turn_id == binding.turn_id
            && existing.binding.task_id == binding.task_id
        {
            return false;
        }
        let execution_gen = self.next_execution_gen.fetch_add(1, Ordering::Relaxed);
        binding.execution_gen = execution_gen;
        guard.revoke_grants_for_target(&binding.session_id, &binding.item_id);
        guard.winning_grants.remove(&key);
        guard.in_flight_outcomes.remove(&key);
        guard.live_handles.insert(
            key,
            LiveSubagentHandle {
                binding,
                channel,
                handle_active: true,
            },
        );
        true
    }

    pub(crate) fn current_generation_meta(
        &self,
        session_id: &str,
        item_id: &str,
    ) -> Option<ActiveGenerationMeta> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let handle = guard
            .live_handles
            .get(&(session_id.to_string(), item_id.to_string()))?;
        Some(ActiveGenerationMeta {
            turn_id: handle.binding.turn_id.clone(),
            task_id: handle.binding.task_id.clone(),
            execution_gen: handle.binding.execution_gen,
        })
    }

    pub(crate) fn mark_child_terminal(&self, session_id: &str, item_id: &str) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let key = (session_id.to_string(), item_id.to_string());
        guard.live_handles.remove(&key);
        guard.revoke_grants_for_target(session_id, item_id);
        guard.winning_grants.remove(&key);
        guard.in_flight_outcomes.remove(&key);
        if guard
            .child_locks
            .get(&key)
            .is_some_and(|lock| Arc::strong_count(lock) == 1)
        {
            guard.child_locks.remove(&key);
        }
    }

    pub(crate) fn finish_turn(&self, session_id: &str, turn_id: &str) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut finished_keys: HashSet<(String, String)> = guard
            .live_handles
            .iter()
            .filter(|(_, handle)| {
                handle.binding.session_id == session_id && handle.binding.turn_id == turn_id
            })
            .map(|(k, _)| k.clone())
            .collect();
        for (key, winner) in &guard.winning_grants {
            if winner.binding.session_id == session_id && winner.binding.turn_id == turn_id {
                finished_keys.insert(key.clone());
            }
        }
        for key in finished_keys {
            if let Some(handle) = guard.live_handles.remove(&key) {
                handle.channel.mark_disconnected();
            }
            guard.revoke_grants_for_target(&key.0, &key.1);
            guard.winning_grants.remove(&key);
            guard.in_flight_outcomes.remove(&key);
            if guard
                .child_locks
                .get(&key)
                .is_some_and(|lock| Arc::strong_count(lock) == 1)
            {
                guard.child_locks.remove(&key);
            }
        }
    }

    pub(crate) fn child_lock(
        &self,
        session_id: &str,
        item_id: &str,
    ) -> Arc<tokio::sync::Mutex<()>> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(
            guard
                .child_locks
                .entry((session_id.to_string(), item_id.to_string()))
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
        )
    }

    pub(crate) fn issue_control_id_if_eligible(
        &self,
        principal: &PrincipalKey,
        ws_id: u64,
        binding: &SubagentTargetBinding,
        already_stopped: bool,
    ) -> Option<String> {
        if already_stopped
            || SupportedProvider::from_id(&binding.provider) != Ok(SupportedProvider::Claude)
        {
            return None;
        }
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !guard
            .turn_version_supported
            .get(&(binding.session_id.clone(), binding.turn_id.clone()))
            .copied()
            .unwrap_or(false)
        {
            return None;
        }
        let connection_id = guard
            .active_ws_conns
            .get(&ws_id)
            .filter(|active| active.principal == *principal)?
            .connection_id
            .clone();
        let target_key = (binding.session_id.clone(), binding.item_id.clone());
        if guard.winning_grants.contains_key(&target_key)
            || guard.in_flight_outcomes.contains_key(&target_key)
        {
            return None;
        }
        let handle = guard.live_handles.get(&target_key)?;
        if !handle.handle_active
            || handle.binding.task_id.trim().is_empty()
            || !handle.channel.is_available()
            || handle.binding != *binding
        {
            return None;
        }
        let ws_key = (
            binding.session_id.clone(),
            binding.item_id.clone(),
            binding.execution_gen,
            principal.clone(),
            ws_id,
        );
        if let Some(existing_id) = guard.grant_by_target_ws.get(&ws_key)
            && let Some(existing_grant) = guard.issued_grants.get(existing_id)
            && existing_grant.binding == *binding
            && existing_grant.connection_id == connection_id
        {
            return Some(existing_id.clone());
        }
        guard.evict_oldest_grants_if_needed();
        if !guard.ever_issued_targets.contains(&target_key) {
            while guard.ever_issued_targets.len() >= MAX_EVER_ISSUED_TARGETS {
                let Some(oldest) = guard.ever_issued_order.pop_front() else {
                    break;
                };
                guard.ever_issued_targets.remove(&oldest);
            }
            guard.ever_issued_order.push_back(target_key.clone());
            guard.ever_issued_targets.insert(target_key);
        }
        let control_id = generate_opaque_token("ctl_");
        guard.issued_grants.insert(
            control_id.clone(),
            IssuedControlGrant {
                control_id: control_id.clone(),
                principal: principal.clone(),
                ws_id,
                connection_id,
                binding: binding.clone(),
            },
        );
        guard.issued_grant_order.push_back(control_id.clone());
        guard.grant_by_target_ws.insert(ws_key, control_id.clone());
        guard
            .grants_by_ws
            .entry(ws_id)
            .or_default()
            .insert(control_id.clone());
        Some(control_id)
    }

    pub(crate) fn matches_winning_grant(&self, check: WinningGrantCheck<'_>) -> bool {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(winner) = guard
            .winning_grants
            .get(&(check.session_id.to_string(), check.item_id.to_string()))
        else {
            return false;
        };
        let Some(caller_ws_id) = Self::resolve_live_ws_for_connection_locked(
            &guard,
            check.principal,
            check.caller_connection_id,
        ) else {
            return false;
        };
        winner.control_id == check.control_id
            && winner.principal == *check.principal
            && winner.binding == *check.expected
            && winner.ws_id == caller_ws_id
            && Self::is_ws_alive_locked(
                &guard,
                check.principal,
                winner.ws_id,
                &winner.connection_id,
            )
            && control_id_sha256(check.control_id) == check.expected_sha256
    }

    pub(crate) fn in_flight_receiver(
        &self,
        session_id: &str,
        item_id: &str,
    ) -> Option<watch::Receiver<Option<SubagentStopState>>> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .in_flight_outcomes
            .get(&(session_id.to_string(), item_id.to_string()))
            .cloned()
    }

    pub(crate) fn reserve_and_persist_stop(
        &self,
        input: ReserveStopInput<'_>,
    ) -> ReserveStopOutcome {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let target_key = (
            input.binding.session_id.clone(),
            input.binding.item_id.clone(),
        );
        let Some(grant) = guard.issued_grants.get(input.control_id).cloned() else {
            let ever_controllable = guard.ever_issued_targets.contains(&target_key)
                || guard.live_handles.contains_key(&target_key)
                || guard.winning_grants.contains_key(&target_key);
            return if ever_controllable {
                ReserveStopOutcome::Stale
            } else {
                ReserveStopOutcome::NotControllable
            };
        };
        let caller_ws_id = Self::resolve_live_ws_for_connection_locked(
            &guard,
            input.principal,
            input.caller_connection_id,
        );
        if grant.principal != *input.principal
            || grant.binding != *input.binding
            || caller_ws_id != Some(grant.ws_id)
            || !Self::is_ws_alive_locked(&guard, input.principal, grant.ws_id, &grant.connection_id)
        {
            return ReserveStopOutcome::Stale;
        }
        let Some(handle) = guard.live_handles.get(&target_key).cloned() else {
            return ReserveStopOutcome::NotControllable;
        };
        if !handle.handle_active
            || handle.binding != *input.binding
            || handle.binding.task_id.trim().is_empty()
        {
            return ReserveStopOutcome::NotControllable;
        }
        if !handle.channel.is_available() {
            return ReserveStopOutcome::RunnerUnavailable;
        }
        #[cfg(any(test, feature = "test-support"))]
        if self.force_persist_failure.load(Ordering::Acquire) {
            return ReserveStopOutcome::DatabaseError;
        }

        let request_id = format!("stop-{}", Uuid::new_v4());
        let control_hash = control_id_sha256(input.control_id);
        let principal_storage = input.principal.as_storage_key();
        let inserted = input
            .db
            .insert_subagent_stop_in_flight(InsertSubagentStopParams {
                session_id: &input.binding.session_id,
                item_id: &input.binding.item_id,
                child_thread_id: &input.binding.child_thread_id,
                turn_id: &input.binding.turn_id,
                task_id: &input.binding.task_id,
                control_id_sha256: &control_hash,
                principal_key: &principal_storage,
                request_id: &request_id,
            });
        match inserted {
            Ok(true) => {}
            Ok(false) => return ReserveStopOutcome::Stale,
            Err(DbError::NotFound { .. }) => return ReserveStopOutcome::NotFound,
            Err(DbError::Conflict { .. }) => return ReserveStopOutcome::Stale,
            Err(_) => return ReserveStopOutcome::DatabaseError,
        }

        let (outcome_tx, outcome_rx) = watch::channel(None);
        guard.winning_grants.insert(target_key.clone(), grant);
        guard
            .in_flight_outcomes
            .insert(target_key, outcome_rx.clone());
        ReserveStopOutcome::Reserved(ReservedStopDispatch {
            request_id,
            task_id: handle.binding.task_id,
            channel: handle.channel,
            outcome_tx,
            outcome_rx,
        })
    }

    pub(crate) fn clear_in_flight_watcher(&self, session_id: &str, item_id: &str) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .in_flight_outcomes
            .remove(&(session_id.to_string(), item_id.to_string()));
    }

    pub(crate) fn enrich_items_for_http(
        &self,
        ctx: &HttpEnrichContext<'_>,
        items: &mut [ItemRecord],
        caller: &HttpSubagentControl,
    ) -> bool {
        let HttpEnrichContext {
            db,
            data_dir,
            session,
            raw_project_id,
            aliases,
            threads,
        } = *ctx;
        if !caller.writable
            || SupportedProvider::from_id(&session.provider) != Ok(SupportedProvider::Claude)
        {
            return false;
        }
        let Some(principal) = caller.principal.as_ref() else {
            return false;
        };
        if !is_session_writable_for_stop(
            db,
            data_dir,
            session,
            raw_project_id,
            aliases,
            &caller.scope,
        ) {
            return false;
        }
        let Ok(stopped_gens) = db.list_subagent_stop_generations_for_session(&session.id) else {
            return false;
        };
        let ws_id = {
            let guard = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            Self::resolve_live_ws_for_connection_locked(
                &guard,
                principal,
                Some(caller.connection_id.as_str()),
            )
        };
        let Some(ws_id) = ws_id else {
            return false;
        };
        let mut attached_any = false;
        for record in items.iter_mut() {
            let Some(obj) = record.item.as_object_mut() else {
                continue;
            };
            if obj.get("kind").and_then(Value::as_str) != Some("subagent")
                || obj.get("status").and_then(Value::as_str) != Some("in_progress")
            {
                continue;
            }
            let Some(item_id) = obj
                .get("id")
                .and_then(Value::as_str)
                .map(ToString::to_string)
            else {
                continue;
            };
            let Some(child_thread_id) = obj
                .get("childThreadId")
                .and_then(Value::as_str)
                .map(ToString::to_string)
            else {
                continue;
            };
            let thread_matches = threads.iter().any(|t| {
                t.id == child_thread_id
                    && t.parent_thread_id.as_deref() == Some(record.thread_id.as_str())
                    && t.parent_item_id.as_deref() == Some(item_id.as_str())
            });
            if !thread_matches {
                continue;
            }
            let Some(gen_meta) = self.current_generation_meta(&session.id, &item_id) else {
                continue;
            };
            let binding = SubagentTargetBinding {
                project_id: raw_project_id.map(ToString::to_string),
                session_id: session.id.clone(),
                parent_thread_id: record.thread_id.clone(),
                turn_id: gen_meta.turn_id.clone(),
                item_id: item_id.clone(),
                child_thread_id,
                provider: session.provider.clone(),
                task_id: gen_meta.task_id.clone(),
                execution_gen: gen_meta.execution_gen,
            };
            let already_stopped =
                stopped_gens.contains(&(item_id, gen_meta.turn_id, gen_meta.task_id));
            if let Some(control_id) =
                self.issue_control_id_if_eligible(principal, ws_id, &binding, already_stopped)
            {
                obj.insert("controllable".to_string(), Value::Bool(true));
                obj.insert("controlId".to_string(), Value::String(control_id));
                attached_any = true;
            }
        }
        attached_any
    }

    pub(crate) fn enrich_ws_events(
        db: &DeskDb,
        data_dir: Option<&Path>,
        aliases: &Registry,
        events: &mut [EventRecord],
        ws_control: Option<&WsSubagentControl>,
        is_replay: bool,
    ) {
        if is_replay {
            return;
        }
        let Some(ws_ctrl) = ws_control else {
            return;
        };
        let Some(data_dir) = data_dir else {
            return;
        };
        let Some(scope) = (ws_ctrl.access_check)() else {
            return;
        };
        let ws_id = ws_ctrl.registration.ws_id();
        let mut session_cache: HashMap<String, Option<SessionRecord>> = HashMap::new();
        for ev in events.iter_mut() {
            if !matches!(
                ev.event_type.as_str(),
                "agent.item.started" | "agent.item.updated"
            ) {
                continue;
            }
            let Some(session_id) = ev
                .session_id
                .as_deref()
                .or_else(|| ev.payload.get("sessionId").and_then(Value::as_str))
                .map(ToString::to_string)
            else {
                continue;
            };
            let Some(thread_id) = ev
                .payload
                .get("threadId")
                .and_then(Value::as_str)
                .map(ToString::to_string)
            else {
                continue;
            };
            let Some(item_obj) = ev.payload.get_mut("item").and_then(Value::as_object_mut) else {
                continue;
            };
            if item_obj.get("kind").and_then(Value::as_str) != Some("subagent")
                || item_obj.get("status").and_then(Value::as_str) != Some("in_progress")
            {
                continue;
            }
            let Some(item_id) = item_obj
                .get("id")
                .and_then(Value::as_str)
                .map(ToString::to_string)
            else {
                continue;
            };
            let Some(child_thread_id) = item_obj
                .get("childThreadId")
                .and_then(Value::as_str)
                .map(ToString::to_string)
            else {
                continue;
            };
            let session = session_cache
                .entry(session_id.clone())
                .or_insert_with(|| db.get_session(&session_id).ok())
                .clone();
            let Some(session) = session else {
                continue;
            };
            if SupportedProvider::from_id(&session.provider) != Ok(SupportedProvider::Claude) {
                continue;
            }
            if !is_session_writable_for_stop(
                db,
                data_dir,
                &session,
                session.project_id.as_deref(),
                aliases,
                &scope,
            ) {
                continue;
            }
            let Some(gen_meta) = ws_ctrl
                .coordinator
                .current_generation_meta(&session.id, &item_id)
            else {
                continue;
            };
            let Ok(None) = db.get_subagent_stop_request_for_generation(
                &session.id,
                &item_id,
                &gen_meta.turn_id,
                &gen_meta.task_id,
            ) else {
                continue;
            };
            let current_binding = is_child_thread_bound_on_db(
                db,
                &session.id,
                &item_id,
                &thread_id,
                &child_thread_id,
            );
            if !current_binding {
                continue;
            }
            let binding = SubagentTargetBinding {
                project_id: session.project_id.clone(),
                session_id: session.id.clone(),
                parent_thread_id: thread_id,
                turn_id: gen_meta.turn_id,
                item_id,
                child_thread_id,
                provider: session.provider.clone(),
                task_id: gen_meta.task_id,
                execution_gen: gen_meta.execution_gen,
            };
            if let Some(control_id) = ws_ctrl.coordinator.issue_control_id_if_eligible(
                &ws_ctrl.principal,
                ws_id,
                &binding,
                false,
            ) {
                item_obj.insert("controllable".to_string(), Value::Bool(true));
                item_obj.insert("controlId".to_string(), Value::String(control_id));
            }
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn test_lose_handle(&self, session_id: &str, item_id: &str) -> bool {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(handle) = guard
            .live_handles
            .get_mut(&(session_id.to_string(), item_id.to_string()))
        else {
            return false;
        };
        handle.handle_active = false;
        true
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn test_disconnect_runner(&self, session_id: &str, item_id: &str) -> bool {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(handle) = guard
            .live_handles
            .get(&(session_id.to_string(), item_id.to_string()))
        else {
            return false;
        };
        handle.channel.mark_disconnected();
        true
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn test_set_force_persist_failure(&self, fail: bool) {
        self.force_persist_failure.store(fail, Ordering::Release);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn test_set_response_timeout(&self, timeout: Option<Duration>) {
        *self
            .response_timeout_override
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = timeout;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn test_child_lock(&self, session_id: &str, item_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.child_lock(session_id, item_id)
    }
}

fn is_session_writable_for_stop(
    db: &DeskDb,
    data_dir: &Path,
    session: &SessionRecord,
    raw_project_id: Option<&str>,
    aliases: &Registry,
    scope: &RecallProjectScope,
) -> bool {
    if session.wire_role().is_none() || !scope.allows(raw_project_id, aliases) {
        return false;
    }
    if session.archived_at.is_some() || session.status == "archived" {
        return false;
    }
    if let Some(pid) = raw_project_id {
        match db.get_project(pid) {
            Ok(p) if p.archived_at.is_some() => return false,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    crate::session_runner::effective_session_autonomy_on_db(db, data_dir, session) != "read_only"
}

fn is_child_thread_bound_on_db(
    db: &DeskDb,
    session_id: &str,
    item_id: &str,
    parent_thread_id: &str,
    child_thread_id: &str,
) -> bool {
    use af_desk_db::rusqlite::{OptionalExtension, params};

    db.with_conn(|conn| {
        let hit: Option<bool> = conn
            .query_row(
                "SELECT i.status = 'in_progress' AND EXISTS (
                     SELECT 1 FROM threads child
                     WHERE child.session_id = i.session_id
                       AND child.id = ?4
                       AND child.parent_thread_id = ?3
                       AND child.parent_item_id = i.id
                 )
                 FROM items i
                 WHERE i.session_id = ?1 AND i.id = ?2 AND i.kind = 'subagent'",
                params![session_id, item_id, parent_thread_id, child_thread_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(hit.unwrap_or(false))
    })
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::claude::claude_version_supports_subagent_stop;

    fn sample_binding(item_id: &str, task_id: &str, execution_gen: u64) -> SubagentTargetBinding {
        SubagentTargetBinding {
            project_id: Some("proj-1".to_string()),
            session_id: "sess-1".to_string(),
            parent_thread_id: "root".to_string(),
            turn_id: "turn-1".to_string(),
            item_id: item_id.to_string(),
            child_thread_id: format!("child-{item_id}"),
            provider: SupportedProvider::Claude.id().to_string(),
            task_id: task_id.to_string(),
            execution_gen,
        }
    }

    #[test]
    fn claude_semver_floor_requires_exact_2_1_353_or_higher() {
        for ok in [
            "2.1.353",
            "2.1.353 (Claude Code)",
            "v2.1.353",
            "2.1.354",
            "2.1.354-rc.1",
            "2.2.0",
            "3.0.0",
        ] {
            assert!(
                claude_version_supports_subagent_stop(ok),
                "expected supported: {ok}"
            );
        }
        for bad in [
            "",
            "Claude Code",
            "2.1.352",
            "2.1.352 (Claude Code)",
            "2.1.353-beta.1",
            "2.1.353-rc.1",
            "2.0.999",
            "1.9.999",
            "2.1",
        ] {
            assert!(
                !claude_version_supports_subagent_stop(bad),
                "expected unsupported: {bad}"
            );
        }
    }

    #[test]
    fn stop_task_wire_request_and_response_roundtrip() {
        let req_str = build_claude_stop_task_request("stop-1", "task-alpha");
        let req: Value = serde_json::from_str(&req_str).expect("valid json");
        assert_eq!(
            req,
            json!({
                "type": "control_request",
                "request_id": "stop-1",
                "request": {
                    "subtype": "stop_task",
                    "task_id": "task-alpha"
                }
            })
        );
        let ok_resp = json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "request_id": "stop-1",
                "response": {}
            }
        });
        assert_eq!(
            parse_claude_control_response(&ok_resp),
            Some(("stop-1", StopTaskWireOutcome::Success))
        );
        let err_resp = json!({
            "type": "control_response",
            "response": {
                "subtype": "error",
                "request_id": "stop-1",
                "error": "task not found"
            }
        });
        assert_eq!(
            parse_claude_control_response(&err_resp),
            Some(("stop-1", StopTaskWireOutcome::Error))
        );
        assert_eq!(
            parse_claude_control_response(&json!({"type": "result"})),
            None
        );
    }

    #[test]
    fn extract_connection_id_header_fails_closed_on_missing_duplicate_or_padded_values() {
        let mut headers = http::HeaderMap::new();
        assert_eq!(extract_connection_id_header(&headers), None);

        headers.insert(CONNECTION_ID_HEADER, http::HeaderValue::from_static(""));
        assert_eq!(extract_connection_id_header(&headers), None);

        headers.insert(
            CONNECTION_ID_HEADER,
            http::HeaderValue::from_static(" wsc_abc "),
        );
        assert_eq!(extract_connection_id_header(&headers), None);

        headers.insert(
            CONNECTION_ID_HEADER,
            http::HeaderValue::from_static("wsc_0123456789abcdef0123456789abcdef"),
        );
        assert_eq!(
            extract_connection_id_header(&headers).as_deref(),
            Some("wsc_0123456789abcdef0123456789abcdef")
        );

        headers.append(
            CONNECTION_ID_HEADER,
            http::HeaderValue::from_static("wsc_fedcba9876543210fedcba9876543210"),
        );
        assert_eq!(extract_connection_id_header(&headers), None);
    }

    #[test]
    fn coordinator_scopes_local_connections_and_revokes_previous_generation_grants() {
        let coord = Arc::new(SubagentControlCoordinator::default());
        let (tx, _rx) = claude_control_channel();
        tx.stdin_alive.store(true, Ordering::Release);

        coord.record_turn_version_support("sess-1", "turn-1", true);
        assert!(
            coord.register_local_agent_handle(sample_binding("item-a", "task-a", 0), tx.clone())
        );
        assert!(
            !coord.register_local_agent_handle(sample_binding("item-a", "task-a", 0), tx.clone())
        );
        let meta1 = coord
            .current_generation_meta("sess-1", "item-a")
            .expect("meta1");
        let binding1 = sample_binding("item-a", &meta1.task_id, meta1.execution_gen);

        let ws1 = coord.register_ws(PrincipalKey::Local);
        let ws2 = coord.register_ws(PrincipalKey::Local);
        assert!(ws1.connection_id().starts_with("wsc_"));
        assert_ne!(ws1.connection_id(), ws2.connection_id());

        let cid_ws1 = coord
            .issue_control_id_if_eligible(&PrincipalKey::Local, ws1.ws_id(), &binding1, false)
            .expect("ws1 controlId");
        let cid_ws1_again = coord
            .issue_control_id_if_eligible(&PrincipalKey::Local, ws1.ws_id(), &binding1, false)
            .expect("ws1 stable controlId");
        assert_eq!(cid_ws1, cid_ws1_again);

        let cid_ws2 = coord
            .issue_control_id_if_eligible(&PrincipalKey::Local, ws2.ws_id(), &binding1, false)
            .expect("ws2 controlId");
        assert_ne!(cid_ws1, cid_ws2);

        drop(ws1);

        {
            let inner = coord.inner.lock().unwrap();
            assert!(!inner.issued_grants.contains_key(&cid_ws1));
            assert!(inner.issued_grants.contains_key(&cid_ws2));
            assert!(!inner.grants_by_ws.contains_key(&1));
            assert!(inner.grants_by_ws.contains_key(&ws2.ws_id()));
            assert_eq!(inner.issued_grant_order.len(), 1);
            assert_eq!(inner.issued_grant_order.front(), Some(&cid_ws2));
        }

        drop(ws2);

        {
            let inner = coord.inner.lock().unwrap();
            assert!(!inner.issued_grants.contains_key(&cid_ws2));
            assert!(inner.issued_grant_order.is_empty());
            assert!(inner.grants_by_ws.is_empty());
            assert!(inner.ws_by_connection_id.is_empty());
        }

        let ws3 = coord.register_ws(PrincipalKey::Local);
        let cid_gen1_fresh = coord
            .issue_control_id_if_eligible(&PrincipalKey::Local, ws3.ws_id(), &binding1, false)
            .expect("fresh gen1 controlId");

        assert!(
            !coord.register_local_agent_handle(sample_binding("item-a", "task-a", 0), tx.clone())
        );
        assert!(
            coord
                .inner
                .lock()
                .unwrap()
                .issued_grants
                .contains_key(&cid_gen1_fresh)
        );

        assert!(coord.register_local_agent_handle(sample_binding("item-a", "task-b", 0), tx));
        let meta2 = coord
            .current_generation_meta("sess-1", "item-a")
            .expect("meta2");
        assert_ne!(meta1.execution_gen, meta2.execution_gen);
        {
            let inner = coord.inner.lock().unwrap();
            assert!(!inner.issued_grants.contains_key(&cid_gen1_fresh));
            assert!(inner.issued_grant_order.is_empty());
            assert!(inner.grants_by_ws.is_empty());
        }

        coord.finish_turn("sess-1", "turn-1");
        {
            let inner = coord.inner.lock().unwrap();
            assert!(inner.live_handles.is_empty());
            assert!(inner.winning_grants.is_empty());
            assert!(inner.issued_grants.is_empty());
            assert!(inner.issued_grant_order.is_empty());
        }
        drop(ws3);
    }

    fn seed_active_subagent_on_db(db: &DeskDb, session_id: &str, item_id: &str, child_id: &str) {
        use af_desk_db::rusqlite::params;

        let now = "2026-12-20T00:00:00Z";
        db.with_conn(|conn| {
            conn.execute(
                "INSERT OR IGNORE INTO sessions (id, role, provider, title, status, created_at, updated_at)
                 VALUES (?1, 'worker', 'claude', 'Test', 'running', ?2, ?2)",
                params![session_id, now],
            )?;
            conn.execute(
                "INSERT OR IGNORE INTO threads (session_id, id, created_at) VALUES (?1, 'root', ?2)",
                params![session_id, now],
            )?;
            conn.execute(
                "INSERT OR IGNORE INTO turns (session_id, id, thread_id, status, started_at)
                 VALUES (?1, 'turn-1', 'root', 'running', ?2)",
                params![session_id, now],
            )?;
            let data = json!({
                "id": item_id,
                "kind": "subagent",
                "status": "in_progress",
                "childThreadId": child_id
            })
            .to_string();
            conn.execute(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                 VALUES (?1, ?2, 'root', 'turn-1', 1, 'subagent', 'in_progress', ?3, ?4, ?4)",
                params![session_id, item_id, data, now],
            )?;
            conn.execute(
                "INSERT INTO threads (session_id, id, parent_thread_id, parent_item_id, created_at)
                 VALUES (?1, ?2, 'root', ?3, ?4)",
                params![session_id, child_id, item_id, now],
            )?;
            Ok(())
        })
        .expect("seed active subagent");
    }

    #[test]
    fn ws_connection_binding_enforced_across_local_mobile_attach_duplicates_and_teardown() {
        let db =
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db");
        seed_active_subagent_on_db(&db, "sess-1", "item-local", "child-item-local");
        seed_active_subagent_on_db(&db, "sess-1", "item-mob", "child-item-mob");
        seed_active_subagent_on_db(&db, "sess-1", "item-att", "child-item-att");

        let coord = Arc::new(SubagentControlCoordinator::default());
        let (tx, _rx) = claude_control_channel();
        tx.stdin_alive.store(true, Ordering::Release);
        coord.record_turn_version_support("sess-1", "turn-1", true);

        assert!(coord.register_local_agent_handle(
            sample_binding("item-local", "task-local", 0),
            tx.clone()
        ));
        assert!(
            coord
                .register_local_agent_handle(sample_binding("item-mob", "task-mob", 0), tx.clone())
        );
        assert!(coord.register_local_agent_handle(sample_binding("item-att", "task-att", 0), tx));

        let meta_local = coord
            .current_generation_meta("sess-1", "item-local")
            .unwrap();
        let binding_local =
            sample_binding("item-local", &meta_local.task_id, meta_local.execution_gen);
        let meta_mob = coord.current_generation_meta("sess-1", "item-mob").unwrap();
        let binding_mob = sample_binding("item-mob", &meta_mob.task_id, meta_mob.execution_gen);
        let meta_att = coord.current_generation_meta("sess-1", "item-att").unwrap();
        let binding_att = sample_binding("item-att", &meta_att.task_id, meta_att.execution_gen);

        assert!(
            coord
                .issue_control_id_if_eligible(&PrincipalKey::Local, 9999, &binding_local, false)
                .is_none()
        );

        let local_ws_a = coord.register_ws(PrincipalKey::Local);
        let local_ws_b = coord.register_ws(PrincipalKey::Local);
        let local_conn_a = local_ws_a.connection_id().to_string();
        let local_conn_b = local_ws_b.connection_id().to_string();

        let cid_local_a = coord
            .issue_control_id_if_eligible(
                &PrincipalKey::Local,
                local_ws_a.ws_id(),
                &binding_local,
                false,
            )
            .expect("local A grant");

        assert!(matches!(
            coord.reserve_and_persist_stop(ReserveStopInput {
                db: &db,
                principal: &PrincipalKey::Local,
                caller_connection_id: Some(&local_conn_b),
                control_id: &cid_local_a,
                binding: &binding_local,
            }),
            ReserveStopOutcome::Stale
        ));
        assert!(matches!(
            coord.reserve_and_persist_stop(ReserveStopInput {
                db: &db,
                principal: &PrincipalKey::Local,
                caller_connection_id: None,
                control_id: &cid_local_a,
                binding: &binding_local,
            }),
            ReserveStopOutcome::Stale
        ));

        let mobile_principal = PrincipalKey::Mobile("mob-session-1".to_string());
        let mob_ws_a = coord.register_ws(mobile_principal.clone());
        let mob_ws_b = coord.register_ws(mobile_principal.clone());
        let mob_conn_a = mob_ws_a.connection_id().to_string();
        let mob_conn_b = mob_ws_b.connection_id().to_string();
        let cid_mob_a = coord
            .issue_control_id_if_eligible(&mobile_principal, mob_ws_a.ws_id(), &binding_mob, false)
            .expect("mobile A grant");

        assert!(matches!(
            coord.reserve_and_persist_stop(ReserveStopInput {
                db: &db,
                principal: &mobile_principal,
                caller_connection_id: Some(&mob_conn_b),
                control_id: &cid_mob_a,
                binding: &binding_mob,
            }),
            ReserveStopOutcome::Stale
        ));
        assert!(matches!(
            coord.reserve_and_persist_stop(ReserveStopInput {
                db: &db,
                principal: &PrincipalKey::Local,
                caller_connection_id: Some(&mob_conn_a),
                control_id: &cid_mob_a,
                binding: &binding_mob,
            }),
            ReserveStopOutcome::Stale
        ));

        drop(mob_ws_a);
        assert!(
            !coord
                .inner
                .lock()
                .unwrap()
                .issued_grants
                .contains_key(&cid_mob_a)
        );
        assert!(matches!(
            coord.reserve_and_persist_stop(ReserveStopInput {
                db: &db,
                principal: &mobile_principal,
                caller_connection_id: Some(&mob_conn_a),
                control_id: &cid_mob_a,
                binding: &binding_mob,
            }),
            ReserveStopOutcome::Stale
        ));

        assert!(matches!(
            coord.reserve_and_persist_stop(ReserveStopInput {
                db: &db,
                principal: &PrincipalKey::Local,
                caller_connection_id: Some(&local_conn_a),
                control_id: &cid_local_a,
                binding: &binding_local,
            }),
            ReserveStopOutcome::Reserved(_)
        ));
        let hash_local_a = control_id_sha256(&cid_local_a);
        assert!(coord.matches_winning_grant(WinningGrantCheck {
            session_id: "sess-1",
            item_id: "item-local",
            control_id: &cid_local_a,
            principal: &PrincipalKey::Local,
            caller_connection_id: Some(&local_conn_a),
            expected: &binding_local,
            expected_sha256: &hash_local_a,
        }));
        assert!(!coord.matches_winning_grant(WinningGrantCheck {
            session_id: "sess-1",
            item_id: "item-local",
            control_id: &cid_local_a,
            principal: &PrincipalKey::Local,
            caller_connection_id: Some(&local_conn_b),
            expected: &binding_local,
            expected_sha256: &hash_local_a,
        }));
        assert!(!coord.matches_winning_grant(WinningGrantCheck {
            session_id: "sess-1",
            item_id: "item-local",
            control_id: &cid_local_a,
            principal: &PrincipalKey::Local,
            caller_connection_id: None,
            expected: &binding_local,
            expected_sha256: &hash_local_a,
        }));

        drop(local_ws_a);
        assert!(!coord.matches_winning_grant(WinningGrantCheck {
            session_id: "sess-1",
            item_id: "item-local",
            control_id: &cid_local_a,
            principal: &PrincipalKey::Local,
            caller_connection_id: Some(&local_conn_a),
            expected: &binding_local,
            expected_sha256: &hash_local_a,
        }));
        assert!(
            coord
                .issue_control_id_if_eligible(
                    &PrincipalKey::Local,
                    local_ws_b.ws_id(),
                    &binding_local,
                    false,
                )
                .is_none()
        );

        let attach_principal = PrincipalKey::Attach("attach-1".to_string());
        let att_ws_a = coord.register_ws(attach_principal.clone());
        let att_ws_b = coord.register_ws(attach_principal.clone());
        let att_conn_a = att_ws_a.connection_id().to_string();
        let att_conn_b = att_ws_b.connection_id().to_string();
        let cid_att_a = coord
            .issue_control_id_if_eligible(&attach_principal, att_ws_a.ws_id(), &binding_att, false)
            .expect("attach A grant");

        assert!(matches!(
            coord.reserve_and_persist_stop(ReserveStopInput {
                db: &db,
                principal: &attach_principal,
                caller_connection_id: Some(&att_conn_b),
                control_id: &cid_att_a,
                binding: &binding_att,
            }),
            ReserveStopOutcome::Stale
        ));
        assert!(matches!(
            coord.reserve_and_persist_stop(ReserveStopInput {
                db: &db,
                principal: &attach_principal,
                caller_connection_id: Some(&att_conn_a),
                control_id: &cid_att_a,
                binding: &binding_att,
            }),
            ReserveStopOutcome::Reserved(_)
        ));
        let hash_att_a = control_id_sha256(&cid_att_a);
        assert!(coord.matches_winning_grant(WinningGrantCheck {
            session_id: "sess-1",
            item_id: "item-att",
            control_id: &cid_att_a,
            principal: &attach_principal,
            caller_connection_id: Some(&att_conn_a),
            expected: &binding_att,
            expected_sha256: &hash_att_a,
        }));
        assert!(!coord.matches_winning_grant(WinningGrantCheck {
            session_id: "sess-1",
            item_id: "item-att",
            control_id: &cid_att_a,
            principal: &attach_principal,
            caller_connection_id: Some(&att_conn_b),
            expected: &binding_att,
            expected_sha256: &hash_att_a,
        }));

        drop(att_ws_a);
        assert!(!coord.matches_winning_grant(WinningGrantCheck {
            session_id: "sess-1",
            item_id: "item-att",
            control_id: &cid_att_a,
            principal: &attach_principal,
            caller_connection_id: Some(&att_conn_a),
            expected: &binding_att,
            expected_sha256: &hash_att_a,
        }));

        drop(att_ws_b);
        drop(mob_ws_b);
        drop(local_ws_b);
    }
}
