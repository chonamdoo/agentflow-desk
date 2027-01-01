use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::completion_checks::{CurrentCode, refresh_behavior_on_conn, track_current_code_on_conn};
use crate::migrate::{DbError, DeskDb};
use crate::models::serialize_session_record_value;
use crate::read::get_session_on_conn;
use crate::validation::truncate_utf8_chars;
use crate::write::{append_event_on_conn, new_uuid, now_iso};
use crate::write_sessions::{
    RegisterArtifactParams, ensure_session_mutable, is_session_archived_state,
    register_artifact_on_conn,
};

pub const MAX_HUMAN_CHECK_NOTE_CHARS: usize = 400;
pub const MAX_HUMAN_CHECK_REQUEST_ID_CHARS: usize = 128;
pub const HUMAN_CHECK_DISPATCH_GRACE_MS: i64 = 10_000;

const LIST_CMID_PREFIX: &str = "human-check:list:";
const ASK_FIX_CMID_PREFIX: &str = "human-check:ask_fix:";
const SWEEP_MISSING_REASON: &str = "요청을 보내지 못해 확인 목록을 만들지 못했어요.";
const SWEEP_ENDED_REASON: &str = "답변을 받지 못해 확인 목록을 만들지 못했어요.";
const ERR_ITEMS: &str = "invalid_human_check_items";
const ERR_RESULT: &str = "invalid_human_check_result";
const ERR_REASON: &str = "invalid_human_check_reason";
const ERR_CONFLICT: &str = "human_check_request_conflict";
const ERR_NOT_WAITING: &str = "human_check_request_not_waiting";
const REQUEST_COLS: &str = "seq, id, session_id, kind, request_id, check_id, result_seq, list_id, status, reason, created_at, updated_at, completed_at";
const ITEM_COLS: &str = "seq, id, session_id, list_id, list_seq, request_row_id, position, question, how, device, created_at";
const RESULT_COLS: &str = "r.seq, r.id, r.session_id, r.check_id, r.result, r.note, r.attachment_ids_json, r.commit_sha, r.code_state, r.approved_by, r.approved_by_kind, r.created_at";

macro_rules! str_enum {
    ($name:ident { $($variant:ident => $lit:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),+ }
        impl $name {
            pub const fn as_str(self) -> &'static str { match self { $(Self::$variant => $lit),+ } }
            pub fn parse(raw: &str) -> Option<Self> { match raw { $($lit => Some(Self::$variant),)+ _ => None } }
        }
    };
}

