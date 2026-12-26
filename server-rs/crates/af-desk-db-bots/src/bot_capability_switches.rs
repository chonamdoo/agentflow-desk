use std::collections::BTreeMap;

use rusqlite::{Connection, params};
use serde_json::{Map, Value, json};

use crate::bot_policy::COMPUTER_APP_CAPABILITY;
use af_desk_db_core::DbError;
use af_desk_db_core::append_event_on_conn;

const READ: &str = "browser.read";
const INTERACT: &str = "browser.interact";
const SEEN_FIELD: &str = "expectedCapabilities";
const KNOWN_CAPABILITIES: &[&str] = &[
    READ,
    INTERACT,
    COMPUTER_APP_CAPABILITY,
    "fs.write",
    "project.read",
    "qa.read",
];

static SWITCHES: [Switch; 2] = [
    Switch {
        capability: READ,
        flag: "enabled",
        first_scope: r#"{"enabled":true}"#,
    },
    Switch {
        capability: INTERACT,
        flag: "allowInteract",
        first_scope: "{}",
    },
];

struct Switch {
    capability: &'static str,
    flag: &'static str,
    first_scope: &'static str,
}

impl Switch {
    fn find(capability: &str) -> Option<&'static Self> {
        SWITCHES
            .iter()
            .find(|switch| switch.capability == capability)
    }

    fn accepts(&self, scope: &Map<String, Value>) -> bool {
        scope
            .iter()
            .all(|(name, value)| name == self.flag && value == &Value::Bool(true))
    }

    fn is_on(&self, stored: &BTreeMap<String, String>) -> bool {
        let blocked = |flag: &str| {
            SWITCHES
                .iter()
                .filter_map(|switch| stored.get(switch.capability))
                .any(|raw| parse_stored(raw).get(flag) == Some(&Value::Bool(false)))
        };
        let reads = stored.contains_key(READ) && !blocked("enabled");
        reads && stored.contains_key(self.capability) && !blocked(self.flag)
    }
}

pub(crate) struct CapabilityList {
    wanted: BTreeMap<String, Map<String, Value>>,
    seen: Option<BTreeMap<String, Value>>,
}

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

fn parse_seen_capabilities(input: &Value) -> Result<Option<BTreeMap<String, Value>>, DbError> {
    let Some(raw) = input.get(SEEN_FIELD).filter(|raw| !raw.is_null()) else {
        return Ok(None);
    };
    let malformed = || {
        invalid(
            "invalid_capability",
            format!("{SEEN_FIELD} must be the capabilities list read from this bot"),
        )
    };
    let mut seen = BTreeMap::new();
    for entry in raw.as_array().ok_or_else(malformed)? {
        let fields = entry
            .as_object()
            .filter(|fields| fields.len() == 2)
            .ok_or_else(malformed)?;
        let text = |name: &str| fields.get(name).and_then(Value::as_str);
        let (Some(name), Some(scope)) = (text("capability"), text("scopeJson")) else {
            return Err(malformed());
        };
        if seen
            .insert(name.to_string(), comparable_scope(scope))
            .is_some()
        {
            return Err(malformed());
        }
    }
    Ok(Some(seen))
}

fn comparable_scope(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.to_string()))
}

pub(crate) fn parse_capability_list(input: &Value) -> Result<Option<CapabilityList>, DbError> {
    let seen = parse_seen_capabilities(input)?;
    let Some(raw) = input.get("capabilities").filter(|raw| !raw.is_null()) else {
        if seen.is_some() {
            return Err(invalid(
                "invalid_capability",
                format!("{SEEN_FIELD} needs capabilities"),
            ));
        }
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
    Ok(Some(CapabilityList { wanted: list, seen }))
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
    if let Some(seen) = &list.seen {
        let current: BTreeMap<String, Value> = shown_capabilities(&stored)
            .map(|(name, raw)| (name.clone(), comparable_scope(raw)))
            .collect();
        if &current != seen {
            return Err(DbError::Conflict {
                code: "bot_capabilities_changed",
                message:
                    "The capabilities of this bot changed after they were read. Reload the bot and try again."
                        .to_string(),
            });
        }
    }
    for (name, requested) in &list.wanted {
        if Switch::find(name).is_none() {
            check_other_capability(name, requested, stored.get(name))?;
        }
    }
    let wanted = |switch: &Switch| list.wanted.contains_key(switch.capability);
    if SWITCHES
        .iter()
        .all(|switch| switch.is_on(&stored) == wanted(switch))
    {
        return Ok(());
    }
    for switch in &SWITCHES {
        let name = switch.capability;
        let saved = stored.get(name);
        let event = if wanted(switch) {
            let scope = scope_to_turn_on(switch, saved, wanted);
            if saved == Some(&scope) {
                continue;
            }
            tx.execute(
                "INSERT INTO bot_capabilities (bot_id, capability, scope_json) \
                 VALUES (?1, ?2, ?3) \
                 ON CONFLICT(bot_id, capability) DO UPDATE SET scope_json = excluded.scope_json",
                params![bot_id, name, scope],
            )?;
            "bot.capability.updated"
        } else if saved.is_some() {
            tx.execute(
                "DELETE FROM bot_capabilities WHERE bot_id = ?1 AND capability = ?2",
                params![bot_id, name],
            )?;
            "bot.capability.deleted"
        } else {
            continue;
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

fn scope_to_turn_on(
    switch: &Switch,
    saved: Option<&String>,
    wanted: impl Fn(&Switch) -> bool,
) -> String {
    let Some(raw) = saved else {
        return switch.first_scope.to_string();
    };
    let Value::Object(mut scope) = parse_stored(raw) else {
        return switch.first_scope.to_string();
    };
    let mut changed = false;
    for flag in SWITCHES
        .iter()
        .filter(|other| wanted(other))
        .map(|s| s.flag)
    {
        if let Some(value) = scope
            .get_mut(flag)
            .filter(|value| **value == Value::Bool(false))
        {
            *value = Value::Bool(true);
            changed = true;
        }
    }
    if changed {
        Value::Object(scope).to_string()
    } else {
        raw.clone()
    }
}

fn shown_capabilities(
    stored: &BTreeMap<String, String>,
) -> impl Iterator<Item = (&String, &String)> {
    stored
        .iter()
        .filter(move |(name, _)| Switch::find(name).is_none_or(|switch| switch.is_on(stored)))
}

pub(crate) fn granted_capabilities_on_conn(
    conn: &Connection,
    bot_id: &str,
) -> Result<Vec<Value>, DbError> {
    let stored = stored_capabilities(conn, bot_id)?;
    Ok(shown_capabilities(&stored)
        .map(|(name, raw)| json!({ "capability": name, "scopeJson": raw }))
        .collect())
}
