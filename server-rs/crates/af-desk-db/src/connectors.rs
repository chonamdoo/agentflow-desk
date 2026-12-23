use std::collections::BTreeSet;

use chrono::{DateTime, SecondsFormat};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::channel_pairings::ct_eq_hex_64;
use crate::migrate::{DbError, DeskDb};
use crate::write::{append_event_on_conn, new_uuid, now_millis, sha256_lower_hex, with_write_tx};

pub const EXTERNAL_CONNECTOR_KINDS: [&str; 9] = [
    "slack",
    "telegram",
    "discord",
    "whatsapp",
    "gmail",
    "imap_smtp",
    "x",
    "threads",
    "linkedin",
];

pub const CONNECTOR_TRANSPORT_MODES: [&str; 6] = [
    "socket",
    "polling",
    "webhook",
    "oauth_polling",
    "imap_smtp",
    "oauth_rest",
];

pub const CONNECTOR_STATES: [&str; 5] = [
    "connected",
    "reconnecting",
    "paused",
    "disconnected",
    "error",
];

pub const OUTBOUND_APPROVAL_TTL_MS: i64 = 15 * 60_000;

#[derive(Debug, Clone)]
pub struct ConnectorRuntimeRecord {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub transport_mode: String,
    pub state: String,
    pub vault_ref: Option<String>,
    pub config_nonsecret: Value,
    pub cursor: Value,
    pub allowlist: Value,
    pub bound_bot_count: u64,
    pub last_inbound_at: Option<String>,
    pub last_outbound_at: Option<String>,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl ConnectorRuntimeRecord {
    pub fn to_status_json(&self, has_credentials: bool) -> Value {
        let cfg = self.config_nonsecret.as_object();
        let account_label = cfg
            .and_then(|o| o.get("accountLabel"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let credential_fingerprint = if has_credentials {
            cfg.and_then(|o| o.get("credentialFingerprint"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        } else {
            None
        };
        let scopes: Vec<String> = cfg
            .and_then(|o| o.get("scopes"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let configured_secret_keys: Vec<String> = if has_credentials {
            cfg.and_then(|o| o.get("configuredSecretKeys"))
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        json!({
            "id": self.id,
            "kind": self.kind,
            "label": self.label,
            "transportMode": self.transport_mode,
            "state": self.state,
            "hasCredentials": has_credentials,
            "credentialFingerprint": credential_fingerprint,
            "configuredSecretKeys": configured_secret_keys,
            "accountLabel": account_label,
            "scopes": scopes,
            "allowlist": self.allowlist,
            "boundBotCount": self.bound_bot_count,
            "lastInboundAt": self.last_inbound_at,
            "lastOutboundAt": self.last_outbound_at,
            "lastError": self.last_error,
            "createdAt": self.created_at,
            "updatedAt": self.updated_at,
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct ConnectorRuntimePatch {
    pub state: Option<String>,
    pub last_error: Option<Option<String>>,
    pub account_label: Option<String>,
    pub last_inbound_at: Option<String>,
    pub last_outbound_at: Option<String>,
    pub cursor_json: Option<Value>,
    pub scopes: Option<Vec<String>>,
    pub vault_ref: Option<Option<String>>,
    pub credential_fingerprint: Option<Option<String>>,
    pub configured_secret_keys: Option<Vec<String>>,
    pub event_kind: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboundSendPreviewData {
    pub connector_id: String,
    pub kind: String,
    pub account_label: String,
    pub recipients_or_target: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    pub body_preview: String,
    pub attachment_count: u64,
    pub attachment_sha256s: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CreateOutboundSendApprovalInput {
    pub bot_id: String,
    pub run_id: String,
    pub action_id: Option<String>,
    pub action_class: String,
    pub preview: OutboundSendPreviewData,
    pub ttl_ms: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct ClaimOutboundSendInput {
    pub approval_id: String,
    pub connector_id: String,
    pub bot_id: String,
    pub run_id: String,
    pub policy_epoch: i64,
    pub estop_epoch: Option<i64>,
    pub payload_sha256: String,
    pub effect_id: String,
}

#[derive(Debug, Clone)]
pub struct OutboundSendApprovalRecord {
    pub approval_id: String,
    pub connector_id: String,
    pub kind: String,
    pub account_label: String,
    pub recipients: Vec<String>,
    pub subject: Option<String>,
    pub body_preview: String,
    pub attachment_sha256s: Vec<String>,
    pub thread_id: Option<String>,
    pub payload_sha256: String,
    pub effect_id: Option<String>,
    pub send_status: String,
    pub bot_id: String,
    pub run_id: String,
    pub action_id: String,
    pub action_class: String,
    pub policy_epoch: i64,
    pub bot_approval_status: String,
    pub expires_at: i64,
    pub created_at: i64,
    pub executed_at: Option<i64>,
}

pub fn millis_to_iso_utc(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .map(|dt| dt.to_rfc3339_opts(SecondsFormat::Millis, true))
        .unwrap_or_default()
}

pub fn is_valid_connector_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 118
        && !id.contains('/')
        && !id.contains("..")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

pub fn is_valid_connector_kind(kind: &str) -> bool {
    EXTERNAL_CONNECTOR_KINDS.contains(&kind)
}

pub fn default_transport_mode_for_kind(kind: &str) -> &'static str {
    match kind {
        "slack" | "discord" => "socket",
        "telegram" => "polling",
        "whatsapp" => "webhook",
        "gmail" => "oauth_polling",
        "imap_smtp" => "imap_smtp",
        "x" | "threads" | "linkedin" => "oauth_rest",
        _ => "webhook",
    }
}

pub fn is_secret_key_name(key: &str) -> bool {
    let dot_normalized = key.replace('.', "_");
    af_redact::is_sensitive_key(key) || af_redact::is_sensitive_key(&dot_normalized)
}

pub fn scrub_secret_keys_from_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                if is_secret_key_name(k) {
                    continue;
                }
                out.insert(k.clone(), scrub_secret_keys_from_value(v));
            }
            Value::Object(out)
        }
        Value::Array(items) => {
            Value::Array(items.iter().map(scrub_secret_keys_from_value).collect())
        }
        other => other.clone(),
    }
}

pub fn normalize_connector_allowlist(raw: Option<&Value>) -> Result<Value, DbError> {
    let mut senders = Vec::new();
    let mut channels = Vec::new();
    let mut owner_only_chat = true;
    if let Some(val) = raw
        && !val.is_null()
    {
        let Some(obj) = val.as_object() else {
            return Err(DbError::InvalidInput {
                code: "invalid_allowlist",
                message: "allowlist must be a JSON object".to_string(),
            });
        };
        if let Some(s) = obj.get("allowlistedSenders")
            && !s.is_null()
        {
            let Some(arr) = s.as_array() else {
                return Err(DbError::InvalidInput {
                    code: "invalid_allowlist",
                    message: "allowlist.allowlistedSenders must be an array of strings".to_string(),
                });
            };
            for item in arr {
                let Some(text) = item.as_str() else {
                    return Err(DbError::InvalidInput {
                        code: "invalid_allowlist",
                        message: "allowlist.allowlistedSenders entries must be strings".to_string(),
                    });
                };
                let trimmed = text.trim();
                if !trimmed.is_empty() && !senders.iter().any(|existing| existing == trimmed) {
                    senders.push(trimmed.to_string());
                }
            }
        }
        if let Some(c) = obj.get("allowlistedChannels")
            && !c.is_null()
        {
            let Some(arr) = c.as_array() else {
                return Err(DbError::InvalidInput {
                    code: "invalid_allowlist",
                    message: "allowlist.allowlistedChannels must be an array of strings"
                        .to_string(),
                });
            };
            for item in arr {
                let Some(text) = item.as_str() else {
                    return Err(DbError::InvalidInput {
                        code: "invalid_allowlist",
                        message: "allowlist.allowlistedChannels entries must be strings"
                            .to_string(),
                    });
                };
                let trimmed = text.trim();
                if !trimmed.is_empty() && !channels.iter().any(|existing| existing == trimmed) {
                    channels.push(trimmed.to_string());
                }
            }
        }
        match obj.get("ownerOnlyChat") {
            None | Some(Value::Null) => {}
            Some(Value::Bool(v)) => owner_only_chat = *v,
            Some(_) => {
                return Err(DbError::InvalidInput {
                    code: "invalid_allowlist",
                    message: "allowlist.ownerOnlyChat must be a boolean".to_string(),
                });
            }
        }
    }
    Ok(json!({
        "allowlistedSenders": senders,
        "allowlistedChannels": channels,
        "ownerOnlyChat": owner_only_chat,
    }))
}

pub fn compute_outbound_send_payload_sha256(preview: &OutboundSendPreviewData) -> String {
    let canonical = json!({
        "accountLabel": preview.account_label,
        "attachmentCount": preview.attachment_count,
        "attachmentSha256s": preview.attachment_sha256s,
        "bodyPreview": preview.body_preview,
        "connectorId": preview.connector_id,
        "kind": preview.kind,
        "recipientsOrTarget": preview.recipients_or_target,
        "subject": preview.subject,
        "threadId": preview.thread_id,
    });
    let encoded = serde_json::to_vec(&canonical).unwrap_or_default();
    sha256_lower_hex(&encoded)
}

fn is_lower_hex_64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn parse_string_vec_opt(raw: Option<&Value>, field: &str) -> Result<Option<Vec<String>>, DbError> {
    match raw {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            let mut seen = BTreeSet::new();
            for item in arr {
                let Some(s) = item.as_str() else {
                    return Err(DbError::InvalidInput {
                        code: "invalid_scopes",
                        message: format!("{field} entries must be strings"),
                    });
                };
                let trimmed = s.trim();
                if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
                    out.push(trimmed.to_string());
                }
            }
            Ok(Some(out))
        }
        Some(_) => Err(DbError::InvalidInput {
            code: "invalid_scopes",
            message: format!("{field} must be an array of strings"),
        }),
    }
}

fn map_connector_row(r: &Row<'_>) -> rusqlite::Result<ConnectorRuntimeRecord> {
    let cfg_raw: String = r.get(6)?;
    let cursor_raw: String = r.get(7)?;
    let allow_raw: String = r.get(8)?;
    let allow_parsed: Value = serde_json::from_str(&allow_raw).unwrap_or_else(|_| json!({}));
    let allowlist = normalize_connector_allowlist(Some(&allow_parsed)).unwrap_or_else(|_| {
        json!({
            "allowlistedSenders": [],
            "allowlistedChannels": [],
            "ownerOnlyChat": true,
        })
    });
    Ok(ConnectorRuntimeRecord {
        id: r.get(0)?,
        kind: r.get(1)?,
        label: r.get(2)?,
        transport_mode: r.get(3)?,
        state: r.get(4)?,
        vault_ref: r.get(5)?,
        config_nonsecret: serde_json::from_str(&cfg_raw).unwrap_or_else(|_| json!({})),
        cursor: serde_json::from_str(&cursor_raw).unwrap_or_else(|_| json!({})),
        allowlist,
        last_inbound_at: r.get(9)?,
        last_outbound_at: r.get(10)?,
        last_error: r.get(11)?,
        created_at: millis_to_iso_utc(r.get::<_, i64>(12)?),
        updated_at: millis_to_iso_utc(r.get::<_, i64>(13)?),
        bound_bot_count: u64::try_from(r.get::<_, i64>(14)?.max(0)).unwrap_or(0),
    })
}

fn get_connector_on_conn(
    conn: &Connection,
    id: &str,
) -> Result<Option<ConnectorRuntimeRecord>, DbError> {
    let rec = conn
        .query_row(
            "SELECT c.id, c.kind, c.label, c.transport_mode, c.state, c.vault_ref, \
                    c.config_json_nonsecret, c.cursor_json, c.allowlist_json, \
                    c.last_inbound_at, c.last_outbound_at, c.last_error, \
                    c.created_at, c.updated_at, \
                    (SELECT COUNT(*) FROM bot_channel_bindings b WHERE b.connector_id = c.id) \
             FROM external_connectors c WHERE c.id = ?1",
            [id],
            map_connector_row,
        )
        .optional()?;
    Ok(rec)
}

impl DeskDb {
    pub fn upsert_connector_with_vault_meta(
        &self,
        input: &Value,
        vault_ref: Option<&str>,
        credential_fingerprint: Option<&str>,
        configured_secret_keys: Option<&[String]>,
    ) -> Result<ConnectorRuntimeRecord, DbError> {
        let id = match input.get("id") {
            None | Some(Value::Null) => new_uuid(),
            Some(Value::String(s)) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    new_uuid()
                } else {
                    trimmed.to_string()
                }
            }
            Some(_) => {
                return Err(DbError::InvalidInput {
                    code: "invalid_connector_id",
                    message: "id must be a string".to_string(),
                });
            }
        };
        if !is_valid_connector_id(&id) {
            return Err(DbError::InvalidInput {
                code: "invalid_connector_id",
                message: "Connector id must contain only ASCII letters, digits, '.', '_', or '-'"
                    .to_string(),
            });
        }
        let kind = match input.get("kind").and_then(Value::as_str).map(str::trim) {
            Some(k) if is_valid_connector_kind(k) => k.to_string(),
            None => "slack".to_string(),
            Some(other) => {
                return Err(DbError::InvalidInput {
                    code: "invalid_connector_kind",
                    message: format!("Unsupported connector kind '{other}'"),
                });
            }
        };
        let label = input
            .get("label")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&kind)
            .to_string();
        let transport_mode = match input
            .get("transportMode")
            .and_then(Value::as_str)
            .map(str::trim)
        {
            Some(m) if CONNECTOR_TRANSPORT_MODES.contains(&m) => m.to_string(),
            None | Some("") => default_transport_mode_for_kind(&kind).to_string(),
            Some(other) => {
                return Err(DbError::InvalidInput {
                    code: "invalid_transport_mode",
                    message: format!("Unsupported transportMode '{other}'"),
                });
            }
        };
        let requested_state = input
            .get("state")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| CONNECTOR_STATES.contains(s))
            .map(str::to_string);
        let requested_scopes = parse_string_vec_opt(input.get("scopes"), "scopes")?;
        let requested_allowlist = if input.get("allowlist").is_some() {
            Some(normalize_connector_allowlist(input.get("allowlist"))?)
        } else {
            None
        };
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing = get_connector_on_conn(tx, &id)?;
                let mut merged_cfg = existing
                    .as_ref()
                    .and_then(|e| e.config_nonsecret.as_object().cloned())
                    .unwrap_or_default();

                if let Some(cfg_val) = input.get("config")
                    && cfg_val.is_object()
                    && let Value::Object(scrubbed) = scrub_secret_keys_from_value(cfg_val)
                {
                    for (k, v) in scrubbed {
                        merged_cfg.insert(k, v);
                    }
                }
                if let Some(acct) = input
                    .get("accountLabel")
                    .and_then(Value::as_str)
                    .map(str::trim)
                {
                    if acct.is_empty() {
                        merged_cfg.remove("accountLabel");
                    } else {
                        merged_cfg.insert("accountLabel".to_string(), Value::String(acct.into()));
                    }
                }
                if let Some(scopes) = requested_scopes {
                    merged_cfg.insert("scopes".to_string(), json!(scopes));
                }
                for nonsecret_field in [
                    "apiBaseUrl",
                    "webhookUrl",
                    "endpoint",
                    "url",
                    "baseUrl",
                    "oauthAuthorizeUrl",
                    "oauthTokenUrl",
                    "oauthClientId",
                    "imapHost",
                    "imapPort",
                    "smtpHost",
                    "smtpPort",
                    "phoneNumberId",
                    "username",
                ] {
                    if let Some(val) = input.get(nonsecret_field)
                        && !val.is_null()
                    {
                        merged_cfg.insert(nonsecret_field.to_string(), val.clone());
                    }
                }
                if let Some(fp) = credential_fingerprint {
                    merged_cfg.insert(
                        "credentialFingerprint".to_string(),
                        Value::String(fp.to_string()),
                    );
                }
                if let Some(keys) = configured_secret_keys {
                    merged_cfg.insert("configuredSecretKeys".to_string(), json!(keys));
                }

                let final_vault_ref = vault_ref
                    .map(str::to_string)
                    .or_else(|| existing.as_ref().and_then(|e| e.vault_ref.clone()));
                let final_state = requested_state
                    .or_else(|| existing.as_ref().map(|e| e.state.clone()))
                    .unwrap_or_else(|| "disconnected".to_string());
                let final_allowlist = requested_allowlist
                    .or_else(|| existing.as_ref().map(|e| e.allowlist.clone()))
                    .unwrap_or_else(|| {
                        json!({
                            "allowlistedSenders": [],
                            "allowlistedChannels": [],
                            "ownerOnlyChat": true,
                        })
                    });

                let cfg_str = serde_json::to_string(&Value::Object(merged_cfg))?;
                let allow_str = serde_json::to_string(&final_allowlist)?;

                tx.execute(
                    "INSERT INTO external_connectors (id, kind, label, transport_mode, state, \
                     vault_ref, config_json_nonsecret, cursor_json, allowlist_json, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, '{}', ?8, ?9, ?9) \
                     ON CONFLICT(id) DO UPDATE SET \
                       kind = excluded.kind, \
                       label = excluded.label, \
                       transport_mode = excluded.transport_mode, \
                       state = excluded.state, \
                       vault_ref = excluded.vault_ref, \
                       config_json_nonsecret = excluded.config_json_nonsecret, \
                       allowlist_json = excluded.allowlist_json, \
                       updated_at = excluded.updated_at",
                    params![
                        id,
                        kind,
                        label,
                        transport_mode,
                        final_state,
                        final_vault_ref,
                        cfg_str,
                        allow_str,
                        now
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "connector.upserted",
                    &json!({ "id": id, "kind": kind, "state": final_state }),
                )?;
                get_connector_on_conn(tx, &id)?.ok_or_else(|| DbError::NotFound {
                    code: "connector_not_found",
                    message: format!("Connector '{id}' not found after upsert"),
                })
            })
        })
    }

    pub fn get_connector_runtime_record(
        &self,
        id: &str,
    ) -> Result<Option<ConnectorRuntimeRecord>, DbError> {
        self.with_conn(|conn| get_connector_on_conn(conn, id))
    }

    pub fn list_connectors_rich(&self) -> Result<Vec<ConnectorRuntimeRecord>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT c.id, c.kind, c.label, c.transport_mode, c.state, c.vault_ref, \
                        c.config_json_nonsecret, c.cursor_json, c.allowlist_json, \
                        c.last_inbound_at, c.last_outbound_at, c.last_error, \
                        c.created_at, c.updated_at, \
                        (SELECT COUNT(*) FROM bot_channel_bindings b WHERE b.connector_id = c.id) \
                 FROM external_connectors c ORDER BY c.created_at DESC, c.id ASC",
            )?;
            let rows = stmt
                .query_map([], map_connector_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn update_connector_runtime(
        &self,
        id: &str,
        patch: &ConnectorRuntimePatch,
    ) -> Result<ConnectorRuntimeRecord, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing = get_connector_on_conn(tx, id)?.ok_or_else(|| DbError::NotFound {
                    code: "connector_not_found",
                    message: format!("Connector '{id}' not found"),
                })?;
                let next_state = match patch.state.as_deref() {
                    Some(s) if CONNECTOR_STATES.contains(&s) => s.to_string(),
                    Some(other) => {
                        return Err(DbError::InvalidInput {
                            code: "invalid_connector_state",
                            message: format!("Invalid connector state '{other}'"),
                        });
                    }
                    None => existing.state.clone(),
                };
                let next_last_error = match &patch.last_error {
                    Some(val) => val.clone(),
                    None => existing.last_error.clone(),
                };
                let next_last_inbound = patch
                    .last_inbound_at
                    .clone()
                    .or_else(|| existing.last_inbound_at.clone());
                let next_last_outbound = patch
                    .last_outbound_at
                    .clone()
                    .or_else(|| existing.last_outbound_at.clone());
                let next_cursor = patch
                    .cursor_json
                    .clone()
                    .unwrap_or_else(|| existing.cursor.clone());
                let next_vault_ref = match &patch.vault_ref {
                    Some(v) => v.clone(),
                    None => existing.vault_ref.clone(),
                };

                let mut cfg = existing
                    .config_nonsecret
                    .as_object()
                    .cloned()
                    .unwrap_or_default();
                if let Some(acct) = patch.account_label.as_deref().map(str::trim)
                    && !acct.is_empty()
                {
                    cfg.insert("accountLabel".to_string(), Value::String(acct.to_string()));
                }
                if let Some(scopes) = &patch.scopes {
                    cfg.insert("scopes".to_string(), json!(scopes));
                }
                if let Some(fp) = &patch.credential_fingerprint {
                    match fp {
                        Some(v) => {
                            cfg.insert("credentialFingerprint".to_string(), Value::String(v.clone()));
                        }
                        None => {
                            cfg.remove("credentialFingerprint");
                        }
                    }
                }
                if let Some(keys) = &patch.configured_secret_keys {
                    cfg.insert("configuredSecretKeys".to_string(), json!(keys));
                }

                let cfg_str = serde_json::to_string(&Value::Object(cfg))?;
                let cursor_str = serde_json::to_string(&next_cursor)?;
                tx.execute(
                    "UPDATE external_connectors \
                     SET state = ?2, vault_ref = ?3, config_json_nonsecret = ?4, cursor_json = ?5, \
                         last_inbound_at = ?6, last_outbound_at = ?7, last_error = ?8, updated_at = ?9 \
                     WHERE id = ?1",
                    params![
                        id,
                        next_state,
                        next_vault_ref,
                        cfg_str,
                        cursor_str,
                        next_last_inbound,
                        next_last_outbound,
                        next_last_error,
                        now
                    ],
                )?;
                if let Some(event_kind) = patch.event_kind {
                    append_event_on_conn(
                        tx,
                        None,
                        event_kind,
                        &json!({ "id": id, "state": next_state }),
                    )?;
                }
                get_connector_on_conn(tx, id)?.ok_or_else(|| DbError::NotFound {
                    code: "connector_not_found",
                    message: format!("Connector '{id}' not found"),
                })
            })
        })
    }

    pub fn list_mcp_connector_summaries(&self) -> Result<Vec<Value>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT bot_id, connector_id, verified_read_only, vault_ref \
                 FROM bot_connections ORDER BY bot_id ASC, connector_id ASC",
            )?;
            let rows = stmt
                .query_map([], |r| {
                    let vault_ref: Option<String> = r.get(3)?;
                    Ok(json!({
                        "botId": r.get::<_, String>(0)?,
                        "connectorId": r.get::<_, String>(1)?,
                        "verifiedReadOnly": r.get::<_, i64>(2)? != 0,
                        "hasVaultRef": vault_ref.as_deref().is_some_and(|s| !s.is_empty()),
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn create_outbound_send_approval(
        &self,
        input: &CreateOutboundSendApprovalInput,
    ) -> Result<(OutboundSendApprovalRecord, Value), DbError> {
        let action_class = match input.action_class.as_str() {
            "send" | "write_external" => input.action_class.as_str(),
            other => {
                return Err(DbError::InvalidInput {
                    code: "invalid_action_class",
                    message: format!("Unsupported outbound actionClass '{other}'"),
                });
            }
        };
        if input.preview.recipients_or_target.is_empty() {
            return Err(DbError::InvalidInput {
                code: "empty_recipients",
                message: "recipientsOrTarget must contain at least one recipient or target"
                    .to_string(),
            });
        }
        if input.preview.body_preview.trim().is_empty() {
            return Err(DbError::InvalidInput {
                code: "empty_body_preview",
                message: "bodyPreview must be non-empty".to_string(),
            });
        }
        for sha in &input.preview.attachment_sha256s {
            if !is_lower_hex_64(sha) {
                return Err(DbError::InvalidInput {
                    code: "invalid_attachment_sha256",
                    message: "attachmentSha256s entries must be 64-character lowercase hex"
                        .to_string(),
                });
            }
        }
        let payload_sha256 = compute_outbound_send_payload_sha256(&input.preview);
        let approval_id = format!("send_{}", new_uuid());
        let action_id = input
            .action_id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("act_{}", new_uuid()));
        let now = now_millis();
        let ttl = input
            .ttl_ms
            .unwrap_or(OUTBOUND_APPROVAL_TTL_MS)
            .clamp(5_000, 60 * 60_000);
        let expires_at = now + ttl;

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let connector = get_connector_on_conn(tx, &input.preview.connector_id)?
                    .ok_or_else(|| DbError::NotFound {
                        code: "connector_not_found",
                        message: format!("Connector '{}' not found", input.preview.connector_id),
                    })?;
                if connector.kind != input.preview.kind {
                    return Err(DbError::InvalidInput {
                        code: "connector_kind_mismatch",
                        message: "Preview kind does not match stored connector kind".to_string(),
                    });
                }
                let binding_mode: Option<String> = tx
                    .query_row(
                        "SELECT mode FROM bot_channel_bindings WHERE bot_id = ?1 AND connector_id = ?2",
                        params![input.bot_id, input.preview.connector_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                match binding_mode.as_deref() {
                    Some("send_with_approval" | "owner_chat") => {}
                    Some(other) => {
                        return Err(DbError::Forbidden {
                            code: "binding_send_forbidden",
                            message: format!(
                                "Bot channel binding mode '{other}' does not allow outbound sends"
                            ),
                        });
                    }
                    None => {
                        return Err(DbError::Forbidden {
                            code: "binding_not_found",
                            message: "Bot is not bound to this connector".to_string(),
                        });
                    }
                }
                let policy_epoch: i64 = tx
                    .query_row(
                        "SELECT policy_epoch FROM action_ticket_bot_epochs WHERE bot_id = ?1",
                        [&input.bot_id],
                        |r| r.get(0),
                    )
                    .optional()?
                    .unwrap_or(1)
                    .max(1);

                tx.execute(
                    "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, \
                     reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, 0, 1, ?6, ?7, 'pending', ?8, ?9)",
                    params![
                        approval_id,
                        input.bot_id,
                        input.run_id,
                        action_id,
                        action_class,
                        payload_sha256,
                        policy_epoch,
                        now,
                        expires_at
                    ],
                )?;

                let recips_json = serde_json::to_string(&input.preview.recipients_or_target)?;
                let att_json = serde_json::to_string(&input.preview.attachment_sha256s)?;
                tx.execute(
                    "INSERT INTO outbound_send_approvals (approval_id, connector_id, kind, account_label, \
                     recipients_json, subject, body_preview, attachments_json, thread_id, payload_sha256, \
                     status, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'pending', ?11)",
                    params![
                        approval_id,
                        input.preview.connector_id,
                        input.preview.kind,
                        input.preview.account_label,
                        recips_json,
                        input.preview.subject,
                        input.preview.body_preview,
                        att_json,
                        input.preview.thread_id,
                        payload_sha256,
                        now
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.approval.created",
                    &json!({
                        "approvalId": approval_id,
                        "botId": input.bot_id,
                        "runId": input.run_id,
                        "actionId": action_id,
                    }),
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "connector.send_requested",
                    &json!({
                        "approvalId": approval_id,
                        "connectorId": input.preview.connector_id,
                        "botId": input.bot_id,
                        "runId": input.run_id,
                    }),
                )?;

                let preview_json = json!({
                    "connectorId": input.preview.connector_id,
                    "kind": input.preview.kind,
                    "accountLabel": input.preview.account_label,
                    "recipientsOrTarget": input.preview.recipients_or_target,
                    "subject": input.preview.subject,
                    "bodyPreview": input.preview.body_preview,
                    "attachmentCount": input.preview.attachment_count,
                    "attachmentSha256s": input.preview.attachment_sha256s,
                    "threadId": input.preview.thread_id,
                    "payloadSha256": payload_sha256,
                });
                let rec = OutboundSendApprovalRecord {
                    approval_id: approval_id.clone(),
                    connector_id: input.preview.connector_id.clone(),
                    kind: input.preview.kind.clone(),
                    account_label: input.preview.account_label.clone(),
                    recipients: input.preview.recipients_or_target.clone(),
                    subject: input.preview.subject.clone(),
                    body_preview: input.preview.body_preview.clone(),
                    attachment_sha256s: input.preview.attachment_sha256s.clone(),
                    thread_id: input.preview.thread_id.clone(),
                    payload_sha256,
                    effect_id: None,
                    send_status: "pending".to_string(),
                    bot_id: input.bot_id.clone(),
                    run_id: input.run_id.clone(),
                    action_id,
                    action_class: action_class.to_string(),
                    policy_epoch,
                    bot_approval_status: "pending".to_string(),
                    expires_at,
                    created_at: now,
                    executed_at: None,
                };
                Ok((rec, preview_json))
            })
        })
    }

    pub fn load_outbound_send_approval(
        &self,
        approval_id: &str,
    ) -> Result<Option<OutboundSendApprovalRecord>, DbError> {
        self.with_conn(|conn| {
            let rec = conn
                .query_row(
                    "SELECT o.approval_id, o.connector_id, o.kind, o.account_label, \
                            o.recipients_json, o.subject, o.body_preview, o.attachments_json, \
                            o.thread_id, o.payload_sha256, o.effect_id, o.status, \
                            b.bot_id, b.run_id, b.action_id, b.action_class, b.policy_epoch, \
                            b.status, b.expires_at, o.created_at, o.executed_at \
                     FROM outbound_send_approvals o \
                     JOIN bot_approvals b ON b.approval_id = o.approval_id \
                     WHERE o.approval_id = ?1",
                    [approval_id],
                    |r| {
                        let recips_raw: String = r.get(4)?;
                        let att_raw: String = r.get(7)?;
                        Ok(OutboundSendApprovalRecord {
                            approval_id: r.get(0)?,
                            connector_id: r.get(1)?,
                            kind: r.get(2)?,
                            account_label: r.get(3)?,
                            recipients: serde_json::from_str(&recips_raw).unwrap_or_default(),
                            subject: r.get(5)?,
                            body_preview: r.get(6)?,
                            attachment_sha256s: serde_json::from_str(&att_raw).unwrap_or_default(),
                            thread_id: r.get(8)?,
                            payload_sha256: r.get(9)?,
                            effect_id: r.get(10)?,
                            send_status: r.get(11)?,
                            bot_id: r.get(12)?,
                            run_id: r.get(13)?,
                            action_id: r.get(14)?,
                            action_class: r.get(15)?,
                            policy_epoch: r.get(16)?,
                            bot_approval_status: r.get(17)?,
                            expires_at: r.get(18)?,
                            created_at: r.get(19)?,
                            executed_at: r.get(20)?,
                        })
                    },
                )
                .optional()?;
            Ok(rec)
        })
    }

    pub fn claim_outbound_send_approval(
        &self,
        input: &ClaimOutboundSendInput,
    ) -> Result<String, DbError> {
        struct ClaimApprovalRow {
            connector_id: String,
            payload_sha256: String,
            send_status: String,
            bot_id: String,
            run_id: String,
            policy_epoch: i64,
            bot_status: String,
            expires_at: i64,
        }
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if crate::write_bots::is_estop_on_conn(tx)? {
                    return Err(DbError::Conflict {
                        code: "estop_active",
                        message: "Global E-Stop is active; outbound send execution is blocked"
                            .to_string(),
                    });
                }
                if let Some(approved) = input.estop_epoch
                    && approved != crate::write_bots::estop_epoch_on_conn(tx)?
                {
                    return Err(DbError::Conflict {
                        code: "estop_epoch_changed",
                        message: "Desk was stopped after this send was approved".to_string(),
                    });
                }
                let row = tx
                    .query_row(
                        "SELECT o.connector_id, o.payload_sha256, o.status, \
                                b.bot_id, b.run_id, b.policy_epoch, b.status, b.expires_at \
                         FROM outbound_send_approvals o \
                         JOIN bot_approvals b ON b.approval_id = o.approval_id \
                         WHERE o.approval_id = ?1",
                        [&input.approval_id],
                        |r| {
                            Ok(ClaimApprovalRow {
                                connector_id: r.get(0)?,
                                payload_sha256: r.get(1)?,
                                send_status: r.get(2)?,
                                bot_id: r.get(3)?,
                                run_id: r.get(4)?,
                                policy_epoch: r.get(5)?,
                                bot_status: r.get(6)?,
                                expires_at: r.get(7)?,
                            })
                        },
                    )
                    .optional()?;
                let Some(rec) = row else {
                    return Err(DbError::NotFound {
                        code: "approval_not_found",
                        message: "Outbound send approval not found".to_string(),
                    });
                };

                if rec.send_status != "pending" || rec.bot_status == "consumed" {
                    return Err(DbError::Conflict {
                        code: "approval_already_consumed",
                        message: "Outbound send approval has already been executed or closed"
                            .to_string(),
                    });
                }
                if rec.bot_status != "approved" {
                    return Err(DbError::Forbidden {
                        code: "approval_not_approved",
                        message: "Outbound send requires explicit owner approval before execution"
                            .to_string(),
                    });
                }
                if now > rec.expires_at {
                    return Err(DbError::Conflict {
                        code: "approval_expired",
                        message: "Outbound send approval has expired".to_string(),
                    });
                }
                if rec.connector_id != input.connector_id
                    || rec.bot_id != input.bot_id
                    || rec.run_id != input.run_id
                {
                    return Err(DbError::Conflict {
                        code: "approval_scope_mismatch",
                        message: "Approval does not match connectorId, botId, or runId".to_string(),
                    });
                }
                if rec.policy_epoch != input.policy_epoch {
                    return Err(DbError::Conflict {
                        code: "policy_epoch_mismatch",
                        message: "Approval policyEpoch is stale".to_string(),
                    });
                }
                if !ct_eq_hex_64(&rec.payload_sha256, &input.payload_sha256) {
                    return Err(DbError::Conflict {
                        code: "payload_hash_mismatch",
                        message: "Outbound payload digest does not match approved preview"
                            .to_string(),
                    });
                }
                let connector_exists = get_connector_on_conn(tx, &rec.connector_id)?.is_some();
                if !connector_exists {
                    return Err(DbError::NotFound {
                        code: "connector_not_found",
                        message: "Connector has been removed".to_string(),
                    });
                }
                let bot_active: bool = tx
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM bots WHERE bot_id = ?1 AND state = 'active')",
                        [&rec.bot_id],
                        |r| r.get(0),
                    )?;
                if !bot_active {
                    return Err(DbError::Conflict {
                        code: "bot_not_active",
                        message: "Bot is not active".to_string(),
                    });
                }
                let binding_mode: Option<String> = tx
                    .query_row(
                        "SELECT mode FROM bot_channel_bindings WHERE bot_id = ?1 AND connector_id = ?2",
                        params![rec.bot_id, rec.connector_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                match binding_mode.as_deref() {
                    Some("send_with_approval" | "owner_chat") => {}
                    Some(_) => {
                        return Err(DbError::Forbidden {
                            code: "binding_send_forbidden",
                            message: "Bot channel binding no longer allows outbound sends"
                                .to_string(),
                        });
                    }
                    None => {
                        return Err(DbError::Forbidden {
                            code: "binding_not_found",
                            message: "Bot is no longer bound to this connector".to_string(),
                        });
                    }
                }

                let updated_bot = tx.execute(
                    "UPDATE bot_approvals \
                     SET status = 'consumed', consumed_at = ?2 \
                     WHERE approval_id = ?1 AND status = 'approved'",
                    params![input.approval_id, now],
                )?;
                if updated_bot == 0 {
                    return Err(DbError::Conflict {
                        code: "approval_already_consumed",
                        message: "Outbound send approval was already consumed".to_string(),
                    });
                }
                let updated_send = tx.execute(
                    "UPDATE outbound_send_approvals \
                     SET status = 'executed', effect_id = ?2, executed_at = ?3 \
                     WHERE approval_id = ?1 AND connector_id = ?4 AND status = 'pending'",
                    params![input.approval_id, input.effect_id, now, input.connector_id],
                )?;
                if updated_send == 0 {
                    return Err(DbError::Conflict {
                        code: "approval_already_consumed",
                        message: "Outbound send approval is no longer pending".to_string(),
                    });
                }
                Ok(rec.payload_sha256)
            })
        })
    }

    pub fn finalize_outbound_send_success(
        &self,
        approval_id: &str,
        connector_id: &str,
        effect_id: &str,
        delivered_at_iso: &str,
    ) -> Result<(), DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "UPDATE external_connectors \
                     SET last_outbound_at = ?2, last_error = NULL, updated_at = ?3 \
                     WHERE id = ?1",
                    params![connector_id, delivered_at_iso, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "connector.send_executed",
                    &json!({
                        "approvalId": approval_id,
                        "connectorId": connector_id,
                        "effectId": effect_id,
                    }),
                )?;
                Ok(())
            })
        })
    }

    pub fn withdraw_unsent_outbound_approval(&self, approval_id: &str) -> Result<(), DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let withdrawn = tx.execute(
                    "UPDATE outbound_send_approvals SET status = 'void' \
                     WHERE approval_id = ?1 AND status = 'pending'",
                    [approval_id],
                )?;
                if withdrawn > 0 {
                    tx.execute(
                        "UPDATE bot_approvals SET status = 'void' \
                         WHERE approval_id = ?1 AND status IN ('pending', 'approved')",
                        [approval_id],
                    )?;
                }
                Ok(())
            })
        })
    }

    pub fn void_failed_outbound_send(
        &self,
        approval_id: &str,
        connector_id: &str,
        error_msg: &str,
    ) -> Result<(), DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "UPDATE outbound_send_approvals \
                     SET status = 'void' \
                     WHERE approval_id = ?1 AND connector_id = ?2 AND status = 'executed'",
                    params![approval_id, connector_id],
                )?;
                tx.execute(
                    "UPDATE external_connectors \
                     SET last_error = ?2, updated_at = ?3 \
                     WHERE id = ?1",
                    params![connector_id, error_msg, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "connector.send_failed",
                    &json!({
                        "approvalId": approval_id,
                        "connectorId": connector_id,
                    }),
                )?;
                Ok(())
            })
        })
    }
}
