use af_factory_core::{
    ItemEvent, PostMergeRecord, PostMergeWatch, Timestamp, WatchOutcome, WatchResult,
};
use af_protocol::capabilities::{CapabilityId, CapabilityUnavailableReason};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::factory::{
    FactoryInboxNoticeInput, FactoryItemStateRow, apply_item_event_on_conn,
    parse_existing_loop_object, raise_factory_inbox_notice_on_conn,
};
use af_desk_db_core::DbError;
use af_desk_db_core::get_project_on_conn;
use af_desk_db_core::is_estop_on_conn as read_estop_flag_on_conn;
use af_desk_db_core::{append_event_on_conn, now_iso};

const LIMITS_FIELD: &str = "postMergeWatch";
const ITEM_FIELD: &str = "postMerge";
const REGRESSION_PAUSE: &str = "regression";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LimitsWriter {
    pub is_owner: bool,
    pub watch_unavailable: Option<CapabilityUnavailableReason>,
}

impl LimitsWriter {
    #[cfg(any(test, feature = "test-support"))]
    pub const OWNER: Self = Self {
        is_owner: true,
        watch_unavailable: None,
    };
}

#[derive(Debug, Clone)]
pub struct PostMergeFailure {
    pub row: FactoryItemStateRow,
    pub resume_seq: u64,
}

fn parse_watch(raw: &Value) -> Result<PostMergeWatch, DbError> {
    if !raw.is_object() {
        return Err(DbError::InvalidInput {
            code: "invalid_request",
            message: "limits.postMergeWatch must be an object".to_string(),
        });
    }
    serde_json::from_value(raw.clone()).map_err(|err| DbError::InvalidInput {
        code: "invalid_request",
        message: format!("Invalid limits.postMergeWatch: {err}"),
    })
}

fn stored_watch(limits: Option<&Value>) -> PostMergeWatch {
    limits
        .and_then(|limits| limits.get(LIMITS_FIELD))
        .and_then(|raw| parse_watch(raw).ok())
        .unwrap_or_default()
}

pub fn limits_to_store(
    stored: Option<&Value>,
    requested: &Value,
    writer: LimitsWriter,
) -> Result<Option<Value>, DbError> {
    let stored_raw = stored.and_then(|limits| limits.get(LIMITS_FIELD));
    let Some(requested_raw) = requested.get(LIMITS_FIELD) else {
        let Some(kept) = stored_raw else {
            return Ok((!requested.is_null()).then(|| requested.clone()));
        };
        let mut limits = requested.as_object().cloned().unwrap_or_default();
        limits.insert(LIMITS_FIELD.to_string(), kept.clone());
        return Ok(Some(Value::Object(limits)));
    };
    if stored_raw != Some(requested_raw) {
        let requested_watch = parse_watch(requested_raw)?;
        if requested_watch != stored_watch(stored) {
            if !writer.is_owner {
                return Err(DbError::Forbidden {
                    code: "owner_required",
                    message: "Only the Nara owner can change the watch after a merge.".to_string(),
                });
            }
            if let Some(reason) = writer.watch_unavailable.filter(|_| requested_watch.enabled) {
                return Err(DbError::CapabilityUnavailable {
                    capability: CapabilityId::FactoryRegressionWatch,
                    reason,
                    message: "The watch after a merge is turned off.".to_string(),
                });
            }
        }
    }
    Ok(Some(requested.clone()))
}

fn rfc3339(at: Timestamp) -> Option<String> {
    DateTime::<Utc>::from_timestamp(at, 0).map(|at| at.to_rfc3339_opts(SecondsFormat::Secs, true))
}

pub(crate) fn expose_post_merge(item: &mut Value) {
    let Some(fields) = item.as_object_mut() else {
        return;
    };
    let view = fields
        .remove(ITEM_FIELD)
        .and_then(|raw| serde_json::from_value::<PostMergeRecord>(raw).ok())
        .map_or(Value::Null, |record| {
            json!({
                "result": record.outcome.result,
                "source": record.outcome.source(),
                "since": rfc3339(record.since),
                "until": rfc3339(record.until),
                "humanReason": record.human_reason,
                "deploymentRecord": record.outcome.no_deployment_record.then_some("none"),
                "revert": record.revert.map(|revert| json!({
                    "number": revert.number,
                    "url": revert.url,
                    "check": revert.check,
                })),
            })
        });
    fields.insert(ITEM_FIELD.to_string(), view);
}

