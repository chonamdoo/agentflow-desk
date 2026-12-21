use super::{
    DbError, DeskDb, SessionGitRefs, SessionRecord, UsageInitiatorKind,
    create_session_on_conn_with_git_refs, extract_initial_prompt_text, get_session_on_conn,
    new_uuid, normalize_started_by_value, now_iso,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

pub enum CheckedStart {
    Created(Box<SessionRecord>, i64),
    Conflict(Value),
}

#[derive(Clone)]
pub struct Force {
    pub id: String,
    pub actor: String,
    pub reason: String,
    pub start: Value,
}

fn mismatch() -> DbError {
    DbError::Conflict {
        code: "work_key_changed",
        message: "Start again to check the current project and work key.".into(),
    }
}

fn closed() -> DbError {
    DbError::Conflict {
        code: "conflict_already_resolved",
        message: "This conflict has already been resolved.".into(),
    }
}

fn active(tx: &Connection, project: &str, key: &str) -> Result<Vec<Value>, DbError> {
    let mut stmt = tx.prepare(
        "SELECT s.id FROM sessions s
         WHERE s.project_id = ?1 AND s.work_key = ?2 AND s.archived_at IS NULL
         AND ((s.ended_at IS NULL AND s.status IN ('starting','running','queued','waiting'))
         OR EXISTS (SELECT 1 FROM turns t WHERE t.session_id = s.id
             AND t.status IN ('starting','running','queued','waiting') AND t.completed_at IS NULL))
         ORDER BY s.created_at DESC, s.id",
    )?;
    let mut rows = stmt.query(params![project, key])?;
    let mut existing = Vec::new();
    while let Some(row) = rows.next()? {
        let s = get_session_on_conn(tx, &row.get::<_, String>(0)?)?;
        let by = normalize_started_by_value(&s.started_by);
        existing.push(json!({
            "kind":"session", "id":s.id, "sessionId":s.id, "projectId":project,
            "scope":{"projectId":project}, "workKey":key, "startedBy":{"kind":by["kind"]},
            "purpose":s.purpose, "status":s.status, "startedAt":s.created_at, "progress":null
        }));
    }
    Ok(existing)
}

fn read(tx: &Connection, id: &str, actor: &str) -> Result<Value, DbError> {
    let raw: String = tx
        .query_row(
            "SELECT record FROM conflicts WHERE id=?1 AND json_extract(record,'$.actor')=?2",
            params![id, actor],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound {
            code: "conflict_not_found",
            message: "Conflict not found".into(),
        })?;
    Ok(serde_json::from_str::<Value>(&raw)?["conflict"].take())
}

fn record_conflict(
    tx: &Connection,
    project: &str,
    key: &str,
    actor: &str,
    input: &Value,
    existing: Vec<Value>,
) -> Result<Value, DbError> {
    let supported = ["skip", "force"];
    let mut start = input.clone();
    if let Some(fields) = start.as_object_mut() {
        fields.remove("replacesConflict");
    }
    start["projectId"] = json!(project);
    start["workKey"] = json!(key);
    let signature = crate::write::sha256_lower_hex(&serde_json::to_vec(&json!([
        &start,
        existing.iter().map(|s| &s["id"]).collect::<Vec<_>>()
    ]))?);
    let open: Option<String> = tx.query_row(
        "SELECT id FROM conflicts WHERE project_id=?1 AND json_extract(record,'$.actor')=?2
         AND json_extract(record,'$.signature')=?3 AND json_extract(record,'$.conflict.status')='open' LIMIT 1",
        params![project, actor, signature], |r| r.get(0)
    ).optional()?;
    let id = if let Some(id) = open {
        id
    } else {
        let id = new_uuid();
        let now = now_iso();
        let purpose = start["purpose"]
            .as_str()
            .or_else(|| extract_initial_prompt_text(&start))
            .and_then(|s| s.lines().next())
            .unwrap_or("New session");
        let record = json!({
            "actor":actor,"signature":signature,"conflict":{
                "id":id,"projectId":project,"status":"open","createdAt":now,"resolvedAt":null,
                "request":{"purpose":purpose.chars().take(300).collect::<String>(), "workKey":key,"startedBy":{"kind":"user"}},
                "supportedResolutions":supported,"existing":existing,"start":start,"resolution":null,"outcome":null
            }
        });
        tx.execute(
            "INSERT INTO conflicts (id, project_id, record, created_at) VALUES (?1,?2,?3,?4)",
            params![id, project, serde_json::to_string(&record)?, now],
        )?;
        id
    };
    Ok(
        json!({"status":"conflict","conflictId":id,"existing":existing,"supportedResolutions":supported}),
    )
}

fn resolve(
    tx: &Connection,
    actor: &str,
    id: &str,
    decision: Value,
    result: Value,
    start: Option<&Value>,
) -> Result<Value, DbError> {
    let mut conflict = read(tx, id, actor)?;
    if conflict["status"] != "open" {
        if conflict["resolution"] == decision && conflict["outcome"] == result {
            return Ok(conflict);
        }
        return Err(closed());
    }
    if let Some(start) = start {
        conflict["start"] = start.clone();
    }
    conflict["status"] = json!("resolved");
    conflict["resolvedAt"] = json!(now_iso());
    conflict["resolution"] = decision;
    conflict["outcome"] = result;
    tx.execute(
        "UPDATE conflicts SET record=?2 WHERE id=?1",
        params![
            id,
            serde_json::to_string(&json!({"actor":actor,"conflict":conflict}))?
        ],
    )?;
    Ok(conflict)
}

pub(super) fn dismiss_replaced(
    tx: &Connection,
    project: Option<&str>,
    actor: Option<&str>,
    start: &Value,
) -> Result<(), DbError> {
    if let (Some(project), Some(actor), Some(id)) =
        (project, actor, start["replacesConflict"].as_str())
    {
        tx.execute(
            "UPDATE conflicts SET record=json_set(record, '$.conflict.status', 'dismissed', '$.conflict.resolvedAt', ?4)
             WHERE id=?1 AND project_id=?2 AND json_extract(record,'$.actor')=?3
             AND json_extract(record,'$.conflict.status')='open'",
            params![id,project,actor,now_iso()],
        )?;
    }
    Ok(())
}

pub(super) fn finish_force(tx: &Connection, force: &Force, sid: &str) -> Result<(), DbError> {
    let session = get_session_on_conn(tx, sid)?;
    let record = read(tx, &force.id, &force.actor)?;
    if force.reason.trim().is_empty()
        || session.project_id.as_deref() != record["projectId"].as_str()
        || record["request"]["workKey"] != session.work_key
        || force.start["projectId"] != record["projectId"]
        || force.start["workKey"] != record["request"]["workKey"]
        || record["existing"]
            .as_array()
            .is_some_and(|items| items.iter().any(|row| row["id"] == sid))
    {
        return Err(mismatch());
    }
    resolve(
        tx,
        &force.actor,
        &force.id,
        json!({"resolution":"force","reason":force.reason}),
        json!({"status":"started","sessionId":sid}),
        Some(&force.start),
    )?;
    Ok(())
}

impl DeskDb {
    pub fn create_checked_session(
        &self,
        input: &Value,
        initiator: UsageInitiatorKind,
        start: &Value,
        owner: Option<&str>,
        force: Option<&Force>,
        initial_turn: bool,
    ) -> Result<CheckedStart, DbError> {
        let project = input["projectId"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let key = input["workKey"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if force.is_some() && (project.is_none() || key.is_none()) {
            return Err(mismatch());
        }
        if project.is_none() || (key.is_none() && !start["replacesConflict"].is_string()) {
            let (session, seq) = self.create_session(input, initiator)?;
            return Ok(CheckedStart::Created(Box::new(session), seq));
        };
        let branch = self.resolve_public_session_git_branch(input)?;
        let refs = SessionGitRefs {
            branch: branch.as_deref(),
            base_branch: None,
        };
        self.with_write_tx(|tx| {
            if let (Some(project), Some(key)) = (project, key) {
                let existing = active(tx, project, key)?;
                if let Some(force) = force {
                    if owner != Some(force.actor.as_str()) || force.reason.trim().is_empty() {
                        return Err(mismatch());
                    }
                    let conflict = read(tx, &force.id, &force.actor)?;
                    if conflict["status"] != "open" {
                        return Err(closed());
                    }
                    if force.start["projectId"] != project
                        || force.start["workKey"] != key
                        || conflict["projectId"] != project
                        || conflict["request"]["workKey"] != key
                        || existing.iter().any(|s| {
                            !conflict["existing"]
                                .as_array()
                                .is_some_and(|rows| rows.iter().any(|seen| seen["id"] == s["id"]))
                        })
                    {
                        return Err(mismatch());
                    }
                } else if !existing.is_empty() {
                    let actor = owner.ok_or_else(|| DbError::Conflict {
                        code: "work_in_progress",
                        message: "Matching work is already in progress.".into(),
                    })?;
                    dismiss_replaced(tx, Some(project), Some(actor), start)?;
                    return record_conflict(tx, project, key, actor, start, existing)
                        .map(CheckedStart::Conflict);
                }
            }
            let (session, seq) =
                create_session_on_conn_with_git_refs(tx, input, self.data_dir(), &refs, initiator)?;
            if !initial_turn {
                if let Some(force) = force {
                    finish_force(tx, force, &session.id)?;
                } else {
                    dismiss_replaced(tx, project, owner, start)?;
                }
            }
            Ok(CheckedStart::Created(Box::new(session), seq))
        })
    }

    pub fn session_conflict(&self, id: &str, actor: &str) -> Result<Value, DbError> {
        self.with_conn(|conn| read(conn, id, actor))
    }

    pub fn skip_session_conflict(&self, id: &str, actor: &str) -> Result<Value, DbError> {
        self.with_write_tx(|tx| {
            resolve(
                tx,
                actor,
                id,
                json!({"resolution":"skip"}),
                json!({"status":"skipped"}),
                None,
            )
        })
    }

    pub fn list_conflicts(&self, project: Option<&str>) -> Result<Vec<Value>, DbError> {
        self.list_session_conflicts(project, "desktop_owner:local-human", "open")
    }

    pub fn list_session_conflicts(
        &self,
        project: Option<&str>,
        actor: &str,
        status: &str,
    ) -> Result<Vec<Value>, DbError> {
        self.with_conn(|conn| {
            let mut stmt=conn.prepare(
                "SELECT record FROM conflicts WHERE (?1 IS NULL OR project_id=?1)
                AND json_extract(record,'$.actor')=?2 AND json_extract(record,'$.conflict.status')=?3
                ORDER BY created_at DESC,rowid DESC LIMIT 200"
            )?;
            let mut rows=stmt.query(params![project,actor,status])?;
            let mut out=Vec::new();
            while let Some(row)=rows.next()? {
                out.push(serde_json::from_str::<Value>(&row.get::<_,String>(0)?)?["conflict"].take());
            }
            Ok(out)
        })
    }
}
