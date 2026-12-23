use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::rooms::{load_room_meta, set_room_meta_tx};
use crate::{DbError, DeskDb};

pub const MATERIAL_REF_KEY: &str = "materialRef";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaterialRef {
    pub id: String,
    pub project_id: String,
    pub sha256: String,
    pub kind: String,
}

impl MaterialRef {
    pub fn from_payload(payload: &Value) -> Result<Option<Self>, DbError> {
        match payload.get(MATERIAL_REF_KEY) {
            None | Some(Value::Null) => Ok(None),
            Some(raw) => {
                serde_json::from_value(raw.clone())
                    .map(Some)
                    .map_err(|_| DbError::InvalidInput {
                        code: "invalid_material_ref",
                        message: "materialRef requires id, projectId, sha256 and kind.".to_string(),
                    })
            }
        }
    }
}

fn room_material_key(owner_id: &str) -> String {
    format!("material:{owner_id}")
}

pub(crate) fn save_room_material_tx(
    tx: &Connection,
    room_id: &str,
    owner_id: &str,
    material: &MaterialRef,
) -> Result<(), DbError> {
    set_room_meta_tx(
        tx,
        room_id,
        &room_material_key(owner_id),
        Some(&serde_json::to_string(material)?),
    )
}

pub(crate) fn delete_room_material_tx(
    tx: &Connection,
    room_id: &str,
    owner_id: &str,
) -> Result<(), DbError> {
    set_room_meta_tx(tx, room_id, &room_material_key(owner_id), None)
}

pub(crate) fn move_room_material_tx(
    tx: &Connection,
    room_id: &str,
    from_owner: &str,
    to_owner: &str,
) -> Result<(), DbError> {
    if let Some(raw) = load_room_meta(tx, room_id, &room_material_key(from_owner))? {
        set_room_meta_tx(tx, room_id, &room_material_key(to_owner), Some(&raw))?;
        delete_room_material_tx(tx, room_id, from_owner)?;
    }
    Ok(())
}

fn material_from_item(raw: Option<String>) -> Result<Option<MaterialRef>, DbError> {
    raw.map(|data| MaterialRef::from_payload(&serde_json::from_str(&data)?))
        .transpose()
        .map(Option::flatten)
}

