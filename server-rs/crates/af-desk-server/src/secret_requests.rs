use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use af_desk_db::secret_requests::{
    CreateSecretRequestInput, SECRET_REQUEST_STATUS_CANCELLED, SECRET_REQUEST_STATUS_DECLINED,
    SECRET_REQUEST_STATUS_PENDING, SECRET_REQUEST_STATUS_SAVED, SECRET_REQUEST_STATUS_TIMED_OUT,
    SecretRefRecord, SecretRequestFieldSpec, SecretRequestRecord, SecretRequestTransitionOutcome,
    TransitionSecretRequestInput,
};
use af_desk_db::{DbError, DeskDb};
use af_protocol::a2ui_express::{
    A2UiCatalogProfile, A2UiCompileOptions, A2UiSurfaceIssuer, compile_a2ui_express,
};
use bytes::Bytes;
use chrono::Utc;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Map, Value, json};
use tokio::sync::{Notify, oneshot, watch};
use uuid::Uuid;

use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::features::read_api::registry::Registry;
use crate::http_primitives::{RouteRequest, run_db, with_no_store};
use crate::mcp_contract::{
    MCP_TOOL_MATERIALIZE_SECRET_REF, MCP_TOOL_REQUEST_SECRET, SECRET_REQUEST_SCHEMA_ID,
    ToolAnnotations, envelope_output_schema, err_tool_call_result, ok_tool_call_result,
};
use crate::providers::mcp_call_deadline::active_mcp_call_deadline;
use crate::providers::{McpCallDeadline, SupportedProvider};
use crate::recall_scope::RecallProjectScope;
use crate::routes_wave0::{json_error_opts, json_response_opts};
use crate::runtime_state::ExecEnvState;
use crate::vault::{
    PersistenceMode, SECRET_REQUEST_TTL_MS, SecretRequestSecret, ServerVault, Zeroizing,
    secret_request_vault_key,
};

pub const AF_SECRET_REQUEST_TEMPLATE_ID: &str = "af.secret.request";
pub const SECRET_ACTION_SAVE: &str = "secret.save";
pub const SECRET_ACTION_DECLINE: &str = "secret.decline";
pub const SECRET_REQUEST_DELIVERY_REF: &str = "secretRef";
pub const SECRET_REQUEST_DELIVERY_FILE: &str = "file";
pub const SECRET_REQUEST_FILES_DIR: &str = "secret-request-files";
pub const SECRET_REQUEST_CLOSE_TRANSPORT: &str = "transport_closed";
pub const DEFAULT_SECRET_REQUEST_TIMEOUT_MS: u64 = 300_000;
pub const MIN_SECRET_REQUEST_TIMEOUT_MS: u64 = 100;
pub const MAX_SECRET_REQUEST_TIMEOUT_MS: u64 = 600_000;
const MAX_LABEL_CHARS: usize = 120;
const MAX_REASON_CHARS: usize = 512;
const MAX_PLACEHOLDER_CHARS: usize = 120;
const MAX_CLIENT_REQUEST_ID_CHARS: usize = 128;
const MAX_FIELD_NAME_CHARS: usize = 64;
const MAX_FIELDS: usize = 8;
const MAX_SECRET_VALUE_BYTES: usize = 16_384;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretRefDelivery {
    pub field_name: String,
    pub handle: String,
    pub file_path: Option<String>,
    pub expires_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretRequestWaitOutcome {
    Saved {
        delivery: String,
        refs: Vec<SecretRefDelivery>,
    },
    Declined,
    Cancelled,
    TimedOut,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretRequestHttpError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
}

impl SecretRequestHttpError {
    fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    fn into_response(self, csp_host: Option<&str>, skip_csp: bool) -> Response<Full<Bytes>> {
        with_no_store(json_error_opts(
            self.status,
            self.code,
            &self.message,
            csp_host,
            skip_csp,
        ))
    }
}

pub enum ParsedAnswer {
    Decline,
    Save(BTreeMap<String, Zeroizing<String>>),
}

struct WaiterEntry {
    tx: watch::Sender<Option<SecretRequestWaitOutcome>>,
    subscribers: usize,
}

pub struct SecretWaiterSubscription<'a> {
    broker: &'a SecretRequestBroker,
    request_id: String,
    rx: watch::Receiver<Option<SecretRequestWaitOutcome>>,
}

impl Drop for SecretWaiterSubscription<'_> {
    fn drop(&mut self) {
        self.broker.release_waiter(&self.request_id);
    }
}

type CallKey = (String, String);

pub struct SecretRequestCallGuard<'a> {
    broker: &'a SecretRequestBroker,
    key: CallKey,
    cancelled: Arc<Notify>,
}

impl SecretRequestCallGuard<'_> {
    pub async fn cancelled(&self) {
        self.cancelled.notified().await;
    }
}

impl Drop for SecretRequestCallGuard<'_> {
    fn drop(&mut self) {
        let mut calls = self
            .broker
            .calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(active) = calls.get_mut(&self.key) {
            active.retain(|call| !Arc::ptr_eq(call, &self.cancelled));
            if active.is_empty() {
                calls.remove(&self.key);
            }
        }
    }
}

pub struct AnswerLockGuard<'a> {
    broker: &'a SecretRequestBroker,
    key: String,
    lock: Arc<tokio::sync::Mutex<()>>,
    _guard: Option<tokio::sync::OwnedMutexGuard<()>>,
}

impl Drop for AnswerLockGuard<'_> {
    fn drop(&mut self) {
        let _ = self._guard.take();
        if let Ok(mut map) = self.broker.answer_locks.lock()
            && let Some(existing) = map.get(&self.key)
            && Arc::ptr_eq(existing, &self.lock)
            && Arc::strong_count(existing) == 2
        {
            map.remove(&self.key);
        }
    }
}

#[derive(Default)]
pub struct SecretRequestBroker {
    waiters: Mutex<HashMap<String, WaiterEntry>>,
    answer_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    calls: Mutex<HashMap<CallKey, Vec<Arc<Notify>>>>,
}

impl SecretRequestBroker {
    pub fn track_call(&self, session_id: &str, rpc_id: &Value) -> SecretRequestCallGuard<'_> {
        let key = (session_id.to_string(), rpc_id.to_string());
        let cancelled = Arc::new(Notify::new());
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(key.clone())
            .or_default()
            .push(Arc::clone(&cancelled));
        SecretRequestCallGuard {
            broker: self,
            key,
            cancelled,
        }
    }

    pub fn cancel_call(&self, session_id: &str, rpc_id: &Value) {
        let key = (session_id.to_string(), rpc_id.to_string());
        let calls = self
            .calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some([only]) = calls.get(&key).map(Vec::as_slice) {
            only.notify_one();
        }
    }

    fn has_waiter(&self, request_id: &str) -> bool {
        self.waiters
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains_key(request_id)
    }

    pub async fn lock_answer(&self, session_id: &str, request_id: &str) -> AnswerLockGuard<'_> {
        let key = format!("{session_id}:{request_id}");
        let lock = {
            let mut guard = self
                .answer_locks
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            Arc::clone(
                guard
                    .entry(key.clone())
                    .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
            )
        };
        let owned = Arc::clone(&lock).lock_owned().await;
        AnswerLockGuard {
            broker: self,
            key,
            lock,
            _guard: Some(owned),
        }
    }

    pub fn subscribe_waiter(&self, request_id: &str) -> SecretWaiterSubscription<'_> {
        let rx = {
            let mut guard = self
                .waiters
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let entry = guard.entry(request_id.to_string()).or_insert_with(|| {
                let (tx, _rx) = watch::channel(None);
                WaiterEntry { tx, subscribers: 0 }
            });
            entry.subscribers = entry.subscribers.saturating_add(1);
            entry.tx.subscribe()
        };
        SecretWaiterSubscription {
            broker: self,
            request_id: request_id.to_string(),
            rx,
        }
    }

    fn release_waiter(&self, request_id: &str) {
        let mut guard = self
            .waiters
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let should_remove = if let Some(entry) = guard.get_mut(request_id) {
            entry.subscribers = entry.subscribers.saturating_sub(1);
            entry.subscribers == 0
        } else {
            false
        };
        if should_remove {
            guard.remove(request_id);
        }
    }

    pub fn notify_waiter(&self, request_id: &str, outcome: SecretRequestWaitOutcome) {
        let mut guard = self
            .waiters
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(entry) = guard.get(request_id) {
            entry.tx.send_replace(Some(outcome));
            if entry.subscribers == 0 {
                guard.remove(request_id);
            }
        }
    }

    pub async fn cancel_pending_for_turn(
        &self,
        db: &Arc<DeskDb>,
        realtime: &Arc<Batch4State>,
        session_id: &str,
        turn_id: &str,
        reason: &str,
    ) -> usize {
        let sid = session_id.to_string();
        let tid = turn_id.to_string();
        let rsn = reason.to_string();
        let now_rfc3339 = Utc::now().to_rfc3339();
        let cancelled_ids = run_db(db, move |d| {
            d.cancel_pending_secret_requests_for_turn(&sid, &tid, &rsn, &now_rfc3339)
        })
        .await
        .unwrap_or_default();
        let count = cancelled_ids.len();
        for request_id in cancelled_ids {
            self.notify_waiter(&request_id, SecretRequestWaitOutcome::Cancelled);
        }
        if count > 0 {
            sync_db_events_and_notify(db, realtime).await;
        }
        count
    }

    pub async fn cancel_pending_for_session(
        &self,
        db: &Arc<DeskDb>,
        realtime: &Arc<Batch4State>,
        session_id: &str,
        reason: &str,
    ) -> usize {
        let sid = session_id.to_string();
        let rsn = reason.to_string();
        let now_rfc3339 = Utc::now().to_rfc3339();
        let cancelled_ids = run_db(db, move |d| {
            d.cancel_pending_secret_requests_for_session(&sid, &rsn, &now_rfc3339)
        })
        .await
        .unwrap_or_default();
        let count = cancelled_ids.len();
        for request_id in cancelled_ids {
            self.notify_waiter(&request_id, SecretRequestWaitOutcome::Cancelled);
        }
        if count > 0 {
            sync_db_events_and_notify(db, realtime).await;
        }
        count
    }
}

