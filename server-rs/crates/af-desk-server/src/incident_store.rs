use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::sync::Arc;

use af_desk_db::{DbError, DeskDb};
use http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::features::read_api::registry::Registry;
use crate::http_primitives::run_db;
pub use crate::mobile_project_scope::ForeignOwners;
use crate::recall_scope::RecallProjectScope;

pub const INCIDENT_ID_KEYS: [&str; 6] = [
    "id",
    "draftId",
    "draft_id",
    "incidentId",
    "incident_id",
    "targetId",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncidentHttpError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    pub extra: Option<Value>,
}

impl IncidentHttpError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            extra: None,
        }
    }

    pub fn with_extra(
        status: StatusCode,
        code: &'static str,
        message: impl Into<String>,
        extra: Value,
    ) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            extra: Some(extra),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetPublishConfig {
    pub enabled: bool,
    pub writer_id: String,
    #[serde(default)]
    pub authoritative_state_root: String,
    #[serde(default)]
    pub writer_registry_dir: Option<String>,
    #[serde(default)]
    pub allowed_fields: Vec<String>,
    #[serde(default = "default_max_pending_queue")]
    pub max_pending_queue: u64,
    #[serde(default = "default_min_comment_interval")]
    pub min_comment_interval_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncidentPublishConfig {
    #[serde(default = "default_schema_1")]
    pub schema: u32,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub unattended_updates_enabled: bool,
    #[serde(default)]
    pub targets: BTreeMap<String, TargetPublishConfig>,
}

impl Default for IncidentPublishConfig {
    fn default() -> Self {
        Self {
            schema: 1,
            enabled: false,
            unattended_updates_enabled: false,
            targets: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncidentDispatchRecord {
    pub request_marker: String,
    pub delivery_key: String,
    pub target_repo: String,
    pub draft_id: String,
    #[serde(default)]
    pub fingerprint: String,
    pub approval_id: String,
    pub action: String,
    #[serde(default)]
    pub issue_number: Option<u64>,
    #[serde(default)]
    pub occurrence_ids: Vec<String>,
    pub state: Value,
    pub body_sha256: String,
    pub external_requests_sent: u64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncidentDispatchLedger {
    #[serde(default = "default_schema_1")]
    pub schema: u32,
    #[serde(default)]
    pub records: Vec<IncidentDispatchRecord>,
    #[serde(default)]
    pub delivery_keys: BTreeMap<String, String>,
    #[serde(default)]
    pub dropped_count: u64,
    #[serde(default)]
    pub error_counts: BTreeMap<String, u64>,
    #[serde(default)]
    pub total_external_requests_sent: u64,
}

impl Default for IncidentDispatchLedger {
    fn default() -> Self {
        Self {
            schema: 1,
            records: Vec::new(),
            delivery_keys: BTreeMap::new(),
            dropped_count: 0,
            error_counts: BTreeMap::new(),
            total_external_requests_sent: 0,
        }
    }
}

pub(crate) fn default_schema_1() -> u32 {
    1
}

fn default_max_pending_queue() -> u64 {
    32
}

fn default_min_comment_interval() -> u64 {
    300
}

pub fn non_empty_json_str(val: Option<&Value>) -> Option<&str> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub fn incident_entry_id(val: &Value) -> Option<&str> {
    for key in INCIDENT_ID_KEYS {
        if let Some(id) = non_empty_json_str(val.get(key)) {
            return Some(id);
        }
    }
    None
}

pub fn incident_publish_supported() -> bool {
    matches!(
        crate::capability::misc::AF_INCIDENT_PUBLISH_STATE,
        crate::capability::State::Available
    )
}

pub fn empty_incidents_store() -> Value {
    json!({
        "incidents": [],
        "drafts": {},
        "tracking": {},
        "approvals": {},
        "publishConfig": IncidentPublishConfig::default(),
        "dispatchLedger": IncidentDispatchLedger::default(),
        "signalsLedger": {},
        "publishSupported": incident_publish_supported(),
    })
}

fn normalize_incidents_store(mut val: Value) -> Value {
    let Some(obj) = val.as_object_mut() else {
        return empty_incidents_store();
    };
    if !obj.get("drafts").is_some_and(Value::is_object) {
        obj.insert("drafts".to_string(), json!({}));
    }
    if !obj.get("incidents").is_some_and(Value::is_array) {
        obj.insert("incidents".to_string(), json!([]));
    }
    if !obj.get("tracking").is_some_and(Value::is_object) {
        obj.insert("tracking".to_string(), json!({}));
    }
    if !obj.get("approvals").is_some_and(Value::is_object) {
        obj.insert("approvals".to_string(), json!({}));
    }
    if !obj.get("publishConfig").is_some_and(Value::is_object) {
        obj.insert(
            "publishConfig".to_string(),
            serde_json::to_value(IncidentPublishConfig::default()).unwrap_or_else(|_| json!({})),
        );
    }
    if !obj.get("dispatchLedger").is_some_and(Value::is_object) {
        obj.insert(
            "dispatchLedger".to_string(),
            serde_json::to_value(IncidentDispatchLedger::default()).unwrap_or_else(|_| json!({})),
        );
    }
    if !obj.get("signalsLedger").is_some_and(Value::is_object) {
        obj.insert("signalsLedger".to_string(), json!({}));
    }
    obj.insert(
        "publishSupported".to_string(),
        json!(incident_publish_supported()),
    );
    let draft_entries: Vec<(String, Value)> = obj
        .get("drafts")
        .and_then(Value::as_object)
        .map(|drafts| drafts.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();
    if let Some(incidents) = obj.get_mut("incidents").and_then(Value::as_array_mut) {
        for (draft_id, draft_val) in draft_entries {
            if !incidents
                .iter()
                .any(|item| incident_entry_id(item) == Some(draft_id.as_str()))
            {
                incidents.push(draft_val);
            }
        }
    }
    val
}

pub fn load_incidents_store_strict(data_dir: &Path) -> Result<Value, IncidentHttpError> {
    let path = data_dir.join("af-incidents.json");
    match fs::read_to_string(&path) {
        Ok(raw) => {
            let val = serde_json::from_str::<Value>(&raw).map_err(|err| {
                IncidentHttpError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "incidents_store_corrupt",
                    format!("Corrupt incidents store JSON: {err}"),
                )
            })?;
            if !val.is_object() {
                return Err(IncidentHttpError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "incidents_store_corrupt",
                    "Incidents store root must be a JSON object",
                ));
            }
            Ok(normalize_incidents_store(val))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(empty_incidents_store()),
        Err(err) => Err(IncidentHttpError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "incidents_store_read_failed",
            format!("Failed to read incidents store: {err}"),
        )),
    }
}

pub async fn foreign_incident_ids(
    db: &Arc<DeskDb>,
    scope: RecallProjectScope,
    store: Value,
) -> Result<BTreeSet<String>, IncidentHttpError> {
    if !scope.is_restricted() {
        return Ok(BTreeSet::new());
    }
    run_db(db, move |db| {
        let aliases = Registry::aliases(db)?;
        incidents_naming_foreign_owner(&ForeignOwners::new(db, &aliases, &scope), &store)
    })
    .await
    .map_err(|err| {
        IncidentHttpError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "incidents_scope_check_failed",
            format!("Failed to check the incident projects: {err}"),
        )
    })
}

fn incidents_naming_foreign_owner(
    owners: &ForeignOwners<'_>,
    store: &Value,
) -> Result<BTreeSet<String>, DbError> {
    let mut ids = BTreeSet::new();
    for section in ["drafts", "tracking"] {
        for (id, record) in store[section].as_object().into_iter().flatten() {
            if owners.named_in(record)? {
                ids.insert(id.clone());
            }
        }
    }
    for record in store["incidents"].as_array().into_iter().flatten() {
        if let Some(id) = incident_entry_id(record)
            && owners.named_in(record)?
        {
            ids.insert(id.to_string());
        }
    }
    Ok(ids)
}
