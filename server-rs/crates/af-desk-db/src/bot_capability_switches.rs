use std::collections::BTreeMap;

use rusqlite::{Connection, params};
use serde_json::{Map, Value, json};

use crate::bot_policy::COMPUTER_APP_CAPABILITY;
use crate::migrate::DbError;
use crate::write::append_event_on_conn;

const READ: &str = "browser.read";
const INTERACT: &str = "browser.interact";
const KNOWN_CAPABILITIES: &[&str] = &[
    READ,
    INTERACT,
    COMPUTER_APP_CAPABILITY,
    "fs.write",
    "project.read",
    "qa.read",
];

struct Switch {
    capability: &'static str,
    off_field: &'static str,
    granted_scope: &'static str,
}

const SWITCHES: [Switch; 2] = [
    Switch {
        capability: READ,
        off_field: "enabled",
        granted_scope: r#"{"enabled":true}"#,
    },
    Switch {
        capability: INTERACT,
        off_field: "allowInteract",
        granted_scope: "{}",
    },
];

impl Switch {
    fn find(capability: &str) -> Option<&'static Self> {
        SWITCHES
            .iter()
            .find(|switch| switch.capability == capability)
    }

    fn is_on(&self, scope: &Value) -> bool {
        scope.get(self.off_field).and_then(Value::as_bool) != Some(false)
    }

    fn accepts(&self, scope: &Map<String, Value>) -> bool {
        scope
            .iter()
            .all(|(name, value)| name == self.off_field && value == &Value::Bool(true))
    }
}

pub(crate) struct CapabilityList(BTreeMap<String, Map<String, Value>>);

fn invalid(code: &'static str, message: String) -> DbError {
    DbError::InvalidInput { code, message }
}

fn requested_scope(name: &str, entry: &Map<String, Value>) -> Result<Map<String, Value>, DbError> {
    let parsed = match (entry.get("scopeJson"), entry.get("scope")) {
        (None | Some(Value::Null), None | Some(Value::Null)) => Some(json!({})),
        (Some(Value::String(raw)), None) => serde_json::from_str(raw).ok(),
        (None, Some(scope)) => Some(scope.clone()),
        _ => None,
    };
    match parsed {
        Some(Value::Object(scope)) => Ok(scope),
        _ => Err(invalid(
            "invalid_capability_scope",
            format!("The scope of capability '{name}' must be a JSON object"),
        )),
    }
}

pub(crate) fn parse_capability_list(input: &Value) -> Result<Option<CapabilityList>, DbError> {
    let Some(raw) = input.get("capabilities").filter(|raw| !raw.is_null()) else {
        return Ok(None);
    };
    let entries = raw.as_array().ok_or_else(|| {
        invalid(
            "invalid_capability",
            "capabilities must be an array".to_string(),
        )
    })?;
    let mut list = BTreeMap::new();
    for entry in entries {
        let fields = entry.as_object().filter(|fields| {
            fields
                .keys()
                .all(|name| matches!(name.as_str(), "capability" | "scopeJson" | "scope"))
        });
        let Some((fields, name)) =
            fields.and_then(|fields| Some((fields, fields.get("capability")?.as_str()?)))
        else {
            return Err(invalid(
                "invalid_capability",
                "Each capability needs a capability name and an optional scope".to_string(),
            ));
        };
        let scope = requested_scope(name, fields)?;
        if Switch::find(name).is_some_and(|switch| !switch.accepts(&scope)) {
            return Err(invalid(
                "invalid_capability_scope",
                format!("The scope of capability '{name}' cannot be changed with this switch"),
            ));
        }
        if list.insert(name.to_string(), scope).is_some() {
            return Err(invalid(
                "invalid_capability",
                format!("Capability '{name}' is listed twice"),
            ));
        }
    }
    if list.contains_key(INTERACT) && !list.contains_key(READ) {
        return Err(invalid(
            "invalid_capability",
            format!("Capability '{INTERACT}' needs '{READ}'"),
        ));
    }
    Ok(Some(CapabilityList(list)))
}

fn stored_capabilities(
    conn: &Connection,
    bot_id: &str,
) -> Result<BTreeMap<String, String>, DbError> {
    let mut stmt =
        conn.prepare("SELECT capability, scope_json FROM bot_capabilities WHERE bot_id = ?1")?;
    let rows = stmt.query_map([bot_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn parse_stored(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap_or(Value::Null)
}

fn check_other_capability(
    name: &str,
    requested: &Map<String, Value>,
    stored: Option<&String>,
) -> Result<(), DbError> {
    let Some(stored) = stored else {
        if KNOWN_CAPABILITIES.contains(&name) {
            return Err(DbError::Conflict {
                code: "bot_capabilities_changed",
                message: format!(
                    "Capability '{name}' is not granted to this bot. Reload the bot and try again."
                ),
            });
        }
        return Err(invalid(
            "invalid_capability",
            format!("Unknown capability '{name}'"),
        ));
    };
    if requested.is_empty() || parse_stored(stored).as_object() == Some(requested) {
        return Ok(());
    }
    Err(DbError::Conflict {
        code: "bot_capabilities_changed",
        message: format!(
            "The scope of capability '{name}' is different from the saved one. Reload the bot and try again."
        ),
    })
}

pub(crate) fn apply_capability_list_on_tx(
    tx: &Connection,
    bot_id: &str,
    list: &CapabilityList,
) -> Result<(), DbError> {
    let stored = stored_capabilities(tx, bot_id)?;
    for (name, requested) in &list.0 {
        if Switch::find(name).is_none() {
            check_other_capability(name, requested, stored.get(name))?;
        }
    }
    for switch in &SWITCHES {
        let name = switch.capability;
        let saved = stored.get(name).map(|raw| parse_stored(raw));
        let was_on = saved.as_ref().is_some_and(|scope| switch.is_on(scope));
        let turn_on = list.0.contains_key(name);
        if was_on == turn_on {
            continue;
        }
        let event = if turn_on {
            let scope = match saved {
                Some(Value::Object(mut scope)) => {
                    scope.insert(switch.off_field.to_string(), Value::Bool(true));
                    Value::Object(scope).to_string()
                }
                _ => switch.granted_scope.to_string(),
            };
            tx.execute(
                "INSERT INTO bot_capabilities (bot_id, capability, scope_json) \
                 VALUES (?1, ?2, ?3) \
                 ON CONFLICT(bot_id, capability) DO UPDATE SET scope_json = excluded.scope_json",
                params![bot_id, name, scope],
            )?;
            "bot.capability.updated"
        } else {
            tx.execute(
                "DELETE FROM bot_capabilities WHERE bot_id = ?1 AND capability = ?2",
                params![bot_id, name],
            )?;
            "bot.capability.deleted"
        };
        append_event_on_conn(
            tx,
            None,
            event,
            &json!({ "botId": bot_id, "capability": name }),
        )?;
    }
    Ok(())
}

pub(crate) fn granted_capabilities_on_conn(
    conn: &Connection,
    bot_id: &str,
) -> Result<Vec<Value>, DbError> {
    Ok(stored_capabilities(conn, bot_id)?
        .into_iter()
        .filter(|(name, raw)| {
            Switch::find(name).is_none_or(|switch| switch.is_on(&parse_stored(raw)))
        })
        .map(|(name, raw)| json!({ "capability": name, "scopeJson": raw }))
        .collect())
}