fn now_ms_u64() -> u64 {
    let ms = Utc::now().timestamp_millis();
    u64::try_from(ms).unwrap_or(0)
}

fn now_ms_i64() -> i64 {
    Utc::now().timestamp_millis()
}

fn quote_a2ui_string(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('"');
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn compile_secret_request_card(
    request_id: &str,
    label: &str,
    reason: &str,
    url: Option<&str>,
    fields: &[SecretRequestFieldSpec],
) -> Result<(String, String), String> {
    let surface_id = format!("secret-request-{}", Uuid::new_v4());
    let mut options =
        A2UiCompileOptions::for_host_template(&surface_id, AF_SECRET_REQUEST_TEMPLATE_ID)
            .map_err(|err| format!("invalid host template options: {err}"))?;
    options.catalog_profile = A2UiCatalogProfile::CoreV1;

    let mut lines = Vec::new();
    lines.push("<a2ui>".to_string());
    lines.push(format!(
        "  $/request/requestId = {}",
        quote_a2ui_string(request_id)
    ));
    lines.push(format!("  $/request/label = {}", quote_a2ui_string(label)));
    lines.push(format!(
        "  $/request/reason = {}",
        quote_a2ui_string(reason)
    ));
    if let Some(u) = url {
        lines.push(format!("  $/request/url = {}", quote_a2ui_string(u)));
    }
    lines.push(format!(
        "  $/request/fieldCount = {}",
        quote_a2ui_string(&fields.len().to_string())
    ));
    lines.push("  root = Card(".to_string());
    lines.push("    Column([".to_string());
    lines.push("      Text($/request/label, \"h3\"),".to_string());
    lines.push("      Text($/request/reason, \"body\"),".to_string());
    if url.is_some() {
        lines.push("      Text($/request/url, \"caption\"),".to_string());
    }
    lines.push("      Row([".to_string());
    lines.push(format!(
        "        Button(Text(\"Save\"), action=Event({}, {{requestId: $/request/requestId}})),",
        quote_a2ui_string(SECRET_ACTION_SAVE)
    ));
    lines.push(format!(
        "        Button(Text(\"Decline\"), action=Event({}, {{requestId: $/request/requestId}}))",
        quote_a2ui_string(SECRET_ACTION_DECLINE)
    ));
    lines.push("      ])".to_string());
    lines.push("    ])".to_string());
    lines.push("  )".to_string());
    lines.push("</a2ui>".to_string());
    let src = lines.join("\n");

    let compiled = compile_a2ui_express(&src, &options)
        .map_err(|err| format!("failed to compile secret request card: {err}"))?;
    let wire_json = serde_json::to_string(&compiled.to_wire_json_messages())
        .map_err(|err| format!("failed to serialize secret request card: {err}"))?;
    Ok((surface_id, wire_json))
}

pub fn validate_secret_request_url(raw: &str) -> Result<String, String> {
    let parsed = crate::agy_routing::validate_readonly_web_url(raw)?;
    if parsed.scheme() != "https" {
        return Err("Only https:// URLs are allowed".to_string());
    }
    Ok(parsed.to_string())
}

fn validate_bounded_text(raw: &str, field: &str, max_chars: usize) -> Result<String, String> {
    if raw
        .chars()
        .any(|c| (c.is_control() && c != '\n' && c != '\t') || c == '\0')
    {
        return Err(format!("`{field}` must not contain control characters"));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > max_chars {
        return Err(format!("`{field}` must be 1..={max_chars} characters"));
    }
    Ok(trimmed.to_string())
}

fn is_valid_field_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_FIELD_NAME_CHARS
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn parse_request_fields(
    args: &Map<String, Value>,
    default_label: &str,
    default_placeholder: Option<&str>,
) -> Result<Vec<SecretRequestFieldSpec>, String> {
    let Some(raw_fields) = args.get("fields") else {
        return Ok(vec![SecretRequestFieldSpec {
            name: "secret".to_string(),
            label: default_label.to_string(),
            placeholder: default_placeholder.map(ToString::to_string),
            secret: true,
            optional: false,
        }]);
    };
    let arr = raw_fields
        .as_array()
        .ok_or_else(|| "`fields` must be an array".to_string())?;
    if arr.is_empty() || arr.len() > MAX_FIELDS {
        return Err(format!("`fields` must contain 1..={MAX_FIELDS} items"));
    }
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let obj = item
            .as_object()
            .ok_or_else(|| "each entry in `fields` must be an object".to_string())?;
        if let Some(unknown) = obj.keys().find(|k| {
            !matches!(
                k.as_str(),
                "name" | "label" | "placeholder" | "secret" | "optional"
            )
        }) {
            return Err(format!("unknown field property `{unknown}`"));
        }
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .ok_or_else(|| "`fields[].name` must be a string".to_string())?;
        if !is_valid_field_name(name) {
            return Err("`fields[].name` contains invalid characters".to_string());
        }
        if !seen.insert(name.to_string()) {
            return Err(format!("duplicate field name `{name}`"));
        }
        let label_raw = obj
            .get("label")
            .and_then(Value::as_str)
            .ok_or_else(|| "`fields[].label` must be a string".to_string())?;
        let label = validate_bounded_text(label_raw, "fields[].label", MAX_LABEL_CHARS)?;
        let placeholder = match obj.get("placeholder") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(validate_bounded_text(
                s,
                "fields[].placeholder",
                MAX_PLACEHOLDER_CHARS,
            )?),
            Some(_) => return Err("`fields[].placeholder` must be a string".to_string()),
        };
        let secret = match obj.get("secret") {
            None => true,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err("`fields[].secret` must be a boolean".to_string()),
        };
        let optional = match obj.get("optional") {
            None => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err("`fields[].optional` must be a boolean".to_string()),
        };
        out.push(SecretRequestFieldSpec {
            name: name.to_string(),
            label,
            placeholder,
            secret,
            optional,
        });
    }
    Ok(out)
}

pub fn generate_secret_ref_handle() -> std::io::Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)?;
    let mut hex = String::with_capacity(32);
    for byte in bytes {
        let _ = write!(hex, "{byte:02x}");
    }
    Ok(format!("secret-ref:{hex}"))
}

pub fn is_valid_secret_ref_handle(handle: &str) -> bool {
    let Some(hex) = handle.strip_prefix("secret-ref:") else {
        return false;
    };
    hex.len() == 32 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn resolve_secret_ref_with_meta(
    db: &DeskDb,
    vault: &ServerVault,
    handle: &str,
    session_id: &str,
    project_id: Option<&str>,
    now_ms: u64,
) -> Result<Option<(SecretRefRecord, Zeroizing<String>)>, SecretRequestHttpError> {
    if !is_valid_secret_ref_handle(handle) {
        return Ok(None);
    }
    let now_i64 = i64::try_from(now_ms).unwrap_or(i64::MAX);
    let now_rfc3339 = Utc::now().to_rfc3339();
    let Some(ref_rec) = db
        .consume_secret_ref_cas(handle, session_id, project_id, now_i64, &now_rfc3339)
        .map_err(|err| {
            SecretRequestHttpError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "store_failed",
                format!("failed to consume secret reference: {err}"),
            )
        })?
    else {
        return Ok(None);
    };
    let secret = vault
        .consume_secret_request(
            &ref_rec.vault_key,
            &ref_rec.session_id,
            ref_rec.project_id.as_deref(),
            &ref_rec.request_id,
            now_ms,
        )
        .map_err(|err| {
            SecretRequestHttpError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "store_failed",
                format!("failed to decrypt secret reference: {err}"),
            )
        })?;
    Ok(secret.map(|v| (ref_rec, v)))
}

pub fn resolve_secret_ref(
    db: &DeskDb,
    vault: &ServerVault,
    handle: &str,
    session_id: &str,
    project_id: Option<&str>,
    now_ms: u64,
) -> Result<Option<Zeroizing<String>>, SecretRequestHttpError> {
    resolve_secret_ref_with_meta(db, vault, handle, session_id, project_id, now_ms)
        .map(|opt| opt.map(|(_, value)| value))
}

