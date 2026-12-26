use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::room_summary::load_queue_launch_record;
use crate::rooms::{load_room_meta, set_room_meta_tx};
use crate::write::{set_policy_flag_on_tx, with_write_tx};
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

#[derive(Debug, Clone, PartialEq, Eq)]
enum MaterialOwner {
    Request,
    Turn { session_id: String, turn_id: String },
    RoomMessage { room_id: String, message_id: String },
}

#[derive(Debug, Clone)]
pub struct MaterialDelivery {
    pub material: MaterialRef,
    owner: MaterialOwner,
    started: Arc<AtomicBool>,
}

impl MaterialDelivery {
    pub fn for_request(material: MaterialRef) -> Self {
        Self::stored(material, MaterialOwner::Request, false)
    }

    fn stored(material: MaterialRef, owner: MaterialOwner, started: bool) -> Self {
        Self {
            material,
            owner,
            started: Arc::new(AtomicBool::new(started)),
        }
    }

    pub fn started(&self) -> bool {
        self.started.load(Ordering::SeqCst)
    }
}

#[derive(Serialize, Deserialize)]
struct RoomMaterial {
    #[serde(flatten)]
    material: MaterialRef,
    #[serde(default)]
    started: bool,
}

fn started_turn_key(session_id: &str) -> String {
    format!("session_material_started:{session_id}")
}

fn recovery_source_key(session_id: &str, turn_id: &str) -> String {
    format!("recovery_source_turn:{session_id}:{turn_id}")
}

pub(crate) fn save_recovery_source_tx(
    tx: &Connection,
    session_id: &str,
    turn_id: &str,
    source_turn_id: Option<&str>,
) -> Result<(), DbError> {
    let key = recovery_source_key(session_id, turn_id);
    let now_ms = chrono::Utc::now().timestamp_millis();
    set_policy_flag_on_tx(tx, &key, source_turn_id.unwrap_or(""), now_ms)
}

fn load_recovery_source(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<Option<String>, DbError> {
    Ok(conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
            params![recovery_source_key(session_id, turn_id)],
            |r| r.get(0),
        )
        .optional()?)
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
    write_room_material_tx(
        tx,
        room_id,
        owner_id,
        &RoomMaterial {
            material: material.clone(),
            started: false,
        },
    )
}

fn write_room_material_tx(
    tx: &Connection,
    room_id: &str,
    owner_id: &str,
    stored: &RoomMaterial,
) -> Result<(), DbError> {
    set_room_meta_tx(
        tx,
        room_id,
        &room_material_key(owner_id),
        Some(&serde_json::to_string(stored)?),
    )
}