fn stored_loop(tx: &Connection, project_id: &str) -> Result<Value, DbError> {
    let raw = tx
        .query_row(
            "SELECT loop FROM factory_loops WHERE project_id = ?1",
            [project_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(parse_existing_loop_object(raw))
}

fn resume_seq_of(loop_obj: &Value) -> u64 {
    loop_obj["resumeSeq"].as_u64().unwrap_or(0)
}

fn pause_for_regression_on_conn(
    tx: &Connection,
    project_id: &str,
    kill_switch: bool,
    mut loop_obj: Value,
) -> Result<(), DbError> {
    if loop_obj["pausedReason"] == REGRESSION_PAUSE {
        return Ok(());
    }
    loop_obj["pausedReason"] = json!(REGRESSION_PAUSE);
    let state = if kill_switch { "stopped" } else { "paused" };
    tx.execute(
        "INSERT INTO factory_loops (project_id, state, loop, updated_at) \
         VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT(project_id) DO UPDATE SET \
             state = excluded.state, loop = excluded.loop, updated_at = excluded.updated_at",
        params![
            project_id,
            state,
            serde_json::to_string(&loop_obj)?,
            now_iso()
        ],
    )?;
    append_event_on_conn(
        tx,
        None,
        "factory.loop.updated",
        &json!({ "projectId": project_id, "state": state }),
    )?;
    Ok(())
}

impl crate::DeliveryDb<'_> {
    pub fn apply_item_events(
        &self,
        project_id: &str,
        item_id: &str,
        expected_rev: i64,
        first: &ItemEvent,
        second: &ItemEvent,
        at: &str,
    ) -> Result<FactoryItemStateRow, DbError> {
        self.with_write_tx(|tx| {
            let row = apply_item_event_on_conn(tx, project_id, item_id, expected_rev, first, at)?;
            apply_item_event_on_conn(tx, project_id, item_id, row.rev, second, at)
        })
    }

    pub fn record_post_merge_failure(
        &self,
        expected_rev: i64,
        outcome: &WatchOutcome,
        notice: &FactoryInboxNoticeInput<'_>,
        at: &str,
        get_inbox_item: impl FnOnce(
            &rusqlite::Connection,
            &str,
        ) -> Result<af_desk_db_core::InboxItemRecord, DbError>,
    ) -> Result<Option<PostMergeFailure>, DbError> {
        if outcome.result != WatchResult::Failed {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "A failure record needs a failed outcome".to_string(),
            });
        }
        self.with_write_tx(|tx| {
            let project = get_project_on_conn(tx, notice.project_id)?;
            if !stored_watch(project.factory_limits.as_ref()).enabled {
                return Ok(None);
            }
            let loop_obj = stored_loop(tx, notice.project_id)?;
            let resume_seq = resume_seq_of(&loop_obj);
            let row = apply_item_event_on_conn(
                tx,
                notice.project_id,
                notice.item_id,
                expected_rev,
                &ItemEvent::WatchDecided {
                    outcome: outcome.clone(),
                    resume_seq,
                },
                at,
            )?;
            pause_for_regression_on_conn(tx, notice.project_id, project.kill_switch, loop_obj)?;
            raise_factory_inbox_notice_on_conn(tx, notice, &now_iso(), get_inbox_item)?;
            Ok(Some(PostMergeFailure { row, resume_seq }))
        })
    }

    pub fn record_revert_call(
        &self,
        project_id: &str,
        item_id: &str,
        expected_rev: i64,
        resume_seq: u64,
        at: &str,
    ) -> Result<Option<FactoryItemStateRow>, DbError> {
        self.with_write_tx(|tx| {
            let project = get_project_on_conn(tx, project_id)?;
            let watched = stored_watch(project.factory_limits.as_ref()).enabled;
            if !watched
                || project.kill_switch
                || read_estop_flag_on_conn(tx)?
                || resume_seq_of(&stored_loop(tx, project_id)?) != resume_seq
            {
                return Ok(None);
            }
            let called = ItemEvent::RevertCalled;
            apply_item_event_on_conn(tx, project_id, item_id, expected_rev, &called, at).map(Some)
        })
    }

    pub fn record_post_merge_event(
        &self,
        expected_rev: i64,
        event: &ItemEvent,
        notice: &FactoryInboxNoticeInput<'_>,
        at: &str,
        get_inbox_item: impl FnOnce(
            &rusqlite::Connection,
            &str,
        ) -> Result<af_desk_db_core::InboxItemRecord, DbError>,
    ) -> Result<FactoryItemStateRow, DbError> {
        self.with_write_tx(|tx| {
            let row = apply_item_event_on_conn(
                tx,
                notice.project_id,
                notice.item_id,
                expected_rev,
                event,
                at,
            )?;
            raise_factory_inbox_notice_on_conn(tx, notice, &now_iso(), get_inbox_item)?;
            Ok(row)
        })
    }
}