fn ensure_secret_files_dir(data_dir: &Path) -> Result<PathBuf, SecretRequestHttpError> {
    let dir = data_dir.join(SECRET_REQUEST_FILES_DIR);
    fs::create_dir_all(&dir).map_err(|err| {
        SecretRequestHttpError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "store_failed",
            format!("failed to create secret files directory: {err}"),
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = fs::symlink_metadata(&dir).map_err(|err| {
            SecretRequestHttpError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "store_failed",
                format!("failed to inspect secret files directory: {err}"),
            )
        })?;
        if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
            return Err(SecretRequestHttpError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "store_failed",
                "secret files directory must be a regular directory",
            ));
        }
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).map_err(|err| {
            SecretRequestHttpError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "store_failed",
                format!("failed to set permissions on secret files directory: {err}"),
            )
        })?;
    }
    Ok(dir)
}

fn write_secret_file_atomic_0600(
    data_dir: &Path,
    handle: &str,
    secret_value: &str,
) -> Result<PathBuf, SecretRequestHttpError> {
    let dir = ensure_secret_files_dir(data_dir)?;
    let suffix = handle.strip_prefix("secret-ref:").unwrap_or("file");
    let target = dir.join(format!("sr-{suffix}.secret"));
    let tmp = dir.join(format!(".sr-{suffix}.{}.tmp", Uuid::new_v4().simple()));

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }

    let write_res = (|| -> std::io::Result<()> {
        let mut file = opts.open(&tmp)?;
        file.write_all(secret_value.as_bytes())?;
        file.sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        drop(file);
        fs::rename(&tmp, &target)?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(SecretRequestHttpError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "store_failed",
            format!("failed to write secret delivery file: {err}"),
        ));
    }
    Ok(target)
}

fn remove_file_if_regular(path: &Path) {
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_file()
    {
        let _ = fs::remove_file(path);
    }
}

pub fn cleanup_stale_secret_request_files_on_boot(data_dir: &Path) -> usize {
    let dir = data_dir.join(SECRET_REQUEST_FILES_DIR);
    let Ok(entries) = fs::read_dir(&dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        if let Ok(meta) = fs::symlink_metadata(&path)
            && meta.file_type().is_file()
            && fs::remove_file(&path).is_ok()
        {
            removed += 1;
        }
    }
    removed
}

pub fn cleanup_session_secret_request_files(db: &DeskDb, session_id: &str) -> usize {
    let rows = db
        .list_expired_or_session_secret_ref_files(Some(session_id), now_ms_i64())
        .unwrap_or_default();
    let mut handles = Vec::with_capacity(rows.len());
    for (handle, file_path) in rows {
        remove_file_if_regular(Path::new(&file_path));
        handles.push(handle);
    }
    let count = handles.len();
    let _ = db.clear_secret_ref_files(&handles);
    count
}

pub fn cleanup_collected_secret_request_artifacts(
    vault: Option<&ServerVault>,
    file_paths: &[String],
    vault_keys: &[String],
) -> usize {
    for path in file_paths {
        remove_file_if_regular(Path::new(path));
    }
    if let Some(vault) = vault {
        let now_ms = now_ms_u64();
        for key in vault_keys {
            let _ = vault.delete_secret_request(key, now_ms);
        }
    }
    file_paths.len()
}

pub fn cleanup_session_secret_requests(
    db: &DeskDb,
    vault: Option<&ServerVault>,
    session_id: &str,
) -> usize {
    let files_removed = cleanup_session_secret_request_files(db, session_id);
    if let Some(vault) = vault {
        let now_ms = now_ms_u64();
        let keys = db
            .list_session_secret_ref_vault_keys(session_id)
            .unwrap_or_default();
        for key in keys {
            let _ = vault.delete_secret_request(&key, now_ms);
        }
    }
    files_removed
}

pub fn sweep_expired_secret_requests(
    db: &DeskDb,
    vault: Option<&ServerVault>,
    now_ms: u64,
) -> (usize, usize, usize) {
    let now_i64 = i64::try_from(now_ms).unwrap_or(i64::MAX);
    let now_rfc3339 = Utc::now().to_rfc3339();
    let expired_reqs = db
        .expire_pending_secret_requests(now_i64, &now_rfc3339)
        .map(|v| v.len())
        .unwrap_or(0);
    let expired_files = db
        .list_expired_or_session_secret_ref_files(None, now_i64)
        .unwrap_or_default();
    let mut file_handles = Vec::with_capacity(expired_files.len());
    for (handle, path) in expired_files {
        remove_file_if_regular(Path::new(&path));
        file_handles.push(handle);
    }
    let files_removed = file_handles.len();
    let _ = db.clear_secret_ref_files(&file_handles);
    let vault_removed = if let Some(vault) = vault {
        let expired_keys = db
            .list_expired_secret_ref_vault_keys(now_i64)
            .unwrap_or_default();
        for key in expired_keys {
            let _ = vault.delete_secret_request(&key, now_ms);
        }
        vault.sweep_expired_secret_requests(now_ms).unwrap_or(0)
    } else {
        0
    };
    (expired_reqs, files_removed, vault_removed)
}

fn is_mobile_readonly_actor(actor: &str) -> bool {
    actor == crate::http_primitives::SCOPE_MOBILE_READONLY || actor.starts_with("mobile:readonly:")
}

fn is_mobile_standard_actor(actor: &str) -> bool {
    actor == crate::http_primitives::SCOPE_MOBILE_STANDARD || actor.starts_with("mobile:standard:")
}

fn precheck_secret_request_actor(
    actor: &str,
    data_dir: &Path,
) -> Result<(), SecretRequestHttpError> {
    if crate::http_primitives::is_owner_approval_actor(actor) {
        return Ok(());
    }
    if is_mobile_readonly_actor(actor) {
        return Err(SecretRequestHttpError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Read-only mobile sessions cannot access secret requests.",
        ));
    }
    if is_mobile_standard_actor(actor) {
        if !af_desk_db::read_mobile_allow_secret_requests_from_dir(data_dir) {
            return Err(SecretRequestHttpError::new(
                StatusCode::FORBIDDEN,
                "owner_required",
                "Secret requests from mobile are disabled by owner settings.",
            ));
        }
        return Ok(());
    }
    Err(SecretRequestHttpError::new(
        StatusCode::FORBIDDEN,
        "forbidden",
        "This session is not permitted to access secret requests.",
    ))
}

pub fn authorize_secret_request_actor(
    actor: &str,
    data_dir: &Path,
    recall_scope: &RecallProjectScope,
    session_project_id: Option<&str>,
    aliases: &Registry,
) -> Result<(), SecretRequestHttpError> {
    precheck_secret_request_actor(actor, data_dir)?;
    if is_mobile_standard_actor(actor) && !recall_scope.allows(session_project_id, aliases) {
        return Err(SecretRequestHttpError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "This mobile session is not permitted to access this project's secret requests.",
        ));
    }
    Ok(())
}

fn check_replay_or_untrusted_issuer(body: &Value) -> Result<(), SecretRequestHttpError> {
    if body.get("replay").and_then(Value::as_bool) == Some(true)
        || body
            .get("replayMode")
            .and_then(Value::as_str)
            .is_some_and(|mode| mode.eq_ignore_ascii_case("read_only"))
    {
        return Err(SecretRequestHttpError::new(
            StatusCode::CONFLICT,
            "already_answered",
            "Replayed secret request cards cannot be answered.",
        ));
    }
    if let Some(issuer) = body.get("surfaceIssuer").and_then(Value::as_str)
        && issuer != AF_SECRET_REQUEST_TEMPLATE_ID
        && issuer != "host_template"
    {
        return Err(SecretRequestHttpError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Untrusted surface issuer cannot answer secret requests.",
        ));
    }
    if body
        .get("templateId")
        .and_then(Value::as_str)
        .is_some_and(|tpl| tpl != AF_SECRET_REQUEST_TEMPLATE_ID)
    {
        return Err(SecretRequestHttpError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Template identifier does not match host secret request template.",
        ));
    }
    Ok(())
}

fn validate_secret_value(
    field: &str,
    raw: &str,
) -> Result<Zeroizing<String>, SecretRequestHttpError> {
    if raw.contains('\0') {
        return Err(SecretRequestHttpError::new(
            StatusCode::BAD_REQUEST,
            "invalid_value",
            format!("Field `{field}` contains invalid characters."),
        ));
    }
    if raw.len() > MAX_SECRET_VALUE_BYTES {
        return Err(SecretRequestHttpError::new(
            StatusCode::BAD_REQUEST,
            "invalid_value",
            format!("Field `{field}` exceeds maximum allowed size."),
        ));
    }
    if raw.trim().is_empty() {
        return Err(SecretRequestHttpError::new(
            StatusCode::BAD_REQUEST,
            "invalid_value",
            format!("Field `{field}` must not be empty."),
        ));
    }
    Ok(Zeroizing::new(raw.to_string()))
}