fn load_room_material(
    conn: &Connection,
    room_id: &str,
    owner_id: &str,
) -> Result<Option<RoomMaterial>, DbError> {
    load_room_meta(conn, room_id, &room_material_key(owner_id))?
        .map(|raw| serde_json::from_str(&raw).map_err(DbError::from))
        .transpose()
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

pub(crate) fn room_request_owner(
    conn: &Connection,
    room_id: &str,
    queue_or_message_id: &str,
) -> Result<String, DbError> {
    Ok(
        load_queue_launch_record(conn, room_id, queue_or_message_id)?
            .and_then(|launch| launch.message_id)
            .unwrap_or_else(|| queue_or_message_id.to_string()),
    )
}

fn request_message(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<Option<(String, String)>, DbError> {
    let read = |sql: &str, target_turn_id: &str| {
        conn.query_row(sql, params![session_id, target_turn_id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()
    };
    let own_sql = "SELECT turn_id, data FROM items \
         WHERE session_id = ?1 AND turn_id = ?2 AND kind = 'user_message' \
         ORDER BY position ASC LIMIT 1";
    let own = read(own_sql, turn_id)?;
    if own.is_some() {
        return Ok(own);
    }
    if let Some(source_turn) = load_recovery_source(conn, session_id, turn_id)? {
        if source_turn.is_empty() {
            return Ok(None);
        }
        return Ok(read(own_sql, &source_turn)?);
    }
    Ok(read(
        "SELECT COALESCE(i.turn_id, ''), i.data FROM items i \
         JOIN turns t ON t.session_id = i.session_id AND t.id = ?2 \
         WHERE i.session_id = ?1 AND i.kind = 'user_message' \
           AND t.kind = 'resume_recovery' AND i.created_at <= t.started_at \
           AND (TRIM(COALESCE(json_extract(i.data, '$.input.text'), \
                              json_extract(i.data, '$.text'), \
                              json_extract(i.data, '$.content'), '')) <> '' \
             OR json_array_length(i.data, '$.input.attachments') > 0 \
             OR json_array_length(i.data, '$.attachments') > 0) \
         ORDER BY i.position DESC LIMIT 1",
        turn_id,
    )?)
}

impl DeskDb {
    pub fn turn_material(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<Option<MaterialDelivery>, DbError> {
        self.with_conn(|conn| {
            let Some((owner_turn, data)) = request_message(conn, session_id, turn_id)? else {
                return Ok(None);
            };
            let Some(material) = MaterialRef::from_payload(&serde_json::from_str(&data)?)? else {
                return Ok(None);
            };
            let started: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM desk_flags WHERE key = ?1 AND value = ?2)",
                params![started_turn_key(session_id), owner_turn],
                |r| r.get(0),
            )?;
            let owner = MaterialOwner::Turn {
                session_id: session_id.to_string(),
                turn_id: owner_turn,
            };
            Ok(Some(MaterialDelivery::stored(material, owner, started)))
        })
    }

    pub fn room_message_material(
        &self,
        room_id: &str,
        message_id: &str,
    ) -> Result<Option<MaterialDelivery>, DbError> {
        self.with_conn(|conn| {
            let message_id = room_request_owner(conn, room_id, message_id)?;
            Ok(
                load_room_material(conn, room_id, &message_id)?.map(|stored| {
                    let owner = MaterialOwner::RoomMessage {
                        room_id: room_id.to_string(),
                        message_id: message_id.to_string(),
                    };
                    MaterialDelivery::stored(stored.material, owner, stored.started)
                }),
            )
        })
    }

    pub fn set_material_started(
        &self,
        delivery: &MaterialDelivery,
        started: bool,
    ) -> Result<(), DbError> {
        if delivery.started() == started {
            return Ok(());
        }
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| match &delivery.owner {
                MaterialOwner::Request => Ok(()),
                MaterialOwner::Turn {
                    session_id,
                    turn_id,
                } => {
                    let key = started_turn_key(session_id);
                    if started {
                        let now_ms = chrono::Utc::now().timestamp_millis();
                        return set_policy_flag_on_tx(tx, &key, turn_id, now_ms);
                    }
                    tx.execute(
                        "DELETE FROM desk_flags WHERE key = ?1 AND value = ?2",
                        params![key, turn_id],
                    )?;
                    Ok(())
                }
                MaterialOwner::RoomMessage {
                    room_id,
                    message_id,
                } => {
                    let message_id = room_request_owner(tx, room_id, message_id)?;
                    match load_room_material(tx, room_id, &message_id)? {
                        Some(stored) => write_room_material_tx(
                            tx,
                            room_id,
                            &message_id,
                            &RoomMaterial { started, ..stored },
                        ),
                        None => Ok(()),
                    }
                }
            })
        })?;
        delivery.started.store(started, Ordering::SeqCst);
        Ok(())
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

    fn recover(db: &DeskDb, session_id: &str) -> String {
        finish_turns(db, session_id);
        let recovery = db.resume_session_recovery(session_id).expect("recovery");
        recovery["turnId"].as_str().expect("turnId").to_string()
    }

    #[test]
    fn a_turn_and_its_recoveries_share_the_material_and_its_start() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let sid = session(&db);
        let raw = json!({ "id": "m-1", "projectId": "p-1", "sha256": "ab", "kind": "document" });
        let turn = send(
            &db,
            &sid,
            &json!({ "text": "요약해줘", "materialRef": raw }),
        );
        let expected = MaterialRef::from_payload(&json!({ "materialRef": raw }))
            .expect("parse")
            .expect("material");
        let load = |turn: &str| {
            let delivery = db.turn_material(&sid, turn).expect("load").expect("stored");
            assert_eq!(delivery.material, expected);
            delivery
        };
        let first = load(&turn);
        assert!(!first.started());

        let recovery = recover(&db, &sid);
        assert!(!load(&recovery).started());
        db.set_material_started(&load(&recovery), true)
            .expect("start");
        assert!(load(&turn).started());
        let again = recover(&db, &sid);
        assert!(load(&again).started());

        db.set_material_started(&load(&again), false)
            .expect("withdraw");
        assert!(!load(&turn).started());

        finish_turns(&db, &sid);
        let plain = send(&db, &sid, &json!({ "text": "자료 없이" }));
        assert!(db.turn_material(&sid, &plain).expect("plain").is_none());
        let newest = recover(&db, &sid);
        assert!(db.turn_material(&sid, &newest).expect("newest").is_none());
    }

    #[test]
    fn a_recovery_uses_the_message_that_only_had_attachments() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let sid = session(&db);
        let material =
            |id: &str| json!({ "id": id, "projectId": "p-1", "sha256": "ab", "kind": "image" });
        send(
            &db,
            &sid,
            &json!({ "text": "먼저", "materialRef": material("m-old") }),
        );
        finish_turns(&db, &sid);
        send(
            &db,
            &sid,
            &json!({
                "text": "",
                "attachments": [{ "name": "a.png", "path": "/tmp/a.png" }],
                "materialRef": material("m-new")
            }),
        );
        let recovery = recover(&db, &sid);
        let found = db.turn_material(&sid, &recovery).expect("load");
        assert_eq!(found.expect("stored").material.id, "m-new");
    }

    #[test]
    fn a_recovery_never_picks_the_material_of_a_deleted_message() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let sid = session(&db);
        let material =
            |id: &str| json!({ "id": id, "projectId": "p-1", "sha256": "ab", "kind": "document" });
        let running = send(
            &db,
            &sid,
            &json!({ "text": "먼저", "materialRef": material("m-kept") }),
        );
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE turns SET status = 'running' WHERE id = ?1",
                [&running],
            )?;
            Ok(())
        })
        .expect("start turn");
        let queued = send(
            &db,
            &sid,
            &json!({ "text": "지울 요청", "materialRef": material("m-deleted") }),
        );
        db.change_queued_owner_turn(&sid, &queued, None)
            .expect("delete queued");
        assert!(db.turn_material(&sid, &queued).expect("deleted").is_none());
        let recovery = recover(&db, &sid);
        let found = db.turn_material(&sid, &recovery).expect("load");
        assert_eq!(found.expect("stored").material.id, "m-kept");
    }

    #[test]
    fn a_started_room_request_is_found_by_its_queue_id() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        crate::test_support::seed_room_bots(&db, &["bot-a"]);
        db.create_or_upsert_p4_room(&json!({
            "roomId": "room", "name": "Room", "mode": "standup", "memberBotIds": ["bot-a"]
        }))
        .expect("room");
        let queued = db
            .enqueue_p4_room_queue(
                "room",
                &json!({ "content": "요약해줘", "replyTarget": { "mode": "bot", "botId": "bot-a" } }),
            )
            .expect("enqueue");
        let queue_id = queued["queueItem"]["queueId"].as_str().expect("queue id");
        let material = MaterialRef {
            id: "m-1".to_string(),
            project_id: "p-1".to_string(),
            sha256: "ab".to_string(),
            kind: "document".to_string(),
        };
        db.with_conn(|conn| {
            save_room_material_tx(conn, "room", queue_id, &material)?;
            set_room_meta_tx(
                conn,
                "room",
                &format!("attachments:{queue_id}"),
                Some("[\"file-1\"]"),
            )
        })
        .expect("queued files");
        let (_, claim) = db
            .pop_next_p4_room_queued_item_and_open_turn("room")
            .expect("pop")
            .expect("claim");
        db.with_room_bot_launch(
            "room",
            claim["room"]["activeChainId"].as_str(),
            "bot-a",
            |_| true,
            |_| Ok(()),
        )
        .expect("launch")
        .expect("launched");
        let load = || {
            db.room_message_material("room", queue_id)
                .expect("load")
                .expect("material")
        };
        let delivery = load();
        assert_eq!(delivery.material, material);
        db.set_material_started(&delivery, true).expect("start");
        assert!(load().started());
        assert_eq!(
            db.room_message_attachment_ids("room", queue_id)
                .expect("files"),
            ["file-1"]
        );
    }

    #[test]
    fn a_reused_message_id_with_other_material_is_a_conflict() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let material = |sha: &str| json!({ "id": "m-1", "projectId": "p-1", "sha256": sha, "kind": "document" });
        for (stored, incoming, same) in [
            (json!(null), material("ab"), false),
            (material("ab"), json!(null), false),
            (material("ab"), material("cd"), false),
            (material("ab"), material("ab"), true),
        ] {
            let sid = session(&db);
            let body = |reference: &Value| json!({ "text": "요약해줘", "clientMessageId": "c-1", "materialRef": reference });
            let turn = send(&db, &sid, &body(&stored));
            let again = db.append_session_turn_message(
                &sid,
                "messages",
                &body(&incoming),
                TurnOrigin::Owner,
            );
            match again {
                Ok(reply) => assert!(same && reply["turnId"] == turn, "{stored} {incoming}"),
                Err(err) => assert!(
                    !same && matches!(err, DbError::Conflict { .. }),
                    "{stored} {incoming}: {err}"
                ),
            }
        }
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
        let stored = |owner: &str| db.room_message_material("room", owner).expect("load");
        let moved = stored("message-1").expect("moved");
        assert_eq!(moved.material, material);
        assert!(!moved.started());
        db.set_material_started(&moved, true).expect("start");
        assert!(stored("message-1").expect("started").started());
        assert!(stored("queue-1").is_none());
        assert!(stored("queue-2").is_none());
    }
}