str_enum!(HumanCheckRequestKind { List => "list", AskFix => "ask_fix" });
str_enum!(HumanCheckRequestStatus { Waiting => "waiting", Ready => "ready", Failed => "failed" });
str_enum!(HumanCheckVerdict { Matches => "matches", Differs => "differs", Skipped => "skipped" });
str_enum!(HumanCheckApprovedByKind { DesktopOwner => "desktop_owner", MobileStandard => "mobile_standard", SshAttach => "ssh_attach" });

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewHumanCheckItem {
    pub question: String,
    pub how: Option<String>,
    pub device: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HumanCheckRequestRecord {
    pub seq: i64,
    pub id: String,
    pub session_id: String,
    pub kind: HumanCheckRequestKind,
    pub request_id: String,
    pub check_id: Option<String>,
    pub result_seq: Option<i64>,
    pub list_id: Option<String>,
    pub status: HumanCheckRequestStatus,
    pub reason: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub completed_at: Option<String>,
}

impl HumanCheckRequestRecord {
    pub fn client_message_id(&self) -> String {
        let prefix = match self.kind {
            HumanCheckRequestKind::List => LIST_CMID_PREFIX,
            HumanCheckRequestKind::AskFix => ASK_FIX_CMID_PREFIX,
        };
        format!("{prefix}{}", self.id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HumanCheckItemRecord {
    pub seq: i64,
    pub id: String,
    pub session_id: String,
    pub list_id: String,
    pub list_seq: i64,
    pub request_row_id: String,
    pub position: i64,
    pub question: String,
    pub how: Option<String>,
    pub device: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HumanCheckResultRecord {
    pub seq: i64,
    pub id: String,
    pub session_id: String,
    pub check_id: String,
    pub result: HumanCheckVerdict,
    pub note: Option<String>,
    pub attachment_ids: Vec<String>,
    pub commit_sha: Option<String>,
    pub code_state: Option<String>,
    pub approved_by: String,
    pub approved_by_kind: HumanCheckApprovedByKind,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HumanCheckItemView {
    pub item: HumanCheckItemRecord,
    pub result: Option<HumanCheckResultRecord>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HumanCheckCounts {
    pub total: usize,
    pub remaining: usize,
    pub matches: usize,
    pub differs: usize,
    pub skipped: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HumanCheckListView {
    pub list_id: String,
    pub list_seq: i64,
    pub request_row_id: String,
    pub created_at: String,
    pub counts: HumanCheckCounts,
    pub items: Vec<HumanCheckItemView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HumanCheckStateRecord {
    pub last_request: Option<HumanCheckRequestRecord>,
    pub lists: Vec<HumanCheckListView>,
}

#[derive(Debug, Clone)]
pub struct AppendHumanCheckResultInput<'a> {
    pub session_id: &'a str,
    pub check_id: &'a str,
    pub result: HumanCheckVerdict,
    pub note: Option<&'a str>,
    pub attachment_ids: &'a [String],
    pub commit_sha: Option<&'a str>,
    pub code_state: Option<&'a str>,
    pub current_code_state: Option<&'a str>,
    pub approved_by: &'a str,
    pub approved_by_kind: HumanCheckApprovedByKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppendHumanCheckResultOutcome {
    pub result: HumanCheckResultRecord,
    pub event_seq: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HumanCheckRequestUpdate {
    pub request: HumanCheckRequestRecord,
    pub changed: bool,
    pub event_seq: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReserveHumanCheckListOutcome {
    Reserved(HumanCheckRequestRecord),
    Existing(HumanCheckRequestRecord),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HumanCheckTurnFinalize {
    Ready {
        request_row_id: String,
        items: Vec<NewHumanCheckItem>,
        mismatch_reason: String,
    },
    Fail {
        request_row_id: String,
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreHumanCheckListOutcome {
    Stored {
        request: HumanCheckRequestRecord,
        list: Box<HumanCheckListView>,
        event_seq: i64,
    },
    AlreadyReady {
        request: HumanCheckRequestRecord,
        list: Box<HumanCheckListView>,
    },
    AlreadyFailed {
        request: HumanCheckRequestRecord,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReserveHumanCheckAskFixOutcome {
    Reserved {
        request: HumanCheckRequestRecord,
        check: Box<HumanCheckItemRecord>,
        result: Box<HumanCheckResultRecord>,
    },
    Existing(HumanCheckRequestRecord),
}

fn compute_counts(items: &[HumanCheckItemView]) -> HumanCheckCounts {
    let mut c = HumanCheckCounts {
        total: items.len(),
        ..HumanCheckCounts::default()
    };
    for v in items {
        match v.result.as_ref().map(|r| r.result) {
            None => c.remaining += 1,
            Some(HumanCheckVerdict::Matches) => c.matches += 1,
            Some(HumanCheckVerdict::Differs) => c.differs += 1,
            Some(HumanCheckVerdict::Skipped) => c.skipped += 1,
        }
    }
    c
}

fn sql_invalid(col: usize, label: &'static str, detail: String) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        col,
        Type::Text,
        Box::new(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("invalid {label}: {detail}"),
        )),
    )
}

fn parse_col<T>(
    row: &Row<'_>,
    col: usize,
    label: &'static str,
    parse: fn(&str) -> Option<T>,
) -> rusqlite::Result<T> {
    let raw: String = row.get(col)?;
    parse(&raw).ok_or_else(|| sql_invalid(col, label, raw))
}

fn invalid(code: &'static str, msg: &str) -> DbError {
    DbError::InvalidInput {
        code,
        message: msg.to_string(),
    }
}

fn conflict(code: &'static str, msg: &str) -> DbError {
    DbError::Conflict {
        code,
        message: msg.to_string(),
    }
}

fn not_found(code: &'static str, msg: &str) -> DbError {
    DbError::NotFound {
        code,
        message: msg.to_string(),
    }
}

fn row_to_request(row: &Row<'_>) -> rusqlite::Result<HumanCheckRequestRecord> {
    Ok(HumanCheckRequestRecord {
        seq: row.get(0)?,
        id: row.get(1)?,
        session_id: row.get(2)?,
        kind: parse_col(row, 3, "request kind", HumanCheckRequestKind::parse)?,
        request_id: row.get(4)?,
        check_id: row.get(5)?,
        result_seq: row.get(6)?,
        list_id: row.get(7)?,
        status: parse_col(row, 8, "request status", HumanCheckRequestStatus::parse)?,
        reason: row.get(9)?,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
        completed_at: row.get(12)?,
    })
}

fn row_to_item(row: &Row<'_>) -> rusqlite::Result<HumanCheckItemRecord> {
    Ok(HumanCheckItemRecord {
        seq: row.get(0)?,
        id: row.get(1)?,
        session_id: row.get(2)?,
        list_id: row.get(3)?,
        list_seq: row.get(4)?,
        request_row_id: row.get(5)?,
        position: row.get(6)?,
        question: row.get(7)?,
        how: row.get(8)?,
        device: row.get(9)?,
        created_at: row.get(10)?,
    })
}

fn row_to_result(row: &Row<'_>) -> rusqlite::Result<HumanCheckResultRecord> {
    let att_raw: String = row.get(6)?;
    let attachment_ids = serde_json::from_str::<Vec<String>>(&att_raw)
        .map_err(|err| sql_invalid(6, "attachment_ids_json", err.to_string()))?;
    Ok(HumanCheckResultRecord {
        seq: row.get(0)?,
        id: row.get(1)?,
        session_id: row.get(2)?,
        check_id: row.get(3)?,
        result: parse_col(row, 4, "verdict", HumanCheckVerdict::parse)?,
        note: row.get(5)?,
        attachment_ids,
        commit_sha: row.get(7)?,
        code_state: row.get(8)?,
        approved_by: row.get(9)?,
        approved_by_kind: parse_col(row, 10, "approved_by_kind", HumanCheckApprovedByKind::parse)?,
        created_at: row.get(11)?,
    })
}

fn ensure_session_writable_on_conn(conn: &Connection, session_id: &str) -> Result<(), DbError> {
    let session = ensure_session_mutable(conn, session_id)?;
    if is_session_archived_state(session.archived_at.as_deref(), &session.status) {
        return Err(conflict(
            "session_archived",
            &format!("Session {session_id} is archived"),
        ));
    }
    let archived_project: Option<String> = conn
        .query_row(
            "SELECT s.project_id FROM sessions s \
             INNER JOIN projects p ON p.id = s.project_id \
             WHERE s.id = ?1 AND s.deleted_at IS NULL AND p.archived_at IS NOT NULL LIMIT 1",
            [session_id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(pid) = archived_project {
        return Err(conflict(
            "project_archived",
            &format!("Project {pid} is archived"),
        ));
    }
    Ok(())
}

fn emit_session_updated(conn: &Connection, session_id: &str) -> Result<i64, DbError> {
    let session = serialize_session_record_value(&get_session_on_conn(conn, session_id)?)?;
    append_event_on_conn(
        conn,
        Some(session_id),
        "session.updated",
        &json!({ "session": session }),
    )
}

fn opt_text(
    raw: Option<&str>,
    max_chars: usize,
    code: &'static str,
    msg: &str,
) -> Result<Option<String>, DbError> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if trimmed.contains('\0') || (max_chars > 0 && trimmed.chars().count() > max_chars) {
        return Err(invalid(code, msg));
    }
    Ok(Some(trimmed.to_string()))
}

fn req_text(raw: &str, max_chars: usize, code: &'static str, msg: &str) -> Result<String, DbError> {
    opt_text(Some(raw), max_chars, code, msg)?.ok_or_else(|| invalid(code, msg))
}

fn normalize_request_id(raw: &str) -> Result<String, DbError> {
    let trimmed = req_text(
        raw,
        MAX_HUMAN_CHECK_REQUEST_ID_CHARS,
        "invalid_request_id",
        "요청 식별자가 올바르지 않아요",
    )?;
    if trimmed.chars().any(char::is_control) {
        return Err(invalid(
            "invalid_request_id",
            "요청 식별자가 올바르지 않아요",
        ));
    }
    Ok(trimmed)
}

type ValidatedItem = (String, Option<String>, Option<String>);

fn validate_items(items: &[NewHumanCheckItem]) -> Result<Vec<ValidatedItem>, DbError> {
    if !(1..=10).contains(&items.len()) {
        return Err(invalid(ERR_ITEMS, "확인 항목은 1개에서 10개 사이여야 해요"));
    }
    items
        .iter()
        .map(|item| {
            Ok((
                req_text(
                    &item.question,
                    200,
                    ERR_ITEMS,
                    "질문 항목은 1자에서 200자 사이여야 해요",
                )?,
                opt_text(
                    item.how.as_deref(),
                    200,
                    ERR_ITEMS,
                    "해 볼 것 항목은 200자 이내여야 해요",
                )?,
                opt_text(
                    item.device.as_deref(),
                    64,
                    ERR_ITEMS,
                    "기기 항목은 64자 이내여야 해요",
                )?,
            ))
        })
        .collect()
}

type ValidatedResult = (
    Option<String>,
    Vec<String>,
    Option<String>,
    Option<String>,
    String,
);

fn validate_result(input: &AppendHumanCheckResultInput<'_>) -> Result<ValidatedResult, DbError> {
    if input
        .note
        .is_some_and(|raw| raw.contains(['\r', '\n', '\0']))
    {
        return Err(invalid(ERR_RESULT, "메모는 한 줄로 입력해 주세요"));
    }
    let note = opt_text(
        input.note,
        MAX_HUMAN_CHECK_NOTE_CHARS,
        ERR_RESULT,
        "메모는 400자 이내로 입력해 주세요",
    )?;
    if input.attachment_ids.len() > 4 {
        return Err(invalid(ERR_RESULT, "사진은 최대 4장까지 첨부할 수 있어요"));
    }
    let mut seen = HashSet::with_capacity(input.attachment_ids.len());
    let attachment_ids = input
        .attachment_ids
        .iter()
        .map(|raw| {
            let id = raw.trim();
            if id.is_empty() || id.contains('\0') || !seen.insert(id) {
                return Err(invalid(
                    ERR_RESULT,
                    "첨부 사진 식별자가 올바르지 않거나 중복됐어요",
                ));
            }
            Ok(id.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let commit_sha = opt_text(input.commit_sha, 0, ERR_RESULT, "커밋 값이 올바르지 않아요")?;
    let code_state = opt_text(
        input.code_state,
        0,
        ERR_RESULT,
        "코드 상태 값이 올바르지 않아요",
    )?;
    let approved_by = req_text(
        input.approved_by,
        0,
        ERR_RESULT,
        "확인한 사람 정보가 비어 있어요",
    )?;
    Ok((note, attachment_ids, commit_sha, code_state, approved_by))
}

fn require_request(
    conn: &Connection,
    session_id: &str,
    id: &str,
) -> Result<HumanCheckRequestRecord, DbError> {
    conn.query_row(
        &format!("SELECT {REQUEST_COLS} FROM session_human_check_requests WHERE session_id = ?1 AND id = ?2 LIMIT 1"),
        params![session_id, id],
        row_to_request,
    )
    .optional()?
    .ok_or_else(|| not_found("human_check_request_not_found", "직접 확인 요청을 찾을 수 없어요"))
}

fn request_by_key(
    conn: &Connection,
    session_id: &str,
    kind: HumanCheckRequestKind,
    req_id: &str,
) -> Result<Option<HumanCheckRequestRecord>, DbError> {
    Ok(conn
        .query_row(
            &format!("SELECT {REQUEST_COLS} FROM session_human_check_requests WHERE session_id = ?1 AND kind = ?2 AND request_id = ?3 LIMIT 1"),
            params![session_id, kind.as_str(), req_id],
            row_to_request,
        )
        .optional()?)
}

fn require_item(
    conn: &Connection,
    session_id: &str,
    check_id: &str,
) -> Result<HumanCheckItemRecord, DbError> {
    conn.query_row(
        &format!(
            "SELECT {ITEM_COLS} FROM session_human_checks WHERE session_id = ?1 AND id = ?2 LIMIT 1"
        ),
        params![session_id, check_id],
        row_to_item,
    )
    .optional()?
    .ok_or_else(|| not_found("human_check_not_found", "직접 확인 항목을 찾을 수 없어요"))
}

fn latest_result(
    conn: &Connection,
    session_id: &str,
    check_id: &str,
) -> Result<Option<HumanCheckResultRecord>, DbError> {
    Ok(conn
        .query_row(
            &format!("SELECT {RESULT_COLS} FROM session_human_check_results r WHERE r.session_id = ?1 AND r.check_id = ?2 ORDER BY r.seq DESC LIMIT 1"),
            params![session_id, check_id],
            row_to_result,
        )
        .optional()?)
}

pub(crate) fn is_code_confirmed_by_human_on_conn(
    conn: &Connection,
    session_id: &str,
    code_state: &str,
) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "WITH newest AS (SELECT list_id, created_at FROM session_human_checks WHERE session_id = ?1 ORDER BY list_seq DESC LIMIT 1), \
         latest AS (SELECT check_id, result, MAX(seq) FROM session_human_check_results \
             WHERE session_id = ?1 AND (code_state = ?2 OR (code_state IS NULL AND result = 'differs' \
                 AND created_at >= (SELECT created_at FROM newest))) GROUP BY check_id) \
         SELECT EXISTS (SELECT 1 FROM newest) \
             AND NOT EXISTS (SELECT 1 FROM latest WHERE result = 'differs') \
             AND NOT EXISTS (SELECT 1 FROM session_human_checks c LEFT JOIN latest l ON l.check_id = c.id \
                 WHERE c.session_id = ?1 AND c.list_id = (SELECT list_id FROM newest) AND l.result IS NOT 'matches')",
        params![session_id, code_state],
        |r| r.get(0),
    )?)
}

fn mark_request_failed(
    conn: &Connection,
    session_id: &str,
    id: &str,
    reason: &str,
    now: &str,
) -> Result<usize, DbError> {
    Ok(conn.execute(
        "UPDATE session_human_check_requests SET status = 'failed', reason = ?3, updated_at = ?4, completed_at = ?4 WHERE session_id = ?1 AND id = ?2 AND status = 'waiting'",
        params![session_id, id, reason, now],
    )?)
}

fn load_lists(
    conn: &Connection,
    session_id: &str,
    list_id: Option<&str>,
) -> Result<Vec<HumanCheckListView>, DbError> {
    let mut rstmt = conn.prepare(&format!("SELECT {RESULT_COLS} FROM session_human_check_results r INNER JOIN (SELECT check_id, MAX(seq) AS max_seq FROM session_human_check_results WHERE session_id = ?1 GROUP BY check_id) latest ON latest.check_id = r.check_id AND latest.max_seq = r.seq WHERE r.session_id = ?1"))?;
    let mut latest: HashMap<String, HumanCheckResultRecord> = rstmt
        .query_map([session_id], row_to_result)?
        .map(|r| {
            let res = r?;
            Ok((res.check_id.clone(), res))
        })
        .collect::<Result<_, rusqlite::Error>>()?;
    let items: Vec<HumanCheckItemRecord> = match list_id {
        Some(lid) => {
            let mut stmt = conn.prepare(&format!("SELECT {ITEM_COLS} FROM session_human_checks WHERE session_id = ?1 AND list_id = ?2 ORDER BY position ASC"))?;
            stmt.query_map(params![session_id, lid], row_to_item)?
                .collect::<Result<_, _>>()?
        }
        None => {
            let mut stmt = conn.prepare(&format!("SELECT {ITEM_COLS} FROM session_human_checks WHERE session_id = ?1 ORDER BY list_seq DESC, position ASC"))?;
            stmt.query_map([session_id], row_to_item)?
                .collect::<Result<_, _>>()?
        }
    };
    let mut lists: Vec<HumanCheckListView> = Vec::new();
    for item in items {
        let result = latest.remove(&item.id);
        let list_seq = item.list_seq;
        let view = HumanCheckItemView { item, result };
        if let Some(cur) = lists.last_mut().filter(|l| l.list_seq == list_seq) {
            cur.items.push(view);
        } else {
            lists.push(HumanCheckListView {
                list_id: view.item.list_id.clone(),
                list_seq,
                request_row_id: view.item.request_row_id.clone(),
                created_at: view.item.created_at.clone(),
                counts: HumanCheckCounts::default(),
                items: vec![view],
            });
        }
    }
    for list in &mut lists {
        list.counts = compute_counts(&list.items);
    }
    Ok(lists)
}

fn require_list(
    conn: &Connection,
    session_id: &str,
    list_id: &str,
) -> Result<HumanCheckListView, DbError> {
    load_lists(conn, session_id, Some(list_id))?
        .into_iter()
        .next()
        .ok_or_else(|| {
            not_found(
                "human_check_list_not_found",
                "직접 확인 목록을 찾을 수 없어요",
            )
        })
}

type TurnCompletionState = (Option<String>, Option<String>);

fn lookup_item_turn_state(
    conn: &Connection,
    session_id: &str,
    cmid: &str,
) -> Result<Option<TurnCompletionState>, DbError> {
    Ok(conn
        .query_row(
            "SELECT t.status, t.completed_at FROM items i LEFT JOIN turns t ON t.session_id = i.session_id AND t.id = i.turn_id WHERE i.session_id = ?1 AND i.kind = 'user_message' AND CASE WHEN json_valid(i.data) THEN json_extract(i.data, '$.clientMessageId') END = ?2 ORDER BY i.rowid DESC LIMIT 1",
            params![session_id, cmid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

fn has_queued_message(conn: &Connection, session_id: &str, cmid: &str) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM queued_messages WHERE session_id = ?1 AND (CASE WHEN json_valid(input) THEN json_extract(input, '$.clientMessageId') END = ?2 OR CASE WHEN json_valid(input) THEN json_extract(input, '$.client_message_id') END = ?2))",
        params![session_id, cmid],
        |r| r.get(0),
    )?)
}

pub(crate) fn ensure_list_request_waiting_for_send_on_conn(
    conn: &Connection,
    session_id: &str,
    client_message_id: &str,
) -> Result<(), DbError> {
    let Some(request_row_id) = client_message_id.strip_prefix(LIST_CMID_PREFIX) else {
        return Ok(());
    };
    let req = require_request(conn, session_id, request_row_id)?;
    if req.kind != HumanCheckRequestKind::List || req.status != HumanCheckRequestStatus::Waiting {
        return Err(conflict(
            ERR_NOT_WAITING,
            "직접 확인 요청이 대기 상태가 아니어서 보낼 수 없어요",
        ));
    }
    Ok(())
}

fn store_human_check_list_on_conn(
    tx: &Connection,
    session_id: &str,
    request_row_id: &str,
    items: &[NewHumanCheckItem],
) -> Result<StoreHumanCheckListOutcome, DbError> {
    let existing = require_request(tx, session_id, request_row_id)?;
    if existing.kind != HumanCheckRequestKind::List {
        return Err(conflict(ERR_CONFLICT, "목록 만들기 요청이 아니에요"));
    }
    match existing.status {
        HumanCheckRequestStatus::Ready => {
            let lid = existing.list_id.as_deref().ok_or_else(|| {
                not_found(
                    "human_check_list_not_found",
                    "직접 확인 목록을 찾을 수 없어요",
                )
            })?;
            return Ok(StoreHumanCheckListOutcome::AlreadyReady {
                list: Box::new(require_list(tx, session_id, lid)?),
                request: existing,
            });
        }
        HumanCheckRequestStatus::Failed => {
            return Ok(StoreHumanCheckListOutcome::AlreadyFailed { request: existing });
        }
        HumanCheckRequestStatus::Waiting => {}
    }
    let validated = validate_items(items)?;
    let next_seq: i64 = tx.query_row(
        "SELECT COALESCE(MAX(list_seq), 0) + 1 FROM session_human_checks WHERE session_id = ?1",
        [session_id],
        |r| r.get(0),
    )?;
    let (list_id, now) = (new_uuid(), now_iso());
    for (pos, (q, how, dev)) in validated.into_iter().enumerate() {
        let pos_i64 = i64::try_from(pos)
            .map_err(|_| invalid(ERR_ITEMS, "확인 항목 개수가 올바르지 않아요"))?;
        tx.execute(
            "INSERT INTO session_human_checks (id, session_id, list_id, list_seq, request_row_id, position, question, how, device, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![new_uuid(), session_id, list_id, next_seq, request_row_id, pos_i64, q, how, dev, now],
        )?;
    }
    let updated = tx.execute(
        "UPDATE session_human_check_requests SET status = 'ready', list_id = ?3, reason = NULL, updated_at = ?4, completed_at = ?4 WHERE session_id = ?1 AND id = ?2 AND status = 'waiting'",
        params![session_id, request_row_id, list_id, now],
    )?;
    if updated == 0 {
        return Err(conflict(
            ERR_NOT_WAITING,
            "직접 확인 요청이 대기 상태가 아니어서 목록을 저장할 수 없어요",
        ));
    }
    refresh_behavior_on_conn(tx, session_id, &now)?;
    let request = require_request(tx, session_id, request_row_id)?;
    let list = Box::new(require_list(tx, session_id, &list_id)?);
    Ok(StoreHumanCheckListOutcome::Stored {
        request,
        list,
        event_seq: 0,
    })
}

fn fail_human_check_request_on_conn(
    tx: &Connection,
    session_id: &str,
    request_row_id: &str,
    reason: &str,
    require_unsent: bool,
) -> Result<(HumanCheckRequestRecord, bool), DbError> {
    let trimmed = req_text(
        reason,
        0,
        ERR_REASON,
        "실패 이유가 비어 있거나 올바르지 않아요",
    )?;
    let reason_text = truncate_utf8_chars(&trimmed, 500);
    let existing = require_request(tx, session_id, request_row_id)?;
    if existing.status != HumanCheckRequestStatus::Waiting {
        return Ok((existing, false));
    }
    if require_unsent && existing.kind == HumanCheckRequestKind::List {
        let cmid = existing.client_message_id();
        if lookup_item_turn_state(tx, session_id, &cmid)?.is_some()
            || has_queued_message(tx, session_id, &cmid)?
        {
            return Ok((existing, false));
        }
    }
    let changed = mark_request_failed(tx, session_id, request_row_id, reason_text, &now_iso())? > 0;
    let request = require_request(tx, session_id, request_row_id)?;
    Ok((request, changed))
}

pub(crate) fn finalize_human_check_on_turn_complete(
    tx: &Connection,
    session_id: &str,
    identity_matches: bool,
    finalize: HumanCheckTurnFinalize,
) -> Result<&'static str, DbError> {
    match finalize {
        HumanCheckTurnFinalize::Ready {
            request_row_id,
            items,
            mismatch_reason,
        } => {
            if !identity_matches {
                let (_, changed) = fail_human_check_request_on_conn(
                    tx,
                    session_id,
                    &request_row_id,
                    &mismatch_reason,
                    false,
                )?;
                return Ok(if changed { "failed" } else { "already_settled" });
            }
            if let Err(err) = ensure_session_writable_on_conn(tx, session_id) {
                if matches!(
                    err,
                    DbError::Conflict {
                        code: "session_archived" | "project_archived",
                        ..
                    }
                ) {
                    let (_, changed) = fail_human_check_request_on_conn(
                        tx,
                        session_id,
                        &request_row_id,
                        &mismatch_reason,
                        false,
                    )?;
                    return Ok(if changed { "failed" } else { "already_settled" });
                }
                return Err(err);
            }
            match store_human_check_list_on_conn(tx, session_id, &request_row_id, &items)? {
                StoreHumanCheckListOutcome::Stored { .. } => Ok("ready"),
                StoreHumanCheckListOutcome::AlreadyReady { .. } => Ok("already_ready"),
                StoreHumanCheckListOutcome::AlreadyFailed { .. } => Ok("already_failed"),
            }
        }
        HumanCheckTurnFinalize::Fail {
            request_row_id,
            reason,
        } => {
            let (_, changed) =
                fail_human_check_request_on_conn(tx, session_id, &request_row_id, &reason, false)?;
            Ok(if changed { "failed" } else { "already_settled" })
        }
    }
}

impl DeskDb {
    pub fn ensure_session_writable(&self, session_id: &str) -> Result<(), DbError> {
        self.with_conn(|conn| ensure_session_writable_on_conn(conn, session_id))
    }

    pub fn reserve_human_check_list_request(
        &self,
        session_id: &str,
        request_id: &str,
    ) -> Result<ReserveHumanCheckListOutcome, DbError> {
        let req_id = normalize_request_id(request_id)?;
        self.with_write_tx(|tx| {
            ensure_session_writable_on_conn(tx, session_id)?;
            if let Some(existing) =
                request_by_key(tx, session_id, HumanCheckRequestKind::List, &req_id)?
            {
                return Ok(ReserveHumanCheckListOutcome::Existing(existing));
            }
            let (id, now) = (new_uuid(), now_iso());
            tx.execute(
                "INSERT INTO session_human_check_requests (id, session_id, kind, request_id, status, created_at, updated_at) VALUES (?1, ?2, 'list', ?3, 'waiting', ?4, ?4)",
                params![id, session_id, req_id, now],
            )?;
            Ok(ReserveHumanCheckListOutcome::Reserved(require_request(
                tx, session_id, &id,
            )?))
        })
    }

    pub fn get_human_check_request_by_id(
        &self,
        session_id: &str,
        request_row_id: &str,
    ) -> Result<HumanCheckRequestRecord, DbError> {
        self.with_conn(|conn| {
            get_session_on_conn(conn, session_id)?;
            require_request(conn, session_id, request_row_id)
        })
    }

    pub fn store_human_check_list(
        &self,
        session_id: &str,
        request_row_id: &str,
        items: &[NewHumanCheckItem],
    ) -> Result<StoreHumanCheckListOutcome, DbError> {
        self.with_write_tx(|tx| {
            ensure_session_writable_on_conn(tx, session_id)?;
            match store_human_check_list_on_conn(tx, session_id, request_row_id, items)? {
                StoreHumanCheckListOutcome::Stored { request, list, .. } => {
                    Ok(StoreHumanCheckListOutcome::Stored {
                        request,
                        list,
                        event_seq: emit_session_updated(tx, session_id)?,
                    })
                }
                other => Ok(other),
            }
        })
    }

    pub fn fail_human_check_request(
        &self,
        session_id: &str,
        request_row_id: &str,
        reason: &str,
    ) -> Result<HumanCheckRequestUpdate, DbError> {
        self.fail_human_check_request_inner(session_id, request_row_id, reason, false)
    }

    pub fn fail_unsent_human_check_request(
        &self,
        session_id: &str,
        request_row_id: &str,
        reason: &str,
    ) -> Result<HumanCheckRequestUpdate, DbError> {
        self.fail_human_check_request_inner(session_id, request_row_id, reason, true)
    }

    fn fail_human_check_request_inner(
        &self,
        session_id: &str,
        request_row_id: &str,
        reason: &str,
        require_unsent: bool,
    ) -> Result<HumanCheckRequestUpdate, DbError> {
        self.with_write_tx(|tx| {
            get_session_on_conn(tx, session_id)?;
            let (request, changed) = fail_human_check_request_on_conn(
                tx,
                session_id,
                request_row_id,
                reason,
                require_unsent,
            )?;
            let event_seq = (changed && request.kind == HumanCheckRequestKind::List)
                .then(|| emit_session_updated(tx, session_id))
                .transpose()?;
            Ok(HumanCheckRequestUpdate {
                request,
                changed,
                event_seq,
            })
        })
    }

    pub fn sweep_waiting_human_check_requests(
        &self,
        session_id: &str,
        grace_ms: i64,
    ) -> Result<Option<i64>, DbError> {
        let now = Utc::now();
        let now_str = now.to_rfc3339();
        self.with_write_tx(|tx| {
            get_session_on_conn(tx, session_id)?;
            let mut stmt = tx.prepare("SELECT id, created_at FROM session_human_check_requests WHERE session_id = ?1 AND kind = 'list' AND status = 'waiting' ORDER BY seq ASC")?;
            let waiting: Vec<(String, String)> = stmt
                .query_map([session_id], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            drop(stmt);
            let mut changed = 0usize;
            for (id, created_at) in waiting {
                let cmid = format!("{LIST_CMID_PREFIX}{id}");
                let reason = match lookup_item_turn_state(tx, session_id, &cmid)? {
                    Some((status, completed_at)) => {
                        if completed_at.is_none()
                            && status.as_deref().is_some_and(|st| {
                                matches!(
                                    st.to_ascii_lowercase().as_str(),
                                    "queued" | "starting" | "running" | "waiting"
                                )
                            })
                        {
                            continue;
                        }
                        if completed_at.as_deref().is_some_and(|ts| {
                            DateTime::parse_from_rfc3339(ts).is_ok_and(|parsed| {
                                now.signed_duration_since(parsed.with_timezone(&Utc))
                                    .num_milliseconds()
                                    < grace_ms
                            })
                        }) {
                            continue;
                        }
                        SWEEP_ENDED_REASON
                    }
                    None => {
                        if has_queued_message(tx, session_id, &cmid)? {
                            continue;
                        }
                        if DateTime::parse_from_rfc3339(&created_at).is_ok_and(|ts| {
                            now.signed_duration_since(ts.with_timezone(&Utc))
                                .num_milliseconds()
                                < grace_ms
                        }) {
                            continue;
                        }
                        SWEEP_MISSING_REASON
                    }
                };
                changed += mark_request_failed(tx, session_id, &id, reason, &now_str)?;
            }
            if changed > 0 {
                Ok(Some(emit_session_updated(tx, session_id)?))
            } else {
                Ok(None)
            }
        })
    }

    pub fn append_human_check_result_with_artifacts(
        &self,
        input: &AppendHumanCheckResultInput<'_>,
        artifacts: &[RegisterArtifactParams<'_>],
    ) -> Result<AppendHumanCheckResultOutcome, DbError> {
        let (note, attachment_ids, commit_sha, code_state, approved_by) = validate_result(input)?;
        if artifacts
            .iter()
            .any(|a| a.session_id != Some(input.session_id))
        {
            return Err(invalid(
                ERR_RESULT,
                "첨부 사진의 대화 정보가 올바르지 않아요",
            ));
        }
        let att_json = serde_json::to_string(&attachment_ids).map_err(DbError::Json)?;
        self.with_write_tx(|tx| {
            ensure_session_writable_on_conn(tx, input.session_id)?;
            require_item(tx, input.session_id, input.check_id)?;
            for artifact in artifacts {
                register_artifact_on_conn(tx, artifact)?;
                if tx
                    .query_row(
                        "SELECT 1 FROM artifacts WHERE id = ?1 AND session_id = ?2 LIMIT 1",
                        params![artifact.id, input.session_id],
                        |r| r.get::<_, i64>(0),
                    )
                    .optional()?
                    .is_none()
                {
                    return Err(conflict(
                        ERR_CONFLICT,
                        "첨부 사진 식별자가 다른 대화와 충돌해요",
                    ));
                }
            }
            let (id, now) = (new_uuid(), now_iso());
            tx.execute(
                "INSERT INTO session_human_check_results (id, session_id, check_id, result, note, attachment_ids_json, commit_sha, code_state, approved_by, approved_by_kind, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![id, input.session_id, input.check_id, input.result.as_str(), note, att_json, commit_sha, code_state, approved_by, input.approved_by_kind.as_str(), now],
            )?;
            let seq = tx.last_insert_rowid();
            let current = CurrentCode::State(input.current_code_state);
            track_current_code_on_conn(tx, input.session_id, current, &now)?;
            let event_seq = emit_session_updated(tx, input.session_id)?;
            Ok(AppendHumanCheckResultOutcome {
                result: HumanCheckResultRecord {
                    seq,
                    id,
                    session_id: input.session_id.to_string(),
                    check_id: input.check_id.to_string(),
                    result: input.result,
                    note,
                    attachment_ids,
                    commit_sha,
                    code_state,
                    approved_by,
                    approved_by_kind: input.approved_by_kind,
                    created_at: now,
                },
                event_seq,
            })
        })
    }

    pub fn get_human_check_ask_fix_request(
        &self,
        session_id: &str,
        request_id: &str,
    ) -> Result<Option<HumanCheckRequestRecord>, DbError> {
        let req_id = normalize_request_id(request_id)?;
        self.with_conn(|conn| {
            get_session_on_conn(conn, session_id)?;
            request_by_key(conn, session_id, HumanCheckRequestKind::AskFix, &req_id)
        })
    }

    pub fn reserve_human_check_ask_fix_expected(
        &self,
        session_id: &str,
        check_id: &str,
        request_id: &str,
        expected_result_seq: Option<i64>,
    ) -> Result<ReserveHumanCheckAskFixOutcome, DbError> {
        let req_id = normalize_request_id(request_id)?;
        self.with_write_tx(|tx| {
            ensure_session_writable_on_conn(tx, session_id)?;
            if let Some(existing) =
                request_by_key(tx, session_id, HumanCheckRequestKind::AskFix, &req_id)?
            {
                if existing.check_id.as_deref() != Some(check_id) {
                    return Err(conflict(
                        ERR_CONFLICT,
                        "같은 요청 식별자를 다른 확인 항목에 쓸 수 없어요",
                    ));
                }
                if existing.status == HumanCheckRequestStatus::Waiting {
                    let Some(latest) = latest_result(tx, session_id, check_id)?
                        .filter(|r| r.result == HumanCheckVerdict::Differs)
                    else {
                        return Err(conflict(
                            "check_not_differs",
                            "가장 새 확인 결과가 다를 때만 다시 시킬 수 있어요",
                        ));
                    };
                    if let Some(target_seq) = existing.result_seq
                        && latest.seq != target_seq
                    {
                        return Err(conflict(
                            "check_not_differs",
                            "확인 결과가 바뀌어 다시 시키기를 새로 눌러 주세요",
                        ));
                    }
                    if let Some(exp_seq) = expected_result_seq
                        && latest.seq != exp_seq
                    {
                        return Err(conflict(
                            "check_not_differs",
                            "확인 결과가 바뀌어 다시 시키기를 새로 눌러 주세요",
                        ));
                    }
                }
                return Ok(ReserveHumanCheckAskFixOutcome::Existing(existing));
            }
            let check = require_item(tx, session_id, check_id)?;
            let Some(result) = latest_result(tx, session_id, check_id)?
                .filter(|r| r.result == HumanCheckVerdict::Differs)
            else {
                return Err(conflict(
                    "check_not_differs",
                    "가장 새 확인 결과가 다를 때만 다시 시킬 수 있어요",
                ));
            };
            if let Some(exp_seq) = expected_result_seq
                && result.seq != exp_seq
            {
                return Err(conflict(
                    "check_not_differs",
                    "확인 결과가 바뀌어 다시 시키기를 새로 눌러 주세요",
                ));
            }
            let (id, now) = (new_uuid(), now_iso());
            tx.execute(
                "INSERT INTO session_human_check_requests (id, session_id, kind, request_id, check_id, result_seq, status, created_at, updated_at) VALUES (?1, ?2, 'ask_fix', ?3, ?4, ?5, 'waiting', ?6, ?6)",
                params![id, session_id, req_id, check_id, result.seq, now],
            )?;
            Ok(ReserveHumanCheckAskFixOutcome::Reserved {
                request: require_request(tx, session_id, &id)?,
                check: Box::new(check),
                result: Box::new(result),
            })
        })
    }

    pub fn complete_human_check_ask_fix(
        &self,
        session_id: &str,
        request_row_id: &str,
    ) -> Result<HumanCheckRequestUpdate, DbError> {
        self.with_write_tx(|tx| {
            get_session_on_conn(tx, session_id)?;
            let existing = require_request(tx, session_id, request_row_id)?;
            if existing.kind != HumanCheckRequestKind::AskFix {
                return Err(conflict(ERR_CONFLICT, "다시 시키기 요청이 아니에요"));
            }
            if existing.status != HumanCheckRequestStatus::Waiting {
                return Ok(HumanCheckRequestUpdate {
                    request: existing,
                    changed: false,
                    event_seq: None,
                });
            }
            tx.execute(
                "UPDATE session_human_check_requests SET status = 'ready', reason = NULL, updated_at = ?3, completed_at = ?3 WHERE session_id = ?1 AND id = ?2 AND status = 'waiting'",
                params![session_id, request_row_id, now_iso()],
            )?;
            Ok(HumanCheckRequestUpdate {
                request: require_request(tx, session_id, request_row_id)?,
                changed: true,
                event_seq: None,
            })
        })
    }

    pub fn get_human_checks(&self, session_id: &str) -> Result<HumanCheckStateRecord, DbError> {
        self.with_conn(|conn| {
            get_session_on_conn(conn, session_id)?;
            let last_request = conn
                .query_row(
                    &format!("SELECT {REQUEST_COLS} FROM session_human_check_requests WHERE session_id = ?1 AND kind = 'list' ORDER BY seq DESC LIMIT 1"),
                    [session_id],
                    row_to_request,
                )
                .optional()?;
            Ok(HumanCheckStateRecord {
                last_request,
                lists: load_lists(conn, session_id, None)?,
            })
        })
    }

    pub fn get_human_check_item(
        &self,
        session_id: &str,
        check_id: &str,
    ) -> Result<HumanCheckItemView, DbError> {
        self.with_conn(|conn| {
            get_session_on_conn(conn, session_id)?;
            Ok(HumanCheckItemView {
                item: require_item(conn, session_id, check_id)?,
                result: latest_result(conn, session_id, check_id)?,
            })
        })
    }

    #[cfg(test)]
    fn list_human_check_results(
        &self,
        session_id: &str,
        check_id: &str,
    ) -> Result<Vec<HumanCheckResultRecord>, DbError> {
        self.with_conn(|conn| {
            get_session_on_conn(conn, session_id)?;
            require_item(conn, session_id, check_id)?;
            let mut stmt = conn.prepare(&format!("SELECT {RESULT_COLS} FROM session_human_check_results r WHERE r.session_id = ?1 AND r.check_id = ?2 ORDER BY r.seq DESC"))?;
            Ok(stmt
                .query_map(params![session_id, check_id], row_to_result)?
                .collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub fn find_waiting_human_check_list_request_by_turn(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<Option<HumanCheckRequestRecord>, DbError> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    &format!("SELECT {REQUEST_COLS} FROM session_human_check_requests WHERE session_id = ?1 AND kind = 'list' AND status = 'waiting' AND EXISTS (SELECT 1 FROM items i WHERE i.session_id = ?1 AND i.turn_id = ?2 AND i.kind = 'user_message' AND CASE WHEN json_valid(i.data) THEN json_extract(i.data, '$.clientMessageId') END = (?3 || session_human_check_requests.id)) ORDER BY seq DESC LIMIT 1"),
                    params![session_id, turn_id, LIST_CMID_PREFIX],
                    row_to_request,
                )
                .optional()?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_purge::purge_session_batch_on_conn;
    use crate::test_support::migrations_dir;

    struct TempDir(std::path::PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn seed_session(db: &DeskDb, sid: &str) {
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sessions (id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at) VALUES (?1, 'worker', 'user', 'p', ?2, 'write', 'prov', 'standard', 'idle', '/tmp', '2026-12-25T00:00:00Z', '2026-12-25T00:00:00Z')",
                params![sid, format!("k-{sid}")],
            )?;
            Ok(())
        })
        .expect("seed session");
    }

    fn count_rows(db: &DeskDb, table: &str, sid: &str) -> i64 {
        db.with_conn(|conn| {
            Ok(conn.query_row(
                &format!("SELECT COUNT(*) FROM {table} WHERE session_id = ?1"),
                [sid],
                |r| r.get(0),
            )?)
        })
        .expect("count rows")
    }

    fn res<'a>(
        sid: &'a str,
        cid: &'a str,
        result: HumanCheckVerdict,
        note: Option<&'a str>,
        attachment_ids: &'a [String],
        kind: HumanCheckApprovedByKind,
    ) -> AppendHumanCheckResultInput<'a> {
        AppendHumanCheckResultInput {
            session_id: sid,
            check_id: cid,
            result,
            note,
            attachment_ids,
            commit_sha: Some("c1"),
            code_state: Some("s1"),
            current_code_state: Some("s1"),
            approved_by: "human",
            approved_by_kind: kind,
        }
    }

    fn art<'a>(id: &'a str, sid: &'a str) -> RegisterArtifactParams<'a> {
        RegisterArtifactParams {
            id,
            kind: "image",
            name: "a.png",
            media_type: "image/png",
            rel_path: "chat-attachments/a.png",
            size_bytes: 10,
            sha256: None,
            project_id: None,
            session_id: Some(sid),
            thread_id: None,
            item_id: None,
        }
    }

    #[test]
    fn append_only_results_restart_dedup_and_session_purge() {
        let dir = TempDir(std::env::temp_dir().join(format!("af-hc-db-{}", new_uuid())));
        let (db_path, mig) = (dir.0.join("agentflow.db"), migrations_dir());
        let db = DeskDb::open(&db_path, Some(&mig)).expect("open db");
        seed_session(&db, "s-hc");
        let ReserveHumanCheckListOutcome::Reserved(req) = db
            .reserve_human_check_list_request("s-hc", "req-1")
            .expect("reserve")
        else {
            panic!("expected reserved");
        };
        assert!(matches!(
            db.store_human_check_list("s-hc", &req.id, &[]),
            Err(DbError::InvalidInput {
                code: ERR_ITEMS,
                ..
            })
        ));
        assert!(matches!(
            db.fail_human_check_request("s-hc", &req.id, " "),
            Err(DbError::InvalidInput {
                code: ERR_REASON,
                ..
            })
        ));
        assert!(matches!(
            db.store_human_check_list("s-hc", "no-row", &[]),
            Err(DbError::NotFound {
                code: "human_check_request_not_found",
                ..
            })
        ));
        let items = vec![
            NewHumanCheckItem {
                question: "화면 확인".into(),
                how: Some("열어 보기".into()),
                device: Some("iPhone".into()),
            },
            NewHumanCheckItem {
                question: "저장 확인".into(),
                how: None,
                device: None,
            },
        ];
        let StoreHumanCheckListOutcome::Stored { list, .. } = db
            .store_human_check_list("s-hc", &req.id, &items)
            .expect("store")
        else {
            panic!("expected stored");
        };
        let (c0, c1) = (list.items[0].item.id.clone(), list.items[1].item.id.clone());
        let att_ids = vec!["art-1".to_string()];
        assert!(matches!(
            db.append_human_check_result_with_artifacts(
                &res(
                    "s-hc",
                    "missing",
                    HumanCheckVerdict::Differs,
                    None,
                    &att_ids,
                    HumanCheckApprovedByKind::DesktopOwner
                ),
                &[art("art-1", "s-hc")]
            ),
            Err(DbError::NotFound {
                code: "human_check_not_found",
                ..
            })
        ));
        assert_eq!(count_rows(&db, "artifacts", "s-hc"), 0);
        db.append_human_check_result_with_artifacts(
            &res(
                "s-hc",
                &c0,
                HumanCheckVerdict::Matches,
                Some("처음"),
                &[],
                HumanCheckApprovedByKind::DesktopOwner,
            ),
            &[],
        )
        .expect("append matches");
        assert!(matches!(
            db.reserve_human_check_ask_fix_expected("s-hc", &c0, "fix-bad", None),
            Err(DbError::Conflict {
                code: "check_not_differs",
                ..
            })
        ));
        db.append_human_check_result_with_artifacts(
            &res(
                "s-hc",
                &c0,
                HumanCheckVerdict::Differs,
                Some("깨짐"),
                &att_ids,
                HumanCheckApprovedByKind::MobileStandard,
            ),
            &[art("art-1", "s-hc")],
        )
        .expect("append differs");
        let ReserveHumanCheckAskFixOutcome::Reserved { request: fix, .. } = db
            .reserve_human_check_ask_fix_expected("s-hc", &c0, "fix-1", None)
            .expect("reserve fix")
        else {
            panic!("expected reserved");
        };
        assert!(matches!(
            db.store_human_check_list("s-hc", &fix.id, &items),
            Err(DbError::Conflict {
                code: ERR_CONFLICT,
                ..
            })
        ));
        assert!(
            db.complete_human_check_ask_fix("s-hc", &fix.id)
                .expect("complete fix")
                .changed
        );
        db.append_human_check_result_with_artifacts(
            &res(
                "s-hc",
                &c1,
                HumanCheckVerdict::Skipped,
                None,
                &[],
                HumanCheckApprovedByKind::SshAttach,
            ),
            &[],
        )
        .expect("append skipped");
        db.close().expect("close db");
        drop(db);

        let reopened = DeskDb::open(&db_path, Some(&mig)).expect("reopen db");
        assert!(matches!(
            reopened
                .reserve_human_check_list_request("s-hc", "req-1")
                .expect("replay list"),
            ReserveHumanCheckListOutcome::Existing(_)
        ));
        assert!(matches!(
            reopened
                .reserve_human_check_ask_fix_expected("s-hc", &c0, "fix-1", None)
                .expect("replay fix"),
            ReserveHumanCheckAskFixOutcome::Existing(_)
        ));
        let hist = reopened
            .list_human_check_results("s-hc", &c0)
            .expect("history");
        assert_eq!(
            (hist.len(), hist[0].result, hist[1].result),
            (2, HumanCheckVerdict::Differs, HumanCheckVerdict::Matches)
        );
        assert_eq!(
            reopened.get_human_checks("s-hc").expect("state").lists[0].counts,
            HumanCheckCounts {
                total: 2,
                remaining: 0,
                matches: 0,
                differs: 1,
                skipped: 1
            }
        );
        reopened
            .delete_session("s-hc", |_| None)
            .expect("delete session");
        reopened
            .with_conn(|conn| purge_session_batch_on_conn(conn, "s-hc", 50, 1))
            .expect("purge");
        for tbl in [
            "session_human_check_results",
            "session_human_checks",
            "session_human_check_requests",
        ] {
            assert_eq!(count_rows(&reopened, tbl, "s-hc"), 0, "{tbl}");
        }
        assert!(matches!(
            reopened.get_human_checks("s-hc"),
            Err(DbError::NotFound {
                code: "session_not_found",
                ..
            })
        ));
    }

    #[test]
    fn archived_project_rejects_writes_while_preserving_reads() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at, archived_at) VALUES ('p-arch', 'repo', 'Arch', 'arch', '/tmp/p-arch', '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at) VALUES ('s-arch', 'p-arch', 'worker', 'user', 'p', 'k-arch', 'write', 'prov', 'standard', 'idle', '/tmp/p-arch', '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .expect("seed archived project session");
        assert!(matches!(
            db.ensure_session_writable("s-arch"),
            Err(DbError::Conflict {
                code: "project_archived",
                ..
            })
        ));
        assert!(matches!(
            db.reserve_human_check_list_request("s-arch", "req-arch"),
            Err(DbError::Conflict {
                code: "project_archived",
                ..
            })
        ));
        assert!(db.get_human_checks("s-arch").is_ok());

        let db2 = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        db2.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at) VALUES ('p-live', 'repo', 'Live', 'live', '/tmp/p-live', '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at) VALUES ('s-proj-later', 'p-live', 'worker', 'user', 'p', 'k-pl', 'write', 'prov', 'standard', 'idle', '/tmp/p-live', '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at) VALUES ('s-sess-later', 'worker', 'user', 'p', 'k-sl', 'write', 'prov', 'standard', 'idle', '/tmp/sl', '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .expect("seed later archive fixtures");
        let ReserveHumanCheckListOutcome::Reserved(req_proj) = db2
            .reserve_human_check_list_request("s-proj-later", "r-pl")
            .expect("reserve proj")
        else {
            panic!("expected reserved");
        };
        let ReserveHumanCheckListOutcome::Reserved(req_sess) = db2
            .reserve_human_check_list_request("s-sess-later", "r-sl")
            .expect("reserve sess")
        else {
            panic!("expected reserved");
        };
        db2.with_conn(|conn| {
            conn.execute(
                "UPDATE projects SET archived_at = '2026-12-27T01:00:00Z' WHERE id = 'p-live'",
                [],
            )?;
            conn.execute(
                "UPDATE sessions SET archived_at = '2026-12-27T01:00:00Z', status = 'archived' WHERE id = 's-sess-later'",
                [],
            )?;
            Ok(())
        })
        .expect("archive after reserve");
        let items = vec![NewHumanCheckItem {
            question: "확인 항목".into(),
            how: None,
            device: None,
        }];
        assert!(matches!(
            db2.store_human_check_list("s-proj-later", &req_proj.id, &items),
            Err(DbError::Conflict {
                code: "project_archived",
                ..
            })
        ));
        assert!(matches!(
            db2.store_human_check_list("s-sess-later", &req_sess.id, &items),
            Err(DbError::Conflict {
                code: "session_archived",
                ..
            })
        ));
        assert_eq!(count_rows(&db2, "session_human_checks", "s-proj-later"), 0);
        assert_eq!(count_rows(&db2, "session_human_checks", "s-sess-later"), 0);
    }

    #[test]
    fn sweep_respects_grace_window_for_fresh_completed_at() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        seed_session(&db, "s-grace");
        let reserve = |rid: &str| match db
            .reserve_human_check_list_request("s-grace", rid)
            .expect("reserve")
        {
            ReserveHumanCheckListOutcome::Reserved(r) => r,
            other => panic!("expected reserved, got {other:?}"),
        };
        let (r_recent, r_old) = (reserve("recent"), reserve("old"));
        let recent_ts = Utc::now().to_rfc3339();
        let old_ts = (Utc::now()
            - chrono::Duration::milliseconds(HUMAN_CHECK_DISPATCH_GRACE_MS + 5_000))
        .to_rfc3339();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO threads (session_id, id, created_at) VALUES ('s-grace', 'th', 't')",
                [],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at) VALUES ('s-grace', 't-rec', 'th', 'completed', 't', ?1)",
                [&recent_ts],
            )?;
            conn.execute(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES ('s-grace', 'i-rec', 'th', 't-rec', 0, 'user_message', 'completed', ?1, 't', 't')",
                [json!({ "clientMessageId": r_recent.client_message_id() }).to_string()],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at) VALUES ('s-grace', 't-old', 'th', 'completed', 't', ?1)",
                [&old_ts],
            )?;
            conn.execute(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES ('s-grace', 'i-old', 'th', 't-old', 1, 'user_message', 'completed', ?1, 't', 't')",
                [json!({ "clientMessageId": r_old.client_message_id() }).to_string()],
            )?;
            Ok(())
        })
        .expect("seed grace turns");
        assert!(
            db.sweep_waiting_human_check_requests("s-grace", HUMAN_CHECK_DISPATCH_GRACE_MS)
                .expect("sweep")
                .is_some()
        );
        let status_of = |id: &str| {
            db.with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT status FROM session_human_check_requests WHERE id = ?1",
                    [id],
                    |r| r.get::<_, String>(0),
                )?)
            })
            .expect("status")
        };
        assert_eq!(status_of(&r_recent.id), "waiting");
        assert_eq!(status_of(&r_old.id), "failed");
    }

    #[test]
    fn fail_unsent_skips_dispatched_and_ask_fix_rechecks_expected_seq() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        seed_session(&db, "s-r3");
        let reserve = |rid: &str| match db
            .reserve_human_check_list_request("s-r3", rid)
            .expect("reserve")
        {
            ReserveHumanCheckListOutcome::Reserved(r) => r,
            other => panic!("expected reserved, got {other:?}"),
        };
        let (r_unsent, r_queued) = (reserve("unsent"), reserve("queued"));
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO queued_messages (id, session_id, input, created_at) VALUES ('qm-r3', 's-r3', ?1, 't')",
                [json!({ "clientMessageId": r_queued.client_message_id() }).to_string()],
            )?;
            Ok(())
        })
        .expect("seed queued");
        let u_queued = db
            .fail_unsent_human_check_request("s-r3", &r_queued.id, "err")
            .expect("fail_unsent queued");
        assert!(!u_queued.changed);
        assert_eq!(u_queued.request.status, HumanCheckRequestStatus::Waiting);
        let u_unsent = db
            .fail_unsent_human_check_request("s-r3", &r_unsent.id, "err")
            .expect("fail_unsent unsent");
        assert!(u_unsent.changed);
        assert_eq!(u_unsent.request.status, HumanCheckRequestStatus::Failed);

        let StoreHumanCheckListOutcome::Stored { list, .. } = db
            .store_human_check_list(
                "s-r3",
                &r_queued.id,
                &[NewHumanCheckItem {
                    question: "동시 수정 검사".into(),
                    how: None,
                    device: None,
                }],
            )
            .expect("store list")
        else {
            panic!("expected stored");
        };
        let cid = list.items[0].item.id.clone();
        let d1 = db
            .append_human_check_result_with_artifacts(
                &res(
                    "s-r3",
                    &cid,
                    HumanCheckVerdict::Differs,
                    Some("첫 실패"),
                    &[],
                    HumanCheckApprovedByKind::DesktopOwner,
                ),
                &[],
            )
            .expect("d1");
        db.append_human_check_result_with_artifacts(
            &res(
                "s-r3",
                &cid,
                HumanCheckVerdict::Matches,
                Some("통과"),
                &[],
                HumanCheckApprovedByKind::DesktopOwner,
            ),
            &[],
        )
        .expect("m1");
        assert!(matches!(
            db.reserve_human_check_ask_fix_expected("s-r3", &cid, "fix-stale", Some(d1.result.seq)),
            Err(DbError::Conflict {
                code: "check_not_differs",
                ..
            })
        ));
        let d2 = db
            .append_human_check_result_with_artifacts(
                &res(
                    "s-r3",
                    &cid,
                    HumanCheckVerdict::Differs,
                    Some("새 실패"),
                    &[],
                    HumanCheckApprovedByKind::DesktopOwner,
                ),
                &[],
            )
            .expect("d2");
        assert!(matches!(
            db.reserve_human_check_ask_fix_expected(
                "s-r3",
                &cid,
                "fix-old-seq",
                Some(d1.result.seq)
            ),
            Err(DbError::Conflict {
                code: "check_not_differs",
                ..
            })
        ));
        assert!(matches!(
            db.reserve_human_check_ask_fix_expected(
                "s-r3",
                &cid,
                "fix-cur-seq",
                Some(d2.result.seq)
            )
            .expect("reserve current"),
            ReserveHumanCheckAskFixOutcome::Reserved { .. }
        ));
    }

    #[test]
    fn sweep_fails_missing_and_ended_keeps_queued_and_inflight() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        seed_session(&db, "s-sw");
        let reserve = |rid: &str| match db
            .reserve_human_check_list_request("s-sw", rid)
            .expect("reserve")
        {
            ReserveHumanCheckListOutcome::Reserved(r) => r,
            other => panic!("expected reserved, got {other:?}"),
        };
        let (r_missing, r_ended, r_queued, r_fresh) =
            (reserve("m"), reserve("e"), reserve("q"), reserve("f"));
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE session_human_check_requests SET created_at = '2020-01-01T00:00:00Z' WHERE id = ?1",
                [&r_missing.id],
            )?;
            conn.execute(
                "INSERT INTO threads (session_id, id, created_at) VALUES ('s-sw', 'th', 't')",
                [],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at) VALUES ('s-sw', 't-end', 'th', 'completed', 't', 't')",
                [],
            )?;
            conn.execute(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES ('s-sw', 'i-end', 'th', 't-end', 0, 'user_message', 'completed', ?1, 't', 't')",
                [json!({ "clientMessageId": r_ended.client_message_id() }).to_string()],
            )?;
            conn.execute(
                "INSERT INTO queued_messages (id, session_id, input, created_at) VALUES ('qm', 's-sw', ?1, 't')",
                [json!({ "clientMessageId": r_queued.client_message_id() }).to_string()],
            )?;
            Ok(())
        })
        .expect("seed sweep fixtures");
        assert!(
            db.sweep_waiting_human_check_requests("s-sw", HUMAN_CHECK_DISPATCH_GRACE_MS)
                .expect("sweep 1")
                .is_some()
        );
        assert!(
            db.sweep_waiting_human_check_requests("s-sw", HUMAN_CHECK_DISPATCH_GRACE_MS)
                .expect("sweep 2")
                .is_none()
        );
        let status_of = |id: &str| {
            db.with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT status FROM session_human_check_requests WHERE id = ?1",
                    [id],
                    |r| r.get::<_, String>(0),
                )?)
            })
            .expect("status")
        };
        assert_eq!(
            (
                status_of(&r_missing.id).as_str(),
                status_of(&r_ended.id).as_str(),
                status_of(&r_queued.id).as_str(),
                status_of(&r_fresh.id).as_str()
            ),
            ("failed", "failed", "waiting", "waiting")
        );
        let events: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM events WHERE session_id = 's-sw' AND type = 'session.updated'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .expect("events");
        assert_eq!(events, 1);
    }

    #[test]
    fn atomic_turn_complete_and_checklist_publish_guards_mismatch_skip_and_db_error() {
        use crate::write_sessions::{CompactFocusDelivery, CompleteSessionTurnParams, TurnOrigin};

        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sessions (id, role, started_by, purpose, work_key, scope, provider, account_id, autonomy, status, cwd, created_at, updated_at) VALUES ('s-b1', 'worker', 'user', 'p', 'k-b1', 'write', 'claude', 'acc-1', 'standard', 'idle', '/tmp', '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .expect("seed b1 session");
        let reserve = |rid: &str| match db
            .reserve_human_check_list_request("s-b1", rid)
            .expect("reserve")
        {
            ReserveHumanCheckListOutcome::Reserved(r) => r,
            other => panic!("expected reserved, got {other:?}"),
        };
        let item = || {
            vec![NewHumanCheckItem {
                question: "원자성 확인".into(),
                how: None,
                device: None,
            }]
        };
        let ready = |rid: &str| HumanCheckTurnFinalize::Ready {
            request_row_id: rid.to_string(),
            items: item(),
            mismatch_reason: "계정이 바뀌어 확인 목록을 만들지 못했어요.".to_string(),
        };

        let r_mismatch = reserve("b1-mismatch");
        let t1 = db
            .append_session_turn_message(
                "s-b1",
                "messages",
                &json!({ "text": "check", "clientMessageId": r_mismatch.client_message_id() }),
                TurnOrigin::Owner,
            )
            .expect("start t1");
        let tid = t1["threadId"].as_str().expect("tid").to_string();
        let t1_id = t1["turnId"].as_str().expect("t1_id").to_string();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET account_id = 'acc-2' WHERE id = 's-b1'",
                [],
            )?;
            Ok(())
        })
        .expect("switch account");
        let mismatch_out = db
            .complete_session_turn_with_human_check(
                CompleteSessionTurnParams {
                    session_id: "s-b1",
                    thread_id: &tid,
                    turn_id: &t1_id,
                    assistant_text: "reply",
                    resume_token: None,
                    file_evidence: None,
                    genui_blocks: Vec::new(),
                    expected_provider: Some("claude"),
                    expected_account_id: Some(Some("acc-1")),
                },
                CompactFocusDelivery::NotDelivered,
                Some(ready(&r_mismatch.id)),
            )
            .expect("complete mismatch");
        assert_eq!(mismatch_out["ok"], json!(true));
        assert_eq!(mismatch_out["identityMatches"], json!(false));
        assert_eq!(mismatch_out["humanCheckStatus"], json!("failed"));
        assert_eq!(
            db.get_human_check_request_by_id("s-b1", &r_mismatch.id)
                .expect("req")
                .status,
            HumanCheckRequestStatus::Failed
        );
        assert_eq!(count_rows(&db, "session_human_checks", "s-b1"), 0);

        let r_skip = reserve("b1-skip");
        let t2 = db
            .append_session_turn_message(
                "s-b1",
                "messages",
                &json!({ "text": "check2", "clientMessageId": r_skip.client_message_id() }),
                TurnOrigin::Owner,
            )
            .expect("start t2");
        let t2_id = t2["turnId"].as_str().expect("t2_id").to_string();
        db.append_session_turn_message("s-b1", "interrupt", &json!({}), TurnOrigin::Owner)
            .expect("interrupt t2");
        let skip_out = db
            .complete_session_turn_with_human_check(
                CompleteSessionTurnParams {
                    session_id: "s-b1",
                    thread_id: &tid,
                    turn_id: &t2_id,
                    assistant_text: "late",
                    resume_token: None,
                    file_evidence: None,
                    genui_blocks: Vec::new(),
                    expected_provider: Some("claude"),
                    expected_account_id: Some(Some("acc-2")),
                },
                CompactFocusDelivery::NotDelivered,
                Some(ready(&r_skip.id)),
            )
            .expect("complete skipped");
        assert_eq!(skip_out["ok"], json!(false));
        assert_eq!(skip_out["skipped"], json!(true));
        assert_eq!(
            db.get_human_check_request_by_id("s-b1", &r_skip.id)
                .expect("req")
                .status,
            HumanCheckRequestStatus::Waiting
        );
        assert_eq!(count_rows(&db, "session_human_checks", "s-b1"), 0);

        let r_err = reserve("b1-err");
        let t3 = db
            .append_session_turn_message(
                "s-b1",
                "messages",
                &json!({ "text": "check3", "clientMessageId": r_err.client_message_id() }),
                TurnOrigin::Owner,
            )
            .expect("start t3");
        let t3_id = t3["turnId"].as_str().expect("t3_id").to_string();
        db.with_conn(|conn| {
            conn.execute(
                "CREATE TRIGGER trig_hc_abort BEFORE INSERT ON session_human_checks BEGIN SELECT RAISE(ABORT, 'forced_hc_error'); END",
                [],
            )?;
            Ok(())
        })
        .expect("create trigger");
        assert!(
            db.complete_session_turn_with_human_check(
                CompleteSessionTurnParams {
                    session_id: "s-b1",
                    thread_id: &tid,
                    turn_id: &t3_id,
                    assistant_text: "should-rollback",
                    resume_token: None,
                    file_evidence: None,
                    genui_blocks: Vec::new(),
                    expected_provider: Some("claude"),
                    expected_account_id: Some(Some("acc-2")),
                },
                CompactFocusDelivery::NotDelivered,
                Some(ready(&r_err.id)),
            )
            .is_err()
        );
        let (t3_status, assistant_count): (String, i64) = db
            .with_conn(|conn| {
                let st: String = conn.query_row(
                    "SELECT status FROM turns WHERE session_id = 's-b1' AND id = ?1",
                    [&t3_id],
                    |r| r.get(0),
                )?;
                let cnt: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM items WHERE session_id = 's-b1' AND turn_id = ?1 AND kind = 'assistant_message'",
                    [&t3_id],
                    |r| r.get(0),
                )?;
                Ok((st, cnt))
            })
            .expect("inspect t3");
        assert_eq!(t3_status, "running");
        assert_eq!(assistant_count, 0);
        assert_eq!(
            db.get_human_check_request_by_id("s-b1", &r_err.id)
                .expect("req")
                .status,
            HumanCheckRequestStatus::Waiting
        );
        assert_eq!(count_rows(&db, "session_human_checks", "s-b1"), 0);

        db.with_conn(|conn| {
            conn.execute("DROP TRIGGER trig_hc_abort", [])?;
            Ok(())
        })
        .expect("drop trigger");
        let ok_out = db
            .complete_session_turn_with_human_check(
                CompleteSessionTurnParams {
                    session_id: "s-b1",
                    thread_id: &tid,
                    turn_id: &t3_id,
                    assistant_text: "committed",
                    resume_token: None,
                    file_evidence: None,
                    genui_blocks: Vec::new(),
                    expected_provider: Some("claude"),
                    expected_account_id: Some(Some("acc-2")),
                },
                CompactFocusDelivery::NotDelivered,
                Some(ready(&r_err.id)),
            )
            .expect("complete ok");
        assert_eq!(ok_out["ok"], json!(true));
        assert_eq!(ok_out["identityMatches"], json!(true));
        assert_eq!(ok_out["humanCheckStatus"], json!("ready"));
        assert_eq!(
            db.get_human_check_request_by_id("s-b1", &r_err.id)
                .expect("req")
                .status,
            HumanCheckRequestStatus::Ready
        );
        assert_eq!(count_rows(&db, "session_human_checks", "s-b1"), 1);
    }

    #[test]
    fn atomic_waiting_check_prevents_retry_vs_fail_race() {
        use crate::write_sessions::TurnOrigin;
        use std::sync::{Arc, Barrier};

        let dir = TempDir(std::env::temp_dir().join(format!("af-hc-m1-{}", new_uuid())));
        let (db_path, mig) = (dir.0.join("agentflow.db"), migrations_dir());
        let db = Arc::new(DeskDb::open(&db_path, Some(&mig)).expect("open db"));
        seed_session(&db, "s-m1");

        let ReserveHumanCheckListOutcome::Reserved(r_fail_first) = db
            .reserve_human_check_list_request("s-m1", "fail-first")
            .expect("reserve fail-first")
        else {
            panic!("expected reserved");
        };
        let fail_out = db
            .fail_unsent_human_check_request("s-m1", &r_fail_first.id, "send failed")
            .expect("fail unsent");
        assert!(fail_out.changed);
        assert_eq!(fail_out.request.status, HumanCheckRequestStatus::Failed);
        assert!(matches!(
            db.append_session_turn_message(
                "s-m1",
                "messages",
                &json!({ "text": "retry", "clientMessageId": r_fail_first.client_message_id() }),
                TurnOrigin::Owner,
            ),
            Err(DbError::Conflict {
                code: ERR_NOT_WAITING,
                ..
            })
        ));
        assert!(matches!(
            db.enqueue_session_message_with_sender(
                "s-m1",
                &json!({ "text": "retry", "clientMessageId": r_fail_first.client_message_id() }),
                None,
                &[],
                None,
                None,
            ),
            Err(DbError::Conflict {
                code: ERR_NOT_WAITING,
                ..
            })
        ));
        let sent_count: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM items WHERE session_id = 's-m1' AND kind = 'user_message' AND json_extract(data, '$.clientMessageId') = ?1",
                    [r_fail_first.client_message_id()],
                    |r| r.get(0),
                )?)
            })
            .expect("count sent");
        assert_eq!(sent_count, 0);

        let ReserveHumanCheckListOutcome::Reserved(r_claim_first) = db
            .reserve_human_check_list_request("s-m1", "claim-first")
            .expect("reserve claim-first")
        else {
            panic!("expected reserved");
        };
        let first_send = db
            .append_session_turn_message(
                "s-m1",
                "messages",
                &json!({ "text": "send", "clientMessageId": r_claim_first.client_message_id() }),
                TurnOrigin::Owner,
            )
            .expect("claim send");
        assert_eq!(first_send["ok"], json!(true));
        let replay = db
            .append_session_turn_message(
                "s-m1",
                "messages",
                &json!({ "text": "send", "clientMessageId": r_claim_first.client_message_id() }),
                TurnOrigin::Owner,
            )
            .expect("duplicate replay");
        assert_eq!(replay["duplicate"], json!(true));
        let fail_after_claim = db
            .fail_unsent_human_check_request("s-m1", &r_claim_first.id, "too late")
            .expect("fail after claim");
        assert!(!fail_after_claim.changed);
        assert_eq!(
            fail_after_claim.request.status,
            HumanCheckRequestStatus::Waiting
        );

        for i in 0..20 {
            let sid = format!("s-m1-race-{i}");
            seed_session(&db, &sid);
            let ReserveHumanCheckListOutcome::Reserved(req) = db
                .reserve_human_check_list_request(&sid, "race-req")
                .expect("reserve race")
            else {
                panic!("expected reserved");
            };
            let barrier = Arc::new(Barrier::new(2));
            let (db_a, sid_a, rid_a, b_a) = (
                Arc::clone(&db),
                sid.clone(),
                req.id.clone(),
                Arc::clone(&barrier),
            );
            let (db_b, sid_b, cmid_b, b_b) = (
                Arc::clone(&db),
                sid.clone(),
                req.client_message_id(),
                Arc::clone(&barrier),
            );
            let t_fail = std::thread::spawn(move || {
                b_a.wait();
                db_a.fail_unsent_human_check_request(&sid_a, &rid_a, "attempt A failed")
            });
            let t_send = std::thread::spawn(move || {
                b_b.wait();
                db_b.append_session_turn_message(
                    &sid_b,
                    "messages",
                    &json!({ "text": "retry B", "clientMessageId": cmid_b }),
                    TurnOrigin::Owner,
                )
            });
            let fail_res = t_fail.join().expect("join fail").expect("fail result");
            let send_res = t_send.join().expect("join send");
            let status = db
                .get_human_check_request_by_id(&sid, &req.id)
                .expect("status")
                .status;
            let turns: i64 = db
                .with_conn(|conn| {
                    Ok(conn.query_row(
                        "SELECT COUNT(*) FROM turns WHERE session_id = ?1",
                        [&sid],
                        |r| r.get(0),
                    )?)
                })
                .expect("turns count");
            match send_res {
                Ok(_) => {
                    assert!(!fail_res.changed, "iter {i}: fail succeeded alongside send");
                    assert_eq!(status, HumanCheckRequestStatus::Waiting, "iter {i}");
                    assert_eq!(turns, 1, "iter {i}");
                }
                Err(DbError::Conflict {
                    code: ERR_NOT_WAITING,
                    ..
                }) => {
                    assert!(fail_res.changed, "iter {i}: send rejected without fail");
                    assert_eq!(status, HumanCheckRequestStatus::Failed, "iter {i}");
                    assert_eq!(turns, 0, "iter {i}");
                }
                Err(other) => panic!("iter {i}: unexpected send error: {other:?}"),
            }
        }
    }
}