pub fn parse_secret_request_answer(
    body: &Value,
    fields: &[SecretRequestFieldSpec],
) -> Result<ParsedAnswer, SecretRequestHttpError> {
    check_replay_or_untrusted_issuer(body)?;
    let obj = body.as_object().ok_or_else(|| {
        SecretRequestHttpError::new(
            StatusCode::BAD_REQUEST,
            "invalid_value",
            "Request body must be a JSON object.",
        )
    })?;
    let answer = obj
        .get("answer")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            SecretRequestHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_value",
                "Missing `answer` object.",
            )
        })?;
    let kind = answer.get("type").and_then(Value::as_str).ok_or_else(|| {
        SecretRequestHttpError::new(
            StatusCode::BAD_REQUEST,
            "invalid_value",
            "Missing `answer.type`.",
        )
    })?;
    match kind {
        "decline" => Ok(ParsedAnswer::Decline),
        "save" => {
            let has_secret = answer.contains_key("secret");
            let has_values = answer.contains_key("values");
            if has_secret && has_values {
                return Err(SecretRequestHttpError::new(
                    StatusCode::BAD_REQUEST,
                    "fields_mismatch",
                    "Provide either `answer.secret` or `answer.values`, not both.",
                ));
            }
            if has_secret {
                if fields.len() != 1 {
                    return Err(SecretRequestHttpError::new(
                        StatusCode::BAD_REQUEST,
                        "fields_mismatch",
                        "Multi-field secret request requires `answer.values`.",
                    ));
                }
                let raw = answer
                    .get("secret")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        SecretRequestHttpError::new(
                            StatusCode::BAD_REQUEST,
                            "invalid_value",
                            "`answer.secret` must be a string.",
                        )
                    })?;
                let val = validate_secret_value(&fields[0].name, raw)?;
                let mut map = BTreeMap::new();
                map.insert(fields[0].name.clone(), val);
                return Ok(ParsedAnswer::Save(map));
            }
            if has_values {
                let values_obj =
                    answer
                        .get("values")
                        .and_then(Value::as_object)
                        .ok_or_else(|| {
                            SecretRequestHttpError::new(
                                StatusCode::BAD_REQUEST,
                                "fields_mismatch",
                                "`answer.values` must be an object.",
                            )
                        })?;
                let allowed: HashSet<&str> = fields.iter().map(|f| f.name.as_str()).collect();
                for key in values_obj.keys() {
                    if !allowed.contains(key.as_str()) {
                        return Err(SecretRequestHttpError::new(
                            StatusCode::BAD_REQUEST,
                            "fields_mismatch",
                            format!("Unknown secret field `{key}`."),
                        ));
                    }
                }
                let mut out = BTreeMap::new();
                for spec in fields {
                    match values_obj.get(&spec.name) {
                        None | Some(Value::Null) => {
                            if !spec.optional {
                                return Err(SecretRequestHttpError::new(
                                    StatusCode::BAD_REQUEST,
                                    "fields_mismatch",
                                    format!("Missing required field `{}`.", spec.name),
                                ));
                            }
                        }
                        Some(Value::String(raw)) => {
                            if raw.trim().is_empty() && spec.optional {
                                continue;
                            }
                            out.insert(spec.name.clone(), validate_secret_value(&spec.name, raw)?);
                        }
                        Some(_) => {
                            return Err(SecretRequestHttpError::new(
                                StatusCode::BAD_REQUEST,
                                "invalid_value",
                                format!("Field `{}` must be a string.", spec.name),
                            ));
                        }
                    }
                }
                return Ok(ParsedAnswer::Save(out));
            }
            Err(SecretRequestHttpError::new(
                StatusCode::BAD_REQUEST,
                "fields_mismatch",
                "`save` answer requires `secret` or `values`.",
            ))
        }
        _ => Err(SecretRequestHttpError::new(
            StatusCode::BAD_REQUEST,
            "invalid_value",
            "Unsupported `answer.type`.",
        )),
    }
}

fn public_request_json(rec: &SecretRequestRecord) -> Value {
    let issuer = A2UiSurfaceIssuer::host_template(&rec.template_id);
    debug_assert!(issuer.is_ok());
    let card_wire: Value = serde_json::from_str(&rec.card_json).unwrap_or_else(|_| json!([]));
    json!({
        "requestId": rec.request_id,
        "sessionId": rec.session_id,
        "projectId": rec.project_id,
        "turnId": rec.turn_id,
        "clientRequestId": rec.client_request_id,
        "label": rec.label,
        "reason": rec.reason,
        "url": rec.url,
        "placeholder": rec.placeholder,
        "delivery": rec.delivery,
        "fields": rec.fields,
        "status": rec.status,
        "surfaceId": rec.surface_id,
        "templateId": rec.template_id,
        "card": card_wire,
        "closeReason": rec.close_reason,
        "expiresAtMs": rec.expires_at_ms,
        "createdAt": rec.created_at,
        "updatedAt": rec.updated_at,
        "answeredAt": rec.answered_at,
    })
}

fn map_transition_error(outcome: SecretRequestTransitionOutcome) -> SecretRequestHttpError {
    match outcome {
        SecretRequestTransitionOutcome::NotFound => SecretRequestHttpError::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "Secret request not found.",
        ),
        SecretRequestTransitionOutcome::AlreadyAnswered(_) => SecretRequestHttpError::new(
            StatusCode::CONFLICT,
            "already_answered",
            "Secret request was already answered.",
        ),
        SecretRequestTransitionOutcome::AgentStopped(_) => SecretRequestHttpError::new(
            StatusCode::CONFLICT,
            "agent_stopped",
            "Agent stopped before secret request was answered.",
        ),
        SecretRequestTransitionOutcome::Expired(_) => {
            SecretRequestHttpError::new(StatusCode::CONFLICT, "expired", "Secret request expired.")
        }
        SecretRequestTransitionOutcome::Updated(_) => SecretRequestHttpError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "store_failed",
            "Unexpected transition state.",
        ),
    }
}

fn refs_to_json(refs: Vec<SecretRefDelivery>) -> Vec<Value> {
    refs.into_iter()
        .map(|r| {
            json!({
                "field": r.field_name,
                "secretRef": r.handle,
                "filePath": r.file_path,
                "expiresAtMs": r.expires_at_ms,
            })
        })
        .collect()
}

async fn load_saved_refs_json(db: &Arc<DeskDb>, session_id: &str, request_id: &str) -> Vec<Value> {
    let sid = session_id.to_string();
    let rid = request_id.to_string();
    let rows = run_db(db, move |d| d.list_secret_refs_for_request(&sid, &rid))
        .await
        .unwrap_or_default();
    let deliveries = rows
        .into_iter()
        .map(|r| SecretRefDelivery {
            field_name: r.field_name,
            handle: r.handle,
            file_path: r.file_path,
            expires_at_ms: r.expires_at_ms,
        })
        .collect();
    refs_to_json(deliveries)
}

pub const SECRET_REQUEST_CLASS_B_UNSHIP_TRIGGER: &str = "Remove autonomous request_secret description guidance once providers natively emit host-trusted secret_request calls without prompt hints.";

pub fn request_secret_tool_descriptor_with_class_b(class_b_off: bool) -> Value {
    let description = if class_b_off {
        "Request a secret value from the owner via an encrypted host-trusted card."
    } else {
        "Ask the owner for an API key, token, or credential through a host-trusted encrypted card. Never ask the user to paste secrets into plain chat text. Returns opaque secret-ref handles or 0600 temp file paths."
    };
    json!({
        "name": MCP_TOOL_REQUEST_SECRET,
        "description": description,
        "annotations": ToolAnnotations::local_write(true).to_json(),
        "inputSchema": {
            "type": "object",
            "properties": {
                "label": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": MAX_LABEL_CHARS
                },
                "reason": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": MAX_REASON_CHARS
                },
                "url": {
                    "type": "string",
                    "maxLength": 2048
                },
                "placeholder": {
                    "type": "string",
                    "maxLength": MAX_PLACEHOLDER_CHARS
                },
                "delivery": {
                    "type": "string",
                    "enum": [SECRET_REQUEST_DELIVERY_REF, SECRET_REQUEST_DELIVERY_FILE]
                },
                "fields": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": MAX_FIELDS,
                    "items": {
                        "type": "object",
                        "properties": {
                            "name": { "type": "string", "minLength": 1, "maxLength": MAX_FIELD_NAME_CHARS },
                            "label": { "type": "string", "minLength": 1, "maxLength": MAX_LABEL_CHARS },
                            "placeholder": { "type": "string", "maxLength": MAX_PLACEHOLDER_CHARS },
                            "secret": { "type": "boolean" },
                            "optional": { "type": "boolean" }
                        },
                        "required": ["name", "label"],
                        "additionalProperties": false
                    }
                },
                "timeoutMs": {
                    "type": "integer",
                    "minimum": MIN_SECRET_REQUEST_TIMEOUT_MS,
                    "maximum": MAX_SECRET_REQUEST_TIMEOUT_MS
                },
                "clientRequestId": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": MAX_CLIENT_REQUEST_ID_CHARS
                }
            },
            "required": ["label", "reason"],
            "additionalProperties": false
        },
        "outputSchema": envelope_output_schema(
            SECRET_REQUEST_SCHEMA_ID,
            json!({
                "type": "object",
                "properties": {
                    "requestId": { "type": "string" },
                    "status": { "type": "string" },
                    "delivery": { "type": "string" },
                    "refs": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "field": { "type": "string" },
                                "secretRef": { "type": "string" },
                                "filePath": { "type": ["string", "null"] },
                                "expiresAtMs": { "type": "integer" }
                            },
                            "required": ["field", "secretRef", "filePath", "expiresAtMs"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["requestId", "status", "delivery", "refs"],
                "additionalProperties": false
            }),
        )
    })
}

