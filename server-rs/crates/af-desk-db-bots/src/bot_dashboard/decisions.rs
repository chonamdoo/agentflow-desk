use std::collections::HashSet;

use rusqlite::Connection;
use serde_json::{Value, json};

use super::{ensure_owner_actor, parse_evidence_links, sanitize_text};
use af_desk_db_core::DbError;
use af_desk_db_core::sha256_lower_hex;

const MAX_DECISIONS: usize = 64;
const EMPTY_DECISIONS_JSON: &str = "[]";

pub(super) struct DecisionsRequest<'a> {
    items: &'a [Value],
    expected_version: Option<&'a str>,
}

fn invalid_payload(message: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code: "invalid_decisions_payload",
        message: message.into(),
    }
}

impl<'a> DecisionsRequest<'a> {
    pub(super) fn parse(body: &'a Value) -> Result<Self, DbError> {
        let items = body
            .get("decisionItems")
            .and_then(Value::as_array)
            .ok_or_else(|| invalid_payload("Expected decisionItems array"))?;
        if items.len() > MAX_DECISIONS {
            return Err(invalid_payload(format!(
                "decisionItems accepts at most {MAX_DECISIONS} items"
            )));
        }
        let expected_version = match body.get("expectedDecisionsVersion") {
            None | Some(Value::Null) => None,
            Some(Value::String(version)) => Some(version.as_str()),
            Some(_) => {
                return Err(invalid_payload("expectedDecisionsVersion must be a string"));
            }
        };
        Ok(Self {
            items,
            expected_version,
        })
    }

    pub(super) fn check_version(&self, stored_json: Option<&str>) -> Result<(), DbError> {
        match self.expected_version {
            Some(expected) if expected != decisions_version(stored_json) => {
                Err(DbError::Conflict {
                    code: "dashboard_decisions_conflict",
                    message: "Dashboard decisions changed since they were read".to_string(),
                })
            }
            _ => Ok(()),
        }
    }

    pub(super) fn normalize(
        &self,
        conn: &Connection,
        bot_id: &str,
        actor_kind: &str,
        stored_json: Option<&str>,
        now: i64,
    ) -> Result<Vec<Value>, DbError> {
        let mut items = Vec::with_capacity(self.items.len());
        for (idx, raw) in self.items.iter().enumerate() {
            items.push(normalize_item(conn, bot_id, idx, raw, now)?);
        }
        if fill_missing_ids(&mut items) {
            return Err(invalid_payload("decisionItems contains a repeated itemId"));
        }
        let Err(denied) = ensure_owner_actor(actor_kind) else {
            return Ok(items);
        };
        let mut closed = Vec::new();
        for (idx, raw) in stored_decisions(stored_json).iter().enumerate() {
            let item = normalize_item(conn, bot_id, idx, raw, now)?;
            if is_closed(&item) {
                closed.push(item);
            }
        }
        let keeps_closed = closed.iter().all(|item| items.contains(item));
        let closes_more = items
            .iter()
            .any(|item| is_closed(item) && !closed.contains(item));
        if keeps_closed && !closes_more {
            Ok(items)
        } else {
            Err(denied)
        }
    }
}

pub(super) fn decisions_version(stored_json: Option<&str>) -> String {
    sha256_lower_hex(stored_json.unwrap_or(EMPTY_DECISIONS_JSON).as_bytes())
}

pub(super) fn stored_decisions(stored_json: Option<&str>) -> Vec<Value> {
    let mut items: Vec<Value> = stored_json
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default();
    fill_missing_ids(&mut items);
    items
}

fn is_closed(item: &Value) -> bool {
    item.get("status").and_then(Value::as_str) != Some("open")
}

fn fill_missing_ids(items: &mut [Value]) -> bool {
    let mut used = HashSet::new();
    let mut missing = Vec::new();
    let mut repeated = false;
    for (idx, item) in items.iter().enumerate() {
        match item.get("itemId").and_then(Value::as_str) {
            Some(id) if used.insert(id.to_string()) => {}
            Some(_) => {
                repeated = true;
                missing.push(idx);
            }
            None => missing.push(idx),
        }
    }
    for idx in missing {
        let mut number = idx + 1;
        while !used.insert(format!("dec-{number}")) {
            number += 1;
        }
        if let Some(fields) = items[idx].as_object_mut() {
            fields.insert("itemId".to_string(), json!(format!("dec-{number}")));
        }
    }
    repeated
}

fn normalize_item(
    conn: &Connection,
    bot_id: &str,
    idx: usize,
    raw: &Value,
    now: i64,
) -> Result<Value, DbError> {
    let text = |key: &str, max_len: usize| {
        raw.get(key)
            .and_then(Value::as_str)
            .map(|s| sanitize_text(s, max_len))
            .filter(|s| !s.is_empty())
    };
    let title = text("title", 160).ok_or_else(|| DbError::InvalidInput {
        code: "invalid_decision_title",
        message: format!("Decision item at index {idx} requires non-empty title"),
    })?;
    let status = raw
        .get("status")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "open".to_string());
    if !matches!(status.as_str(), "open" | "resolved" | "dismissed") {
        return Err(DbError::InvalidInput {
            code: "invalid_decision_status",
            message: format!("Unsupported decision status '{status}'"),
        });
    }
    let evidence_links = parse_evidence_links(conn, bot_id, raw.get("evidenceLinks"))?;
    let mut item = json!({
        "title": title,
        "reason": text("reason", 300).unwrap_or_default(),
        "status": status,
        "evidenceLinks": evidence_links,
        "updatedAt": now,
    });
    if let (Some(id), Some(fields)) = (text("itemId", 64), item.as_object_mut()) {
        fields.insert("itemId".to_string(), json!(id));
    }
    Ok(item)
}