impl DeskDb {
    pub fn turn_material_ref(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<Option<MaterialRef>, DbError> {
        self.with_conn(|conn| {
            let own: Option<String> = conn
                .query_row(
                    "SELECT data FROM items \
                     WHERE session_id = ?1 AND turn_id = ?2 AND kind = 'user_message' \
                     ORDER BY position ASC LIMIT 1",
                    params![session_id, turn_id],
                    |r| r.get(0),
                )
                .optional()?;
            if own.is_some() {
                return material_from_item(own);
            }
            let replayed: Option<String> = conn
                .query_row(
                    "SELECT i.data FROM items i \
                     JOIN turns t ON t.session_id = i.session_id AND t.id = ?2 \
                     WHERE i.session_id = ?1 AND i.kind = 'user_message' \
                       AND t.kind = 'resume_recovery' AND i.created_at <= t.started_at \
                       AND TRIM(COALESCE(json_extract(i.data, '$.input.text'), '')) <> '' \
                     ORDER BY i.position DESC LIMIT 1",
                    params![session_id, turn_id],
                    |r| r.get(0),
                )
                .optional()?;
            material_from_item(replayed)
        })
    }

    pub fn untouched_turn_material_ref(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<Option<MaterialRef>, DbError> {
        let answered: bool = self.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM items \
                 WHERE session_id = ?1 AND turn_id = ?2 \
                   AND kind NOT IN ('user_message', 'error'))",
                params![session_id, turn_id],
                |r| r.get(0),
            )?)
        })?;
        if answered {
            return Ok(None);
        }
        self.turn_material_ref(session_id, turn_id)
    }

    pub fn room_message_material_ref(
        &self,
        room_id: &str,
        message_id: &str,
    ) -> Result<Option<MaterialRef>, DbError> {
        self.with_conn(|conn| {
            load_room_meta(conn, room_id, &room_material_key(message_id))?
                .map(|raw| serde_json::from_str(&raw).map_err(DbError::from))
                .transpose()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::migrations_dir;
    use crate::write_sessions::TurnOrigin;
    use crate::write_usage::UsageInitiatorKind;
    use serde_json::json;

    fn session(db: &DeskDb) -> String {
        let (session, _) = db
            .create_session(
                &json!({ "role": "worker", "provider": "claude", "cwd": "/tmp/material-ref" }),
                UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        session.id
    }

    fn send(db: &DeskDb, session_id: &str, body: &Value) -> String {
        let sent = db
            .append_session_turn_message(session_id, "messages", body, TurnOrigin::Owner)
            .expect("append message");
        sent["turnId"].as_str().expect("turnId").to_string()
    }

    fn finish_turns(db: &DeskDb, session_id: &str) {
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE turns SET status = 'failed' WHERE session_id = ?1",
                [session_id],
            )?;
            Ok(())
        })
        .expect("finish turns");
    }

    #[test]
    fn a_turn_and_its_recovery_keep_the_material_until_an_answer_exists() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let sid = session(&db);
        let raw = json!({ "id": "m-1", "projectId": "p-1", "sha256": "ab", "kind": "document" });
        let turn = send(
            &db,
            &sid,
            &json!({ "text": "요약해줘", "materialRef": raw }),
        );
        let expected = MaterialRef::from_payload(&json!({ "materialRef": raw })).expect("parse");
        assert!(expected.is_some());
        assert_eq!(db.turn_material_ref(&sid, &turn).expect("own"), expected);
        assert_eq!(
            db.untouched_turn_material_ref(&sid, &turn).expect("retry"),
            expected
        );

        finish_turns(&db, &sid);
        let recovery = db.resume_session_recovery(&sid).expect("recovery");
        let recovery = recovery["turnId"].as_str().expect("turnId");
        assert_eq!(
            db.turn_material_ref(&sid, recovery).expect("recovered"),
            expected
        );

        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                 VALUES (?1, 'answer', ?1, ?2, 999, 'assistant_message', 'completed', '{}', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                params![sid, turn],
            )?;
            Ok(())
        })
        .expect("insert answer");
        assert_eq!(
            db.untouched_turn_material_ref(&sid, &turn)
                .expect("answered"),
            None
        );

        finish_turns(&db, &sid);
        let plain = send(&db, &sid, &json!({ "text": "자료 없이" }));
        assert_eq!(db.turn_material_ref(&sid, &plain).expect("plain"), None);
    }

    #[test]
    fn an_incomplete_material_is_refused_before_it_is_stored() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let sid = session(&db);
        let err = db
            .append_session_turn_message(
                &sid,
                "messages",
                &json!({ "text": "요약해줘", "materialRef": { "id": "m-1" } }),
                TurnOrigin::Owner,
            )
            .expect_err("incomplete material");
        assert!(matches!(
            err,
            DbError::InvalidInput {
                code: "invalid_material_ref",
                ..
            }
        ));
        assert_eq!(
            MaterialRef::from_payload(&json!({ "materialRef": null })).expect("null"),
            None
        );
    }

    #[test]
    fn queued_room_material_moves_to_its_message_or_disappears() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let material = MaterialRef {
            id: "m-1".to_string(),
            project_id: "p-1".to_string(),
            sha256: "ab".to_string(),
            kind: "document".to_string(),
        };
        db.with_conn(|conn| {
            save_room_material_tx(conn, "room", "queue-1", &material)?;
            move_room_material_tx(conn, "room", "queue-1", "message-1")?;
            save_room_material_tx(conn, "room", "queue-2", &material)?;
            delete_room_material_tx(conn, "room", "queue-2")
        })
        .expect("room material");
        let stored = |owner: &str| db.room_message_material_ref("room", owner).expect("load");
        assert_eq!(stored("message-1"), Some(material.clone()));
        assert_eq!(stored("queue-1"), None);
        assert_eq!(stored("queue-2"), None);
    }
}