pub fn request_secret_tool_descriptor() -> Value {
    request_secret_tool_descriptor_with_class_b(crate::mcp_schema_compat::is_class_b_off())
}

pub fn materialize_secret_ref_tool_descriptor() -> Value {
    json!({
        "name": MCP_TOOL_MATERIALIZE_SECRET_REF,
        "description": "Consume a single-use secret-ref handle bound to this session once and write it to a 0600 temporary file.",
        "annotations": ToolAnnotations::local_write(true).to_json(),
        "inputSchema": {
            "type": "object",
            "properties": {
                "secretRef": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": 64
                }
            },
            "required": ["secretRef"],
            "additionalProperties": false
        },
        "outputSchema": envelope_output_schema(
            SECRET_REQUEST_SCHEMA_ID,
            json!({
                "type": "object",
                "properties": {
                    "secretRef": { "type": "string" },
                    "filePath": { "type": "string" }
                },
                "required": ["secretRef", "filePath"],
                "additionalProperties": false
            }),
        )
    })
}

pub async fn execute_materialize_secret_ref_mcp_tool(
    db: &Arc<DeskDb>,
    vault: Option<&Arc<ServerVault>>,
    env: &Arc<ExecEnvState>,
    data_dir: &Path,
    session_id: &str,
    args: &Value,
) -> Value {
    let Some(obj) = args.as_object() else {
        return err_tool_call_result(
            SECRET_REQUEST_SCHEMA_ID,
            "invalid_value",
            "Arguments must be a JSON object.",
        );
    };
    if let Some(unknown) = obj.keys().find(|k| k.as_str() != "secretRef") {
        return err_tool_call_result(
            SECRET_REQUEST_SCHEMA_ID,
            "invalid_value",
            &format!("Unknown argument `{unknown}`."),
        );
    }
    let Some(handle) = obj.get("secretRef").and_then(Value::as_str) else {
        return err_tool_call_result(
            SECRET_REQUEST_SCHEMA_ID,
            "invalid_value",
            "`secretRef` is required.",
        );
    };
    if !is_valid_secret_ref_handle(handle) {
        return err_tool_call_result(
            SECRET_REQUEST_SCHEMA_ID,
            "invalid_value",
            "Invalid `secretRef` handle format.",
        );
    }
    let Some(vault) = vault else {
        return err_tool_call_result(
            SECRET_REQUEST_SCHEMA_ID,
            "store_failed",
            "Server vault is unavailable.",
        );
    };
    let sid = session_id.to_string();
    let project_id = match run_db(db, move |d| Ok(d.get_session(&sid)?.project_id)).await {
        Ok(pid) => pid,
        Err(DbError::NotFound { .. }) => {
            return err_tool_call_result(
                SECRET_REQUEST_SCHEMA_ID,
                "not_found",
                "Session not found.",
            );
        }
        Err(err) => {
            return err_tool_call_result(
                SECRET_REQUEST_SCHEMA_ID,
                "store_failed",
                &format!("Failed to load session: {err}"),
            );
        }
    };
    let now_u64 = now_ms_u64();
    let handle_owned = handle.to_string();
    let sid_consume = session_id.to_string();
    let vault_consume = Arc::clone(vault);
    let consumed = run_db(db, move |d| {
        let resolved = resolve_secret_ref_with_meta(
            d,
            &vault_consume,
            &handle_owned,
            &sid_consume,
            project_id.as_deref(),
            now_u64,
        );
        let Ok(Some((ref_rec, value))) = resolved else {
            return Ok(resolved.map(|opt| opt.map(|(_, v)| (v, false))));
        };
        let should_redact = d
            .get_secret_request(&ref_rec.session_id, &ref_rec.request_id)
            .ok()
            .flatten()
            .is_none_or(|parent| {
                parent
                    .fields
                    .iter()
                    .find(|f| f.name == ref_rec.field_name)
                    .is_none_or(|f| f.secret)
            });
        Ok(Ok(Some((value, should_redact))))
    })
    .await;
    let (secret_val, should_redact) = match consumed {
        Ok(Ok(Some(pair))) => pair,
        Ok(Ok(None)) => {
            return err_tool_call_result(
                SECRET_REQUEST_SCHEMA_ID,
                "not_found",
                "Secret reference not found, expired, or already consumed.",
            );
        }
        Ok(Err(err)) => {
            return err_tool_call_result(SECRET_REQUEST_SCHEMA_ID, err.code, &err.message);
        }
        Err(err) => {
            return err_tool_call_result(
                SECRET_REQUEST_SCHEMA_ID,
                "store_failed",
                &format!("Failed to consume secret reference: {err}"),
            );
        }
    };
    if should_redact {
        env.register_runtime_secret(secret_val.as_str());
    }
    let file_path = match write_secret_file_atomic_0600(data_dir, handle, secret_val.as_str()) {
        Ok(p) => p,
        Err(err) => {
            return err_tool_call_result(SECRET_REQUEST_SCHEMA_ID, err.code, &err.message);
        }
    };
    let path_str = file_path.to_string_lossy().to_string();
    let handle_path = handle.to_string();
    let path_db = path_str.clone();
    let _ = run_db(db, move |d| {
        d.set_secret_ref_file_path(&handle_path, &path_db)
    })
    .await;
    ok_tool_call_result(
        SECRET_REQUEST_SCHEMA_ID,
        json!({
            "secretRef": handle,
            "filePath": path_str,
        }),
    )
}

pub struct CreateAndWaitSecretRequestParams<'a> {
    pub db: &'a Arc<DeskDb>,
    pub realtime: &'a Arc<Batch4State>,
    pub broker: &'a Arc<SecretRequestBroker>,
    pub session_id: &'a str,
    pub turn_id: &'a str,
    pub deadline: Option<McpCallDeadline>,
    pub args: &'a Value,
}

pub async fn session_call_deadline(db: &Arc<DeskDb>, session_id: &str) -> Option<McpCallDeadline> {
    let sid = session_id.to_string();
    let provider = run_db(db, move |d| Ok(d.get_session(&sid)?.provider))
        .await
        .ok()
        .and_then(|raw| SupportedProvider::from_id(&raw).ok());
    match provider {
        Some(provider) => active_mcp_call_deadline(provider),
        None => Some(McpCallDeadline::Unverified),
    }
}

fn card_lifetime_ms(requested_ms: u64, deadline: Option<McpCallDeadline>) -> u64 {
    deadline.map_or(requested_ms, |deadline| {
        let budget = u64::try_from(deadline.silent_wait_budget().as_millis()).unwrap_or(u64::MAX);
        requested_ms.min(budget)
    })
}

fn closed_card_result(rec: &SecretRequestRecord, status: &str) -> Value {
    ok_tool_call_result(
        SECRET_REQUEST_SCHEMA_ID,
        json!({
            "requestId": rec.request_id,
            "status": status,
            "delivery": rec.delivery,
            "refs": [],
        }),
    )
}

