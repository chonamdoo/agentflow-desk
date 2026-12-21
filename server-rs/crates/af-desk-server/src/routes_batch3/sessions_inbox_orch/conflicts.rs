use crate::features::read_api::registry::Registry;
use af_desk_db::{DbError, DeskDb, write_sessions::conflicts::Force};
use serde_json::{Value, json};

pub(super) fn owner(actor: &str) -> Result<(), DbError> {
    if crate::oncall_repro::is_owner_approval_actor(actor) {
        Ok(())
    } else {
        Err(DbError::Forbidden {
            code: "owner_required",
            message: "Only an owner can review work conflicts.".into(),
        })
    }
}

pub(super) fn public_record(registry: &Registry, record: &mut Value) {
    if let Some(Value::String(project)) = record.get_mut("projectId") {
        registry.public_id(project);
    }
    if let Some(Value::String(project)) = record.pointer_mut("/start/projectId") {
        registry.public_id(project);
    }
    if let Some(existing) = record.get_mut("existing").and_then(Value::as_array_mut) {
        registry.public_rows(existing);
        for work in existing {
            if let Some(Value::String(project)) = work.pointer_mut("/scope/projectId") {
                registry.public_id(project);
            }
        }
    }
}

pub(super) fn reply(db: &DeskDb, mut record: Value) -> Result<Value, DbError> {
    public_record(&Registry::aliases(db)?, &mut record);
    Ok(json!({"result":record["outcome"], "conflict":record}))
}

pub(super) enum Decision {
    Respond(Value),
    Retry(Value, Force),
}

fn execution_options(start: &Value) -> Value {
    let mut options = start.clone();
    if let Some(fields) = options.as_object_mut() {
        for field in [
            "input",
            "text",
            "content",
            "attachments",
            "quoteRefs",
            "excludeMemoryIds",
            "replacesConflict",
        ] {
            fields.remove(field);
        }
    }
    options
}

pub(super) fn decide(db: &DeskDb, id: &str, actor: &str, body: Value) -> Result<Decision, DbError> {
    owner(actor)?;
    let record = db.session_conflict(id, actor)?;
    let reason = match body["resolution"].as_str() {
        Some("skip") => {
            return reply(db, db.skip_session_conflict(id, actor)?).map(Decision::Respond);
        }
        Some("wait" | "join") => {
            return Err(DbError::Conflict {
                code: "unsupported_conflict_resolution",
                message: "Waiting and joining are not supported.".into(),
            });
        }
        Some("force") => body["reason"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        _ => None,
    }
    .ok_or_else(|| DbError::InvalidInput {
        code: "invalid_conflict_resolution",
        message: "Skip or supply a reason to start anyway.".into(),
    })?;
    let mut start = body.get("start").unwrap_or(&record["start"]).clone();
    let changed = || DbError::Conflict {
        code: "work_key_changed",
        message: "Start again to check the current project and work key.".into(),
    };
    let project = start
        .get_mut("projectId")
        .and_then(|v| {
            if let Value::String(s) = v {
                Some(s)
            } else {
                None
            }
        })
        .ok_or_else(changed)?;
    Registry::aliases(db)?.storage_id(project);
    if record["projectId"].as_str() != Some(project.as_str())
        || start
            .get("workKey")
            .is_some_and(|key| key != &record["request"]["workKey"])
    {
        return Err(changed());
    }
    start["workKey"] = record["request"]["workKey"].clone();
    if execution_options(&start) != execution_options(&record["start"])
        || (super::extract_prompt_text(&record["start"]).is_some()
            && super::extract_prompt_text(&start).is_none())
    {
        return Err(DbError::Conflict {
            code: "conflict_start_changed",
            message: "Send the draft again to check changed execution options.".into(),
        });
    }
    if record["status"] != "open" {
        if record["resolution"]["resolution"] == "force"
            && record["resolution"]["reason"] == reason
            && record["start"] == start
        {
            return reply(db, record).map(Decision::Respond);
        }
        return Err(DbError::Conflict {
            code: "conflict_already_resolved",
            message: "This conflict has already been resolved.".into(),
        });
    }
    Ok(Decision::Retry(
        start.clone(),
        Force {
            start,
            id: id.to_owned(),
            actor: actor.to_owned(),
            reason: reason.to_owned(),
        },
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn work_key_conflicts_are_for_owner_connections_only() {
        for actor in ["desktop_owner:local-human", "ssh_attach:session"] {
            assert!(super::owner(actor).is_ok());
        }
        for actor in ["mobile_device:device", "mobile:owner", "session:worker", ""] {
            assert!(super::owner(actor).is_err());
        }
    }
}