pub async fn execute_request_secret_mcp_tool(
    params: CreateAndWaitSecretRequestParams<'_>,
) -> Value {
    let Some(args_obj) = params.args.as_object() else {
        return err_tool_call_result(
            SECRET_REQUEST_SCHEMA_ID,
            "invalid_value",
            "Arguments must be a JSON object.",
        );
    };
    if let Some(unknown) = args_obj.keys().find(|k| {
        !matches!(
            k.as_str(),
            "label"
                | "reason"
                | "url"
                | "placeholder"
                | "delivery"
                | "fields"
                | "timeoutMs"
                | "clientRequestId"
        )
    }) {
        return err_tool_call_result(
            SECRET_REQUEST_SCHEMA_ID,
            "invalid_value",
            &format!("Unknown argument `{unknown}`."),
        );
    }
    let label = match args_obj.get("label").and_then(Value::as_str) {
        Some(raw) => match validate_bounded_text(raw, "label", MAX_LABEL_CHARS) {
            Ok(v) => v,
            Err(msg) => {
                return err_tool_call_result(SECRET_REQUEST_SCHEMA_ID, "invalid_value", &msg);
            }
        },
        None => {
            return err_tool_call_result(
                SECRET_REQUEST_SCHEMA_ID,
                "invalid_value",
                "`label` is required.",
            );
        }
    };
    let reason = match args_obj.get("reason").and_then(Value::as_str) {
        Some(raw) => match validate_bounded_text(raw, "reason", MAX_REASON_CHARS) {
            Ok(v) => v,
            Err(msg) => {
                return err_tool_call_result(SECRET_REQUEST_SCHEMA_ID, "invalid_value", &msg);
            }
        },
        None => {
            return err_tool_call_result(
                SECRET_REQUEST_SCHEMA_ID,
                "invalid_value",
                "`reason` is required.",
            );
        }
    };
    let url = match args_obj.get("url") {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) => match validate_secret_request_url(raw) {
            Ok(v) => Some(v),
            Err(msg) => {
                return err_tool_call_result(SECRET_REQUEST_SCHEMA_ID, "invalid_value", &msg);
            }
        },
        Some(_) => {
            return err_tool_call_result(
                SECRET_REQUEST_SCHEMA_ID,
                "invalid_value",
                "`url` must be a string.",
            );
        }
    };
    let placeholder = match args_obj.get("placeholder") {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) => {
            match validate_bounded_text(raw, "placeholder", MAX_PLACEHOLDER_CHARS) {
                Ok(v) => Some(v),
                Err(msg) => {
                    return err_tool_call_result(SECRET_REQUEST_SCHEMA_ID, "invalid_value", &msg);
                }
            }
        }
        Some(_) => {
            return err_tool_call_result(
                SECRET_REQUEST_SCHEMA_ID,
                "invalid_value",
                "`placeholder` must be a string.",
            );
        }
    };
    let delivery = match args_obj.get("delivery") {
        None | Some(Value::Null) => SECRET_REQUEST_DELIVERY_REF.to_string(),
        Some(Value::String(d))
            if d == SECRET_REQUEST_DELIVERY_REF || d == SECRET_REQUEST_DELIVERY_FILE =>
        {
            d.clone()
        }
        Some(_) => {
            return err_tool_call_result(
                SECRET_REQUEST_SCHEMA_ID,
                "invalid_value",
                "`delivery` must be `secretRef` or `file`.",
            );
        }
    };
    let fields = match parse_request_fields(args_obj, &label, placeholder.as_deref()) {
        Ok(f) => f,
        Err(msg) => return err_tool_call_result(SECRET_REQUEST_SCHEMA_ID, "fields_mismatch", &msg),
    };
    let timeout_ms = match args_obj.get("timeoutMs") {
        None | Some(Value::Null) => DEFAULT_SECRET_REQUEST_TIMEOUT_MS,
        Some(Value::Number(n)) => match n.as_u64() {
            Some(v)
                if (MIN_SECRET_REQUEST_TIMEOUT_MS..=MAX_SECRET_REQUEST_TIMEOUT_MS).contains(&v) =>
            {
                v
            }
            _ => {
                return err_tool_call_result(
                    SECRET_REQUEST_SCHEMA_ID,
                    "invalid_value",
                    "`timeoutMs` must be within allowed bounds.",
                );
            }
        },
        Some(_) => {
            return err_tool_call_result(
                SECRET_REQUEST_SCHEMA_ID,
                "invalid_value",
                "`timeoutMs` must be an integer.",
            );
        }
    };
    let client_request_id = match args_obj.get("clientRequestId") {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) => {
            match validate_bounded_text(raw, "clientRequestId", MAX_CLIENT_REQUEST_ID_CHARS) {
                Ok(v) => Some(v),
                Err(msg) => {
                    return err_tool_call_result(SECRET_REQUEST_SCHEMA_ID, "invalid_value", &msg);
                }
            }
        }
        Some(_) => {
            return err_tool_call_result(
                SECRET_REQUEST_SCHEMA_ID,
                "invalid_value",
                "`clientRequestId` must be a string.",
            );
        }
    };

    let sid = params.session_id.to_string();
    let project_id = match run_db(params.db, move |d| Ok(d.get_session(&sid)?.project_id)).await {
        Ok(pid) => pid,
        Err(DbError::NotFound { .. }) => {
            return err_tool_call_result(
                SECRET_REQUEST_SCHEMA_ID,
                "not_found",
                "Session not found.",
            );
        }
        Err(err) => {
            return err_tool_call_result(
                SECRET_REQUEST_SCHEMA_ID,
                "store_failed",
                &format!("Failed to load session: {err}"),
            );
        }
    };

    let request_id = format!("sr_{}", Uuid::new_v4().simple());
    let (surface_id, card_json) =
        match compile_secret_request_card(&request_id, &label, &reason, url.as_deref(), &fields) {
            Ok(pair) => pair,
            Err(msg) => {
                return err_tool_call_result(SECRET_REQUEST_SCHEMA_ID, "store_failed", &msg);
            }
        };
    let now_i64 = now_ms_i64();
    let expires_at_ms = now_i64.saturating_add(
        i64::try_from(card_lifetime_ms(timeout_ms, params.deadline)).unwrap_or(i64::MAX),
    );
    let now_rfc3339 = Utc::now().to_rfc3339();
    let input = CreateSecretRequestInput {
        request_id: request_id.clone(),
        session_id: params.session_id.to_string(),
        project_id,
        turn_id: params.turn_id.to_string(),
        client_request_id,
        label,
        reason,
        url,
        placeholder,
        delivery,
        fields,
        card_json,
        surface_id,
        template_id: AF_SECRET_REQUEST_TEMPLATE_ID.to_string(),
        expires_at_ms,
        now_rfc3339,
    };

    let (caller_alive, caller_gone) = oneshot::channel();
    let card = SecretCardCall {
        db: Arc::clone(params.db),
        realtime: Arc::clone(params.realtime),
        broker: Arc::clone(params.broker),
    };
    let settled =
        tokio::spawn(async move { card.create_and_settle(input, caller_gone).await }).await;
    drop(caller_alive);
    settled.unwrap_or_else(|err| {
        err_tool_call_result(
            SECRET_REQUEST_SCHEMA_ID,
            "store_failed",
            &format!("Secret request wait failed: {err}"),
        )
    })
}

enum CardWait {
    Answered(SecretRequestWaitOutcome),
    Expired,
    CallerGone,
}

struct SecretCardCall {
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    broker: Arc<SecretRequestBroker>,
}

impl SecretCardCall {
    async fn create_and_settle(
        self,
        input: CreateSecretRequestInput,
        caller_gone: oneshot::Receiver<()>,
    ) -> Value {
        let request_id = input.request_id.clone();
        let mut sub = self.broker.subscribe_waiter(&request_id);
        let (record, created) =
            match run_db(&self.db, move |d| d.create_secret_request(&input)).await {
                Ok(pair) => pair,
                Err(err) => {
                    return err_tool_call_result(
                        SECRET_REQUEST_SCHEMA_ID,
                        "store_failed",
                        &format!("Failed to persist secret request: {err}"),
                    );
                }
            };

        if created {
            sync_db_events_and_notify(&self.db, &self.realtime).await;
        } else {
            sub = self.broker.subscribe_waiter(&record.request_id);
            let sid_check = record.session_id.clone();
            let rid_check = record.request_id.clone();
            let latest = run_db(&self.db, move |d| {
                d.get_secret_request(&sid_check, &rid_check)
            })
            .await
            .ok()
            .flatten()
            .unwrap_or(record.clone());
            if latest.status != SECRET_REQUEST_STATUS_PENDING {
                let refs = if latest.status == SECRET_REQUEST_STATUS_SAVED {
                    load_saved_refs_json(&self.db, &latest.session_id, &latest.request_id).await
                } else {
                    Vec::new()
                };
                return ok_tool_call_result(
                    SECRET_REQUEST_SCHEMA_ID,
                    json!({
                        "requestId": latest.request_id,
                        "status": latest.status,
                        "delivery": latest.delivery,
                        "refs": refs,
                    }),
                );
            }
        }

        let remaining =
            u64::try_from(record.expires_at_ms.saturating_sub(now_ms_i64())).unwrap_or(0);
        let mut rx = sub.rx.clone();
        let waited = tokio::select! {
            biased;
            answered = tokio::time::timeout(
                Duration::from_millis(remaining),
                rx.wait_for(Option::is_some),
            ) => match answered {
                Ok(Ok(outcome)) => outcome.clone().map_or(CardWait::Expired, CardWait::Answered),
                Ok(Err(_)) | Err(_) => CardWait::Expired,
            },
            _ = caller_gone => CardWait::CallerGone,
        };

        match waited {
            CardWait::Answered(SecretRequestWaitOutcome::Saved { delivery, refs }) => {
                ok_tool_call_result(
                    SECRET_REQUEST_SCHEMA_ID,
                    json!({
                        "requestId": record.request_id,
                        "status": SECRET_REQUEST_STATUS_SAVED,
                        "delivery": delivery,
                        "refs": refs_to_json(refs),
                    }),
                )
            }
            CardWait::Answered(SecretRequestWaitOutcome::Declined) => {
                closed_card_result(&record, SECRET_REQUEST_STATUS_DECLINED)
            }
            CardWait::Answered(SecretRequestWaitOutcome::Cancelled) => {
                closed_card_result(&record, SECRET_REQUEST_STATUS_CANCELLED)
            }
            CardWait::Answered(SecretRequestWaitOutcome::TimedOut) => {
                closed_card_result(&record, SECRET_REQUEST_STATUS_TIMED_OUT)
            }
            CardWait::CallerGone => {
                drop(sub);
                self.close_abandoned(&record).await;
                closed_card_result(&record, SECRET_REQUEST_STATUS_CANCELLED)
            }
            CardWait::Expired => {
                let sid = record.session_id.clone();
                let rid = record.request_id.clone();
                let expire_ms = now_ms_i64();
                let expire_rfc = Utc::now().to_rfc3339();
                let outcome = run_db(&self.db, move |d| {
                    d.transition_secret_request_cas(&TransitionSecretRequestInput {
                        session_id: &sid,
                        request_id: &rid,
                        target_status: SECRET_REQUEST_STATUS_TIMED_OUT,
                        close_reason: Some("expired"),
                        now_ms: expire_ms,
                        now_rfc3339: &expire_rfc,
                        set_answered_at: false,
                    })
                })
                .await;
                sync_db_events_and_notify(&self.db, &self.realtime).await;
                match outcome {
                    Ok(SecretRequestTransitionOutcome::AlreadyAnswered(rec))
                        if rec.status == SECRET_REQUEST_STATUS_SAVED =>
                    {
                        let refs =
                            load_saved_refs_json(&self.db, &rec.session_id, &rec.request_id).await;
                        ok_tool_call_result(
                            SECRET_REQUEST_SCHEMA_ID,
                            json!({
                                "requestId": rec.request_id,
                                "status": SECRET_REQUEST_STATUS_SAVED,
                                "delivery": rec.delivery,
                                "refs": refs,
                            }),
                        )
                    }
                    Ok(SecretRequestTransitionOutcome::AlreadyAnswered(rec)) => {
                        closed_card_result(&rec, &rec.status)
                    }
                    Ok(SecretRequestTransitionOutcome::AgentStopped(rec)) => {
                        self.broker
                            .notify_waiter(&rec.request_id, SecretRequestWaitOutcome::Cancelled);
                        closed_card_result(&rec, SECRET_REQUEST_STATUS_CANCELLED)
                    }
                    _ => {
                        self.broker
                            .notify_waiter(&record.request_id, SecretRequestWaitOutcome::TimedOut);
                        closed_card_result(&record, SECRET_REQUEST_STATUS_TIMED_OUT)
                    }
                }
            }
        }
    }

    async fn close_abandoned(&self, record: &SecretRequestRecord) {
        if self.broker.has_waiter(&record.request_id) {
            return;
        }
        let sid = record.session_id.clone();
        let rid = record.request_id.clone();
        let closed = run_db(&self.db, move |d| {
            d.transition_secret_request_cas(&TransitionSecretRequestInput {
                session_id: &sid,
                request_id: &rid,
                target_status: SECRET_REQUEST_STATUS_CANCELLED,
                close_reason: Some(SECRET_REQUEST_CLOSE_TRANSPORT),
                now_ms: now_ms_i64(),
                now_rfc3339: &Utc::now().to_rfc3339(),
                set_answered_at: false,
            })
        })
        .await;
        if let Ok(SecretRequestTransitionOutcome::Updated(rec)) = closed {
            self.broker
                .notify_waiter(&rec.request_id, SecretRequestWaitOutcome::Cancelled);
        }
        sync_db_events_and_notify(&self.db, &self.realtime).await;
    }
}

pub struct SecretRequestsRouteDeps<'a> {
    pub broker: &'a Arc<SecretRequestBroker>,
    pub vault: Option<&'a Arc<ServerVault>>,
    pub env: &'a Arc<ExecEnvState>,
    pub recall_scope: RecallProjectScope,
}

pub async fn handle_session_secret_requests_route(
    method: &Method,
    sid: String,
    action: &str,
    ctx: &RouteRequest<'_>,
    deps: SecretRequestsRouteDeps<'_>,
) -> Option<Response<Full<Bytes>>> {
    if action == "secret-requests" && *method == Method::GET {
        return Some(handle_list_secret_requests(sid, ctx, deps.recall_scope).await);
    }
    if let Some(rest) = action.strip_prefix("secret-requests/")
        && let Some(request_id) = rest.strip_suffix("/answer")
        && !request_id.is_empty()
        && !request_id.contains('/')
        && *method == Method::POST
    {
        return Some(handle_answer_secret_request(sid, request_id.to_string(), ctx, deps).await);
    }
    None
}

async fn handle_list_secret_requests(
    sid: String,
    ctx: &RouteRequest<'_>,
    scope: RecallProjectScope,
) -> Response<Full<Bytes>> {
    let actor = ctx.actor.to_string();
    let data_dir = ctx.data_dir.to_path_buf();
    if let Err(err) = precheck_secret_request_actor(&actor, &data_dir) {
        return err.into_response(ctx.csp_host, ctx.skip_csp);
    }
    let sid_read = sid.clone();
    let res = run_db(ctx.db, move |db| {
        let session = db.get_session(&sid_read)?;
        let aliases = Registry::aliases(db)?;
        if let Err(err) = authorize_secret_request_actor(
            &actor,
            &data_dir,
            &scope,
            session.project_id.as_deref(),
            &aliases,
        ) {
            return Ok(Err(err));
        }
        let items = db.list_secret_requests(&sid_read)?;
        Ok(Ok(items))
    })
    .await;

    match res {
        Ok(Ok(items)) => {
            let projected: Vec<Value> = items.iter().map(public_request_json).collect();
            with_no_store(json_response_opts(
                StatusCode::OK,
                &json!({
                    "sessionId": sid,
                    "secretRequests": projected,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        Ok(Err(err)) => err.into_response(ctx.csp_host, ctx.skip_csp),
        Err(DbError::NotFound { .. }) => {
            SecretRequestHttpError::new(StatusCode::NOT_FOUND, "not_found", "Session not found.")
                .into_response(ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => SecretRequestHttpError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "store_failed",
            format!("Failed to read secret requests: {err}"),
        )
        .into_response(ctx.csp_host, ctx.skip_csp),
    }
}

async fn handle_answer_secret_request(
    sid: String,
    request_id: String,
    ctx: &RouteRequest<'_>,
    deps: SecretRequestsRouteDeps<'_>,
) -> Response<Full<Bytes>> {
    let actor = ctx.actor.to_string();
    let data_dir = ctx.data_dir.to_path_buf();
    if let Err(err) = precheck_secret_request_actor(&actor, &data_dir) {
        return err.into_response(ctx.csp_host, ctx.skip_csp);
    }

    let body: Value = match serde_json::from_slice(ctx.body) {
        Ok(v) => v,
        Err(_) => {
            return SecretRequestHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_value",
                "Request body must be valid JSON.",
            )
            .into_response(ctx.csp_host, ctx.skip_csp);
        }
    };

    let scope = deps.recall_scope.clone();
    let sid_pre = sid.clone();
    let rid_pre = request_id.clone();
    let exists_check = run_db(ctx.db, move |db| {
        let session = db.get_session(&sid_pre)?;
        let aliases = Registry::aliases(db)?;
        if let Err(err) = authorize_secret_request_actor(
            &actor,
            &data_dir,
            &scope,
            session.project_id.as_deref(),
            &aliases,
        ) {
            return Ok(Err(err));
        }
        let Some(rec) = db.get_secret_request(&sid_pre, &rid_pre)? else {
            return Ok(Err(SecretRequestHttpError::new(
                StatusCode::NOT_FOUND,
                "not_found",
                "Secret request not found.",
            )));
        };
        if rec.template_id != AF_SECRET_REQUEST_TEMPLATE_ID {
            return Ok(Err(SecretRequestHttpError::new(
                StatusCode::FORBIDDEN,
                "forbidden",
                "Secret request template is untrusted.",
            )));
        }
        Ok(Ok(()))
    })
    .await;

    match exists_check {
        Ok(Ok(())) => {}
        Ok(Err(err)) => return err.into_response(ctx.csp_host, ctx.skip_csp),
        Err(DbError::NotFound { .. }) => {
            return SecretRequestHttpError::new(
                StatusCode::NOT_FOUND,
                "not_found",
                "Session not found.",
            )
            .into_response(ctx.csp_host, ctx.skip_csp);
        }
        Err(err) => {
            return SecretRequestHttpError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "store_failed",
                format!("Failed to load secret request: {err}"),
            )
            .into_response(ctx.csp_host, ctx.skip_csp);
        }
    }

    let _answer_guard = deps.broker.lock_answer(&sid, &request_id).await;

    let scope = deps.recall_scope.clone();
    let actor = ctx.actor.to_string();
    let data_dir = ctx.data_dir.to_path_buf();
    let sid_read = sid.clone();
    let rid_read = request_id.clone();
    let loaded = run_db(ctx.db, move |db| {
        let session = db.get_session(&sid_read)?;
        let aliases = Registry::aliases(db)?;
        if let Err(err) = authorize_secret_request_actor(
            &actor,
            &data_dir,
            &scope,
            session.project_id.as_deref(),
            &aliases,
        ) {
            return Ok(Err(err));
        }
        let Some(rec) = db.get_secret_request(&sid_read, &rid_read)? else {
            return Ok(Err(SecretRequestHttpError::new(
                StatusCode::NOT_FOUND,
                "not_found",
                "Secret request not found.",
            )));
        };
        if rec.template_id != AF_SECRET_REQUEST_TEMPLATE_ID {
            return Ok(Err(SecretRequestHttpError::new(
                StatusCode::FORBIDDEN,
                "forbidden",
                "Secret request template is untrusted.",
            )));
        }
        Ok(Ok((session, rec)))
    })
    .await;

    let (session, record) = match loaded {
        Ok(Ok(pair)) => pair,
        Ok(Err(err)) => return err.into_response(ctx.csp_host, ctx.skip_csp),
        Err(DbError::NotFound { .. }) => {
            return SecretRequestHttpError::new(
                StatusCode::NOT_FOUND,
                "not_found",
                "Session not found.",
            )
            .into_response(ctx.csp_host, ctx.skip_csp);
        }
        Err(err) => {
            return SecretRequestHttpError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "store_failed",
                format!("Failed to load secret request: {err}"),
            )
            .into_response(ctx.csp_host, ctx.skip_csp);
        }
    };

    let parsed = match parse_secret_request_answer(&body, &record.fields) {
        Ok(p) => p,
        Err(err) => return err.into_response(ctx.csp_host, ctx.skip_csp),
    };

    let now_u64 = now_ms_u64();
    let now_i64 = now_ms_i64();
    let now_rfc3339 = Utc::now().to_rfc3339();

    if record.status != SECRET_REQUEST_STATUS_PENDING {
        let err = match record.status.as_str() {
            SECRET_REQUEST_STATUS_CANCELLED => SecretRequestTransitionOutcome::AgentStopped(record),
            SECRET_REQUEST_STATUS_TIMED_OUT => SecretRequestTransitionOutcome::Expired(record),
            _ => SecretRequestTransitionOutcome::AlreadyAnswered(record),
        };
        return map_transition_error(err).into_response(ctx.csp_host, ctx.skip_csp);
    }
    if record.expires_at_ms <= now_i64 {
        let sid_exp = sid.clone();
        let rid_exp = request_id.clone();
        let rfc_exp = now_rfc3339.clone();
        let exp_outcome = run_db(ctx.db, move |db| {
            db.transition_secret_request_cas(&TransitionSecretRequestInput {
                session_id: &sid_exp,
                request_id: &rid_exp,
                target_status: SECRET_REQUEST_STATUS_TIMED_OUT,
                close_reason: Some("expired"),
                now_ms: now_i64,
                now_rfc3339: &rfc_exp,
                set_answered_at: false,
            })
        })
        .await;
        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
        let err = exp_outcome.unwrap_or(SecretRequestTransitionOutcome::Expired(record));
        return map_transition_error(err).into_response(ctx.csp_host, ctx.skip_csp);
    }

    match parsed {
        ParsedAnswer::Decline => {
            let sid_c = sid.clone();
            let rid_c = request_id.clone();
            let rfc_c = now_rfc3339.clone();
            let outcome = match run_db(ctx.db, move |db| {
                db.transition_secret_request_cas(&TransitionSecretRequestInput {
                    session_id: &sid_c,
                    request_id: &rid_c,
                    target_status: SECRET_REQUEST_STATUS_DECLINED,
                    close_reason: Some("declined"),
                    now_ms: now_i64,
                    now_rfc3339: &rfc_c,
                    set_answered_at: true,
                })
            })
            .await
            {
                Ok(o) => o,
                Err(err) => {
                    return SecretRequestHttpError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "store_failed",
                        format!("Failed to persist decline: {err}"),
                    )
                    .into_response(ctx.csp_host, ctx.skip_csp);
                }
            };
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            match outcome {
                SecretRequestTransitionOutcome::Updated(updated) => {
                    deps.broker
                        .notify_waiter(&updated.request_id, SecretRequestWaitOutcome::Declined);
                    let answered_at = updated.answered_at.unwrap_or(now_rfc3339);
                    with_no_store(json_response_opts(
                        StatusCode::OK,
                        &json!({
                            "status": SECRET_REQUEST_STATUS_DECLINED,
                            "answeredAt": answered_at,
                        }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ))
                }
                other => map_transition_error(other).into_response(ctx.csp_host, ctx.skip_csp),
            }
        }
        ParsedAnswer::Save(values) => {
            let Some(vault) = deps.vault else {
                return SecretRequestHttpError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "store_failed",
                    "Server vault is unavailable.",
                )
                .into_response(ctx.csp_host, ctx.skip_csp);
            };
            let secret_field_names: HashSet<&str> = record
                .fields
                .iter()
                .filter(|f| f.secret)
                .map(|f| f.name.as_str())
                .collect();
            let ref_expires_u64 = now_u64.saturating_add(SECRET_REQUEST_TTL_MS);
            let ref_expires_i64 = i64::try_from(ref_expires_u64).unwrap_or(i64::MAX);
            let is_file_delivery = record.delivery == SECRET_REQUEST_DELIVERY_FILE;

            let mut staged_keys: Vec<String> = Vec::with_capacity(values.len());
            let mut written_files: Vec<PathBuf> = Vec::new();
            let mut ref_records = Vec::with_capacity(values.len());

            for (field_name, secret_val) in &values {
                if secret_field_names.contains(field_name.as_str()) {
                    deps.env.register_runtime_secret(secret_val.as_str());
                }
                let vault_key = secret_request_vault_key(&sid, &request_id, field_name);
                let handle = match generate_secret_ref_handle() {
                    Ok(h) => h,
                    Err(err) => {
                        for p in &written_files {
                            remove_file_if_regular(p);
                        }
                        for k in &staged_keys {
                            let _ = vault.delete_secret_request(k, now_u64);
                        }
                        return SecretRequestHttpError::new(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "store_failed",
                            format!("Failed to allocate secret handle: {err}"),
                        )
                        .into_response(ctx.csp_host, ctx.skip_csp);
                    }
                };
                let (file_path, consumed_at) = if is_file_delivery {
                    match write_secret_file_atomic_0600(ctx.data_dir, &handle, secret_val.as_str())
                    {
                        Ok(path) => {
                            let path_str = path.to_string_lossy().to_string();
                            written_files.push(path);
                            (Some(path_str), Some(now_rfc3339.clone()))
                        }
                        Err(err) => {
                            for p in &written_files {
                                remove_file_if_regular(p);
                            }
                            for k in &staged_keys {
                                let _ = vault.delete_secret_request(k, now_u64);
                            }
                            return err.into_response(ctx.csp_host, ctx.skip_csp);
                        }
                    }
                } else {
                    let entry = SecretRequestSecret {
                        value: secret_val.clone(),
                        session_id: sid.clone(),
                        project_id: session.project_id.clone(),
                        request_id: request_id.clone(),
                        field_name: field_name.clone(),
                        expires_at_ms: ref_expires_u64,
                    };
                    if let Err(err) = vault.put_secret_request(
                        &vault_key,
                        entry,
                        PersistenceMode::Remember,
                        now_u64,
                    ) {
                        for p in &written_files {
                            remove_file_if_regular(p);
                        }
                        for k in &staged_keys {
                            let _ = vault.delete_secret_request(k, now_u64);
                        }
                        return SecretRequestHttpError::new(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "store_failed",
                            format!("Failed to encrypt secret value: {err}"),
                        )
                        .into_response(ctx.csp_host, ctx.skip_csp);
                    }
                    staged_keys.push(vault_key.clone());
                    (None, None)
                };
                ref_records.push(SecretRefRecord {
                    handle,
                    request_id: request_id.clone(),
                    session_id: sid.clone(),
                    project_id: session.project_id.clone(),
                    field_name: field_name.clone(),
                    vault_key,
                    delivery: record.delivery.clone(),
                    file_path,
                    expires_at_ms: ref_expires_i64,
                    consumed_at,
                    created_at: now_rfc3339.clone(),
                });
            }

            let sid_c = sid.clone();
            let rid_c = request_id.clone();
            let rfc_c = now_rfc3339.clone();
            let refs_to_save = ref_records.clone();
            let transition_res = run_db(ctx.db, move |db| {
                db.save_secret_request_with_refs_cas(
                    &TransitionSecretRequestInput {
                        session_id: &sid_c,
                        request_id: &rid_c,
                        target_status: SECRET_REQUEST_STATUS_SAVED,
                        close_reason: Some("saved"),
                        now_ms: now_i64,
                        now_rfc3339: &rfc_c,
                        set_answered_at: true,
                    },
                    &refs_to_save,
                )
            })
            .await;

            let outcome = match transition_res {
                Ok(o) => o,
                Err(err) => {
                    for p in &written_files {
                        remove_file_if_regular(p);
                    }
                    for k in &staged_keys {
                        let _ = vault.delete_secret_request(k, now_u64);
                    }
                    return SecretRequestHttpError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "store_failed",
                        format!("Failed to save secret request: {err}"),
                    )
                    .into_response(ctx.csp_host, ctx.skip_csp);
                }
            };

            let updated = match outcome {
                SecretRequestTransitionOutcome::Updated(rec) => rec,
                other => {
                    for p in &written_files {
                        remove_file_if_regular(p);
                    }
                    for k in &staged_keys {
                        let _ = vault.delete_secret_request(k, now_u64);
                    }
                    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    return map_transition_error(other).into_response(ctx.csp_host, ctx.skip_csp);
                }
            };

            let deliveries: Vec<SecretRefDelivery> = ref_records
                .into_iter()
                .map(|r| SecretRefDelivery {
                    field_name: r.field_name,
                    handle: r.handle,
                    file_path: r.file_path,
                    expires_at_ms: r.expires_at_ms,
                })
                .collect();

            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            deps.broker.notify_waiter(
                &updated.request_id,
                SecretRequestWaitOutcome::Saved {
                    delivery: updated.delivery.clone(),
                    refs: deliveries,
                },
            );
            let answered_at = updated.answered_at.unwrap_or(now_rfc3339);
            with_no_store(json_response_opts(
                StatusCode::OK,
                &json!({
                    "status": SECRET_REQUEST_STATUS_SAVED,
                    "answeredAt": answered_at,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
    }
}
