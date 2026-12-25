use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::migrate::{DbError, DeskDb};
use crate::models::serialize_session_record_value;
use crate::read::get_session_on_conn;
use crate::validation::truncate_utf8_chars;
use crate::write::{append_event_on_conn, new_uuid, now_iso, with_write_tx};
use crate::write_sessions::{
    RegisterArtifactParams, ensure_session_mutable, register_artifact_on_conn,
};

pub const MIN_HUMAN_CHECK_ITEMS: usize = 1;
pub const MAX_HUMAN_CHECK_ITEMS: usize = 10;
pub const MAX_HUMAN_CHECK_QUESTION_CHARS: usize = 200;
pub const MAX_HUMAN_CHECK_HOW_CHARS: usize = 200;
pub const MAX_HUMAN_CHECK_DEVICE_CHARS: usize = 64;
pub const MAX_HUMAN_CHECK_NOTE_CHARS: usize = 400;
pub const MAX_HUMAN_CHECK_ATTACHMENTS: usize = 4;
pub const MAX_HUMAN_CHECK_REQUEST_ID_CHARS: usize = 128;
pub const HUMAN_CHECK_DISPATCH_GRACE_MS: i64 = 10_000;
pub const HUMAN_CHECK_CLIENT_MESSAGE_ID_PREFIX_LIST: &str = "human-check:list:";
pub const HUMAN_CHECK_CLIENT_MESSAGE_ID_PREFIX_ASK_FIX: &str = "human-check:ask_fix:";

const MAX_HUMAN_CHECK_REASON_CHARS: usize = 500;
const SWEEP_MISSING_REASON: &str = "요청을 보내지 못해 확인 목록을 만들지 못했어요.";
const SWEEP_ENDED_REASON: &str = "답변을 받지 못해 확인 목록을 만들지 못했어요.";
const REQUEST_COLS: &str = "seq, id, session_id, kind, request_id, check_id, result_seq, \
     list_id, status, reason, created_at, updated_at, completed_at";
const ITEM_COLS: &str = "seq, id, session_id, list_id, list_seq, request_row_id, position, \
     question, how, device, created_at";
const RESULT_COLS: &str = "r.seq, r.id, r.session_id, r.check_id, r.result, r.note, \
     r.attachment_ids_json, r.commit_sha, r.code_state, r.approved_by, r.approved_by_kind, \
     r.created_at";

macro_rules! str_enum {
    ($name:ident { $($variant:ident => $lit:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            $($variant),+
        }
        impl $name {
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $lit),+
                }
            }
            pub fn parse(raw: &str) -> Option<Self> {
                match raw {
                    $($lit => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

str_enum!(HumanCheckRequestKind { List => "list", AskFix => "ask_fix" });
str_enum!(HumanCheckRequestStatus { Waiting => "waiting", Ready => "ready", Failed => "failed" });
str_enum!(HumanCheckVerdict { Matches => "matches", Differs => "differs", Skipped => "skipped" });
str_enum!(HumanCheckApprovedByKind {
    DesktopOwner => "desktop_owner",
    MobileStandard => "mobile_standard",
    SshAttach => "ssh_attach",
});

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
            HumanCheckRequestKind::List => HUMAN_CHECK_CLIENT_MESSAGE_ID_PREFIX_LIST,
            HumanCheckRequestKind::AskFix => HUMAN_CHECK_CLIENT_MESSAGE_ID_PREFIX_ASK_FIX,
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

pub fn compute_human_check_counts(items: &[HumanCheckItemView]) -> HumanCheckCounts {
    let mut counts = HumanCheckCounts {
        total: items.len(),
        ..HumanCheckCounts::default()
    };
    for view in items {
        match view.result.as_ref().map(|r| r.result) {
            None => counts.remaining += 1,
            Some(HumanCheckVerdict::Matches) => counts.matches += 1,
            Some(HumanCheckVerdict::Differs) => counts.differs += 1,
            Some(HumanCheckVerdict::Skipped) => counts.skipped += 1,
        }
    }
    counts
}

fn sql_invalid<T>(col: usize, label: &'static str, detail: String) -> rusqlite::Result<T> {
    Err(rusqlite::Error::FromSqlConversionFailure(
        col,
        Type::Text,
        Box::new(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("invalid {label}: {detail}"),
        )),
    ))
}

fn invalid(code: &'static str, msg: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code,
        message: msg.into(),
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
    let kind_raw: String = row.get(3)?;
    let Some(kind) = HumanCheckRequestKind::parse(&kind_raw) else {
        return sql_invalid(3, "request kind", kind_raw);
    };
    let status_raw: String = row.get(8)?;
    let Some(status) = HumanCheckRequestStatus::parse(&status_raw) else {
        return sql_invalid(8, "request status", status_raw);
    };
    Ok(HumanCheckRequestRecord {
        seq: row.get(0)?,
        id: row.get(1)?,
        session_id: row.get(2)?,
        kind,
        request_id: row.get(4)?,
        check_id: row.get(5)?,
        result_seq: row.get(6)?,
        list_id: row.get(7)?,
        status,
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
    let verdict_raw: String = row.get(4)?;
    let Some(result) = HumanCheckVerdict::parse(&verdict_raw) else {
        return sql_invalid(4, "verdict", verdict_raw);
    };
    let att_raw: String = row.get(6)?;
    let attachment_ids = match serde_json::from_str::<Vec<String>>(&att_raw) {
        Ok(ids) => ids,
        Err(err) => return sql_invalid(6, "attachment_ids_json", err.to_string()),
    };
    let kind_raw: String = row.get(10)?;
    let Some(approved_by_kind) = HumanCheckApprovedByKind::parse(&kind_raw) else {
        return sql_invalid(10, "approved_by_kind", kind_raw);
    };
    Ok(HumanCheckResultRecord {
        seq: row.get(0)?,
        id: row.get(1)?,
        session_id: row.get(2)?,
        check_id: row.get(3)?,
        result,
        note: row.get(5)?,
        attachment_ids,
        commit_sha: row.get(7)?,
        code_state: row.get(8)?,
        approved_by: row.get(9)?,
        approved_by_kind,
        created_at: row.get(11)?,
    })
}

fn ensure_session_exists(conn: &Connection, session_id: &str) -> Result<(), DbError> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sessions WHERE id = ?1 AND deleted_at IS NULL LIMIT 1",
            [session_id],
            |r| r.get(0),
        )
        .optional()?;
    exists.map(|_| ()).ok_or_else(|| {
        not_found(
            "session_not_found",
            &format!("Session {session_id} not found"),
        )
    })
}

fn ensure_session_writable_on_conn(conn: &Connection, session_id: &str) -> Result<(), DbError> {
    let session = ensure_session_mutable(conn, session_id)?;
    if session.archived_at.is_some() || session.status == "archived" {
        return Err(conflict(
            "session_archived",
            &format!("Session {session_id} is archived"),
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

fn normalize_request_id(raw: &str) -> Result<String, DbError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_HUMAN_CHECK_REQUEST_ID_CHARS
        || trimmed.chars().any(char::is_control)
    {
        return Err(invalid(
            "invalid_request_id",
            "요청 식별자가 올바르지 않아요",
        ));
    }
    Ok(trimmed.to_string())
}

fn normalize_opt_field(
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

fn validate_items(
    items: &[NewHumanCheckItem],
) -> Result<Vec<(String, Option<String>, Option<String>)>, DbError> {
    if !(MIN_HUMAN_CHECK_ITEMS..=MAX_HUMAN_CHECK_ITEMS).contains(&items.len()) {
        return Err(invalid(
            "invalid_human_check_items",
            "확인 항목은 1개에서 10개 사이여야 해요",
        ));
    }
    items
        .iter()
        .map(|item| {
            let q = item.question.trim();
            if q.is_empty()
                || q.contains('\0')
                || q.chars().count() > MAX_HUMAN_CHECK_QUESTION_CHARS
            {
                return Err(invalid(
                    "invalid_human_check_items",
                    "질문 항목은 1자에서 200자 사이여야 해요",
                ));
            }
            let how = normalize_opt_field(
                item.how.as_deref(),
                MAX_HUMAN_CHECK_HOW_CHARS,
                "invalid_human_check_items",
                "해 볼 것 항목은 200자 이내여야 해요",
            )?;
            let dev = normalize_opt_field(
                item.device.as_deref(),
                MAX_HUMAN_CHECK_DEVICE_CHARS,
                "invalid_human_check_items",
                "기기 항목은 64자 이내여야 해요",
            )?;
            Ok((q.to_string(), how, dev))
        })
        .collect()
}

fn validate_result(
    input: &AppendHumanCheckResultInput<'_>,
) -> Result<
    (
        Option<String>,
        Vec<String>,
        Option<String>,
        Option<String>,
        String,
    ),
    DbError,
> {
    if let Some(raw) = input.note
        && (raw.contains('\r') || raw.contains('\n') || raw.contains('\0'))
    {
        return Err(invalid(
            "invalid_human_check_result",
            "메모는 한 줄로 입력해 주세요",
        ));
    }
    let note = normalize_opt_field(
        input.note,
        MAX_HUMAN_CHECK_NOTE_CHARS,
        "invalid_human_check_result",
        "메모는 400자 이내로 입력해 주세요",
    )?;
    if input.attachment_ids.len() > MAX_HUMAN_CHECK_ATTACHMENTS {
        return Err(invalid(
            "invalid_human_check_result",
            "사진은 최대 4장까지 첨부할 수 있어요",
        ));
    }
    let mut seen = HashSet::with_capacity(input.attachment_ids.len());
    let mut attachment_ids = Vec::with_capacity(input.attachment_ids.len());
    for raw_id in input.attachment_ids {
        let trimmed = raw_id.trim();
        if trimmed.is_empty() || trimmed.contains('\0') || !seen.insert(trimmed) {
            return Err(invalid(
                "invalid_human_check_result",
                "첨부 사진 식별자가 올바르지 않거나 중복됐어요",
            ));
        }
        attachment_ids.push(trimmed.to_string());
    }
    let commit_sha = normalize_opt_field(
        input.commit_sha,
        0,
        "invalid_human_check_result",
        "커밋 값이 올바르지 않아요",
    )?;
    let code_state = normalize_opt_field(
        input.code_state,
        0,
        "invalid_human_check_result",
        "코드 상태 값이 올바르지 않아요",
    )?;
    let approved_by = input.approved_by.trim();
    if approved_by.is_empty() || approved_by.contains('\0') {
        return Err(invalid(
            "invalid_human_check_result",
            "확인한 사람 정보가 비어 있어요",
        ));
    }
    Ok((
        note,
        attachment_ids,
        commit_sha,
        code_state,
        approved_by.to_string(),
    ))
}

fn require_request_by_id(
    conn: &Connection,
    session_id: &str,
    id: &str,
) -> Result<HumanCheckRequestRecord, DbError> {
    conn.query_row(&format!("SELECT {REQUEST_COLS} FROM session_human_check_requests WHERE session_id = ?1 AND id = ?2 LIMIT 1"), params![session_id, id], row_to_request)
        .optional()?
        .ok_or_else(|| not_found("human_check_request_not_found", "직접 확인 요청을 찾을 수 없어요"))
}

fn request_by_key(
    conn: &Connection,
    session_id: &str,
    kind: HumanCheckRequestKind,
    req_id: &str,
) -> Result<Option<HumanCheckRequestRecord>, DbError> {
    Ok(conn.query_row(&format!("SELECT {REQUEST_COLS} FROM session_human_check_requests WHERE session_id = ?1 AND kind = ?2 AND request_id = ?3 LIMIT 1"), params![session_id, kind.as_str(), req_id], row_to_request).optional()?)
}

fn require_item_by_id(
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

fn latest_result_for_check(
    conn: &Connection,
    session_id: &str,
    check_id: &str,
) -> Result<Option<HumanCheckResultRecord>, DbError> {
    Ok(conn.query_row(&format!("SELECT {RESULT_COLS} FROM session_human_check_results r WHERE r.session_id = ?1 AND r.check_id = ?2 ORDER BY r.seq DESC LIMIT 1"), params![session_id, check_id], row_to_result).optional()?)
}

fn load_list_by_id(
    conn: &Connection,
    session_id: &str,
    list_id: &str,
) -> Result<HumanCheckListView, DbError> {
    let mut stmt = conn.prepare(&format!("SELECT {ITEM_COLS} FROM session_human_checks WHERE session_id = ?1 AND list_id = ?2 ORDER BY position ASC"))?;
    let items: Vec<HumanCheckItemRecord> = stmt
        .query_map(params![session_id, list_id], row_to_item)?
        .collect::<Result<_, _>>()?;
    let Some(first) = items.first() else {
        return Err(not_found(
            "human_check_list_not_found",
            "직접 확인 목록을 찾을 수 없어요",
        ));
    };
    let (list_id, list_seq, request_row_id, created_at) = (
        first.list_id.clone(),
        first.list_seq,
        first.request_row_id.clone(),
        first.created_at.clone(),
    );
    let mut views = Vec::with_capacity(items.len());
    for item in items {
        let result = latest_result_for_check(conn, session_id, &item.id)?;
        views.push(HumanCheckItemView { item, result });
    }
    let counts = compute_human_check_counts(&views);
    Ok(HumanCheckListView {
        list_id,
        list_seq,
        request_row_id,
        created_at,
        counts,
        items: views,
    })
}

fn lookup_item_turn_state(
    conn: &Connection,
    session_id: &str,
    cmid: &str,
) -> Result<Option<(Option<String>, Option<String>)>, DbError> {
    Ok(conn
        .query_row(
            "SELECT t.status, t.completed_at FROM items i \
             LEFT JOIN turns t ON t.session_id = i.session_id AND t.id = i.turn_id \
             WHERE i.session_id = ?1 AND i.kind = 'user_message' \
               AND CASE WHEN json_valid(i.data) THEN json_extract(i.data, '$.clientMessageId') END = ?2 \
             ORDER BY i.rowid DESC LIMIT 1",
            params![session_id, cmid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

fn has_queued_message(conn: &Connection, session_id: &str, cmid: &str) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM queued_messages WHERE session_id = ?1 \
         AND (CASE WHEN json_valid(input) THEN json_extract(input, '$.clientMessageId') END = ?2 \
              OR CASE WHEN json_valid(input) THEN json_extract(input, '$.client_message_id') END = ?2))",
        params![session_id, cmid],
        |r| r.get(0),
    )?)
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
        self.with_conn(|conn| with_write_tx(conn, |tx| {
            ensure_session_writable_on_conn(tx, session_id)?;
            if let Some(existing) = request_by_key(tx, session_id, HumanCheckRequestKind::List, &req_id)? {
                return Ok(ReserveHumanCheckListOutcome::Existing(existing));
            }
            let (id, now) = (new_uuid(), now_iso());
            tx.execute("INSERT INTO session_human_check_requests (id, session_id, kind, request_id, status, created_at, updated_at) VALUES (?1, ?2, 'list', ?3, 'waiting', ?4, ?4)", params![id, session_id, req_id, now])?;
            Ok(ReserveHumanCheckListOutcome::Reserved(require_request_by_id(tx, session_id, &id)?))
        }))
    }

    pub fn store_human_check_list(
        &self,
        session_id: &str,
        request_row_id: &str,
        items: &[NewHumanCheckItem],
    ) -> Result<StoreHumanCheckListOutcome, DbError> {
        self.with_conn(|conn| with_write_tx(conn, |tx| {
            ensure_session_exists(tx, session_id)?;
            let existing = require_request_by_id(tx, session_id, request_row_id)?;
            if existing.kind != HumanCheckRequestKind::List {
                return Err(conflict("human_check_request_conflict", "목록 만들기 요청이 아니에요"));
            }
            match existing.status {
                HumanCheckRequestStatus::Ready => {
                    let list_id = existing.list_id.as_deref().ok_or_else(|| not_found("human_check_list_not_found", "직접 확인 목록을 찾을 수 없어요"))?;
                    return Ok(StoreHumanCheckListOutcome::AlreadyReady { list: Box::new(load_list_by_id(tx, session_id, list_id)?), request: existing });
                }
                HumanCheckRequestStatus::Failed => return Ok(StoreHumanCheckListOutcome::AlreadyFailed { request: existing }),
                HumanCheckRequestStatus::Waiting => {}
            }
            let validated = validate_items(items)?;
            let next_seq: i64 = tx.query_row("SELECT COALESCE(MAX(list_seq), 0) + 1 FROM session_human_checks WHERE session_id = ?1", [session_id], |r| r.get(0))?;
            let (list_id, now) = (new_uuid(), now_iso());
            for (pos, (question, how, device)) in validated.into_iter().enumerate() {
                tx.execute(
                    "INSERT INTO session_human_checks (id, session_id, list_id, list_seq, request_row_id, position, question, how, device, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    params![new_uuid(), session_id, list_id, next_seq, request_row_id, i64::try_from(pos).map_err(|_| invalid("invalid_human_check_items", "확인 항목 개수가 올바르지 않아요"))?, question, how, device, now],
                )?;
            }
            tx.execute("UPDATE session_human_check_requests SET status = 'ready', list_id = ?3, reason = NULL, updated_at = ?4, completed_at = ?4 WHERE session_id = ?1 AND id = ?2 AND status = 'waiting'", params![session_id, request_row_id, list_id, now])?;
            let request = require_request_by_id(tx, session_id, request_row_id)?;
            let list = Box::new(load_list_by_id(tx, session_id, &list_id)?);
            let event_seq = emit_session_updated(tx, session_id)?;
            Ok(StoreHumanCheckListOutcome::Stored { request, list, event_seq })
        }))
    }

    pub fn fail_human_check_request(
        &self,
        session_id: &str,
        request_row_id: &str,
        reason: &str,
    ) -> Result<HumanCheckRequestUpdate, DbError> {
        let trimmed = reason.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return Err(invalid(
                "invalid_human_check_reason",
                "실패 이유가 비어 있거나 올바르지 않아요",
            ));
        }
        let reason_text = truncate_utf8_chars(trimmed, MAX_HUMAN_CHECK_REASON_CHARS);
        self.with_conn(|conn| with_write_tx(conn, |tx| {
            ensure_session_exists(tx, session_id)?;
            let existing = require_request_by_id(tx, session_id, request_row_id)?;
            if existing.status != HumanCheckRequestStatus::Waiting {
                return Ok(HumanCheckRequestUpdate { request: existing, changed: false, event_seq: None });
            }
            let now = now_iso();
            tx.execute("UPDATE session_human_check_requests SET status = 'failed', reason = ?3, updated_at = ?4, completed_at = ?4 WHERE session_id = ?1 AND id = ?2 AND status = 'waiting'", params![session_id, request_row_id, reason_text, now])?;
            let request = require_request_by_id(tx, session_id, request_row_id)?;
            let event_seq = (request.kind == HumanCheckRequestKind::List).then(|| emit_session_updated(tx, session_id)).transpose()?;
            Ok(HumanCheckRequestUpdate { request, changed: true, event_seq })
        }))
    }

    pub fn sweep_waiting_human_check_requests(
        &self,
        session_id: &str,
        grace_ms: i64,
    ) -> Result<Option<i64>, DbError> {
        let now = Utc::now();
        let now_str = now.to_rfc3339();
        self.with_conn(|conn| with_write_tx(conn, |tx| {
            ensure_session_exists(tx, session_id)?;
            let mut stmt = tx.prepare("SELECT id, created_at FROM session_human_check_requests WHERE session_id = ?1 AND kind = 'list' AND status = 'waiting' ORDER BY seq ASC")?;
            let waiting: Vec<(String, String)> = stmt.query_map([session_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
            drop(stmt);
            let mut changed = 0usize;
            for (id, created_at) in waiting {
                let cmid = format!("{HUMAN_CHECK_CLIENT_MESSAGE_ID_PREFIX_LIST}{id}");
                let reason = match lookup_item_turn_state(tx, session_id, &cmid)? {
                    Some((status, completed_at)) => {
                        let active = completed_at.is_none()
                            && status.as_deref().is_some_and(|st| matches!(st.to_ascii_lowercase().as_str(), "queued" | "starting" | "running" | "waiting"));
                        if active { continue; }
                        SWEEP_ENDED_REASON
                    }
                    None => {
                        if has_queued_message(tx, session_id, &cmid)? { continue; }
                        let fresh = DateTime::parse_from_rfc3339(&created_at)
                            .is_ok_and(|ts| now.signed_duration_since(ts.with_timezone(&Utc)).num_milliseconds() < grace_ms);
                        if fresh { continue; }
                        SWEEP_MISSING_REASON
                    }
                };
                changed += tx.execute("UPDATE session_human_check_requests SET status = 'failed', reason = ?3, updated_at = ?4, completed_at = ?4 WHERE session_id = ?1 AND id = ?2 AND status = 'waiting'", params![session_id, id, reason, now_str])?;
            }
            if changed > 0 { Ok(Some(emit_session_updated(tx, session_id)?)) } else { Ok(None) }
        }))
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
                "invalid_human_check_result",
                "첨부 사진의 대화 정보가 올바르지 않아요",
            ));
        }
        let att_json = serde_json::to_string(&attachment_ids).map_err(DbError::Json)?;
        self.with_conn(|conn| with_write_tx(conn, |tx| {
            ensure_session_writable_on_conn(tx, input.session_id)?;
            require_item_by_id(tx, input.session_id, input.check_id)?;
            for artifact in artifacts {
                register_artifact_on_conn(tx, artifact)?;
                let matched: Option<i64> = tx.query_row("SELECT 1 FROM artifacts WHERE id = ?1 AND session_id = ?2 LIMIT 1", params![artifact.id, input.session_id], |r| r.get(0)).optional()?;
                if matched.is_none() {
                    return Err(conflict("human_check_request_conflict", "첨부 사진 식별자가 다른 대화와 충돌해요"));
                }
            }
            let (id, now) = (new_uuid(), now_iso());
            tx.execute(
                "INSERT INTO session_human_check_results (id, session_id, check_id, result, note, attachment_ids_json, commit_sha, code_state, approved_by, approved_by_kind, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![id, input.session_id, input.check_id, input.result.as_str(), note, att_json, commit_sha, code_state, approved_by, input.approved_by_kind.as_str(), now],
            )?;
            let seq = tx.last_insert_rowid();
            let event_seq = emit_session_updated(tx, input.session_id)?;
            Ok(AppendHumanCheckResultOutcome {
                result: HumanCheckResultRecord { seq, id, session_id: input.session_id.to_string(), check_id: input.check_id.to_string(), result: input.result, note, attachment_ids, commit_sha, code_state, approved_by, approved_by_kind: input.approved_by_kind, created_at: now },
                event_seq,
            })
        }))
    }

    pub fn reserve_human_check_ask_fix(
        &self,
        session_id: &str,
        check_id: &str,
        request_id: &str,
    ) -> Result<ReserveHumanCheckAskFixOutcome, DbError> {
        let req_id = normalize_request_id(request_id)?;
        self.with_conn(|conn| with_write_tx(conn, |tx| {
            ensure_session_writable_on_conn(tx, session_id)?;
            if let Some(existing) = request_by_key(tx, session_id, HumanCheckRequestKind::AskFix, &req_id)? {
                if existing.check_id.as_deref() != Some(check_id) {
                    return Err(conflict("human_check_request_conflict", "같은 요청 식별자를 다른 확인 항목에 쓸 수 없어요"));
                }
                return Ok(ReserveHumanCheckAskFixOutcome::Existing(existing));
            }
            let check = require_item_by_id(tx, session_id, check_id)?;
            let Some(result) = latest_result_for_check(tx, session_id, check_id)?.filter(|r| r.result == HumanCheckVerdict::Differs) else {
                return Err(conflict("check_not_differs", "가장 새 확인 결과가 다를 때만 다시 시킬 수 있어요"));
            };
            let (id, now) = (new_uuid(), now_iso());
            tx.execute("INSERT INTO session_human_check_requests (id, session_id, kind, request_id, check_id, result_seq, status, created_at, updated_at) VALUES (?1, ?2, 'ask_fix', ?3, ?4, ?5, 'waiting', ?6, ?6)", params![id, session_id, req_id, check_id, result.seq, now])?;
            Ok(ReserveHumanCheckAskFixOutcome::Reserved { request: require_request_by_id(tx, session_id, &id)?, check: Box::new(check), result: Box::new(result) })
        }))
    }

    pub fn complete_human_check_ask_fix(
        &self,
        session_id: &str,
        request_row_id: &str,
    ) -> Result<HumanCheckRequestUpdate, DbError> {
        self.with_conn(|conn| with_write_tx(conn, |tx| {
            ensure_session_exists(tx, session_id)?;
            let existing = require_request_by_id(tx, session_id, request_row_id)?;
            if existing.kind != HumanCheckRequestKind::AskFix {
                return Err(conflict("human_check_request_conflict", "다시 시키기 요청이 아니에요"));
            }
            if existing.status != HumanCheckRequestStatus::Waiting {
                return Ok(HumanCheckRequestUpdate { request: existing, changed: false, event_seq: None });
            }
            tx.execute("UPDATE session_human_check_requests SET status = 'ready', reason = NULL, updated_at = ?3, completed_at = ?3 WHERE session_id = ?1 AND id = ?2 AND status = 'waiting'", params![session_id, request_row_id, now_iso()])?;
            Ok(HumanCheckRequestUpdate { request: require_request_by_id(tx, session_id, request_row_id)?, changed: true, event_seq: None })
        }))
    }

    pub fn get_human_checks(&self, session_id: &str) -> Result<HumanCheckStateRecord, DbError> {
        self.with_conn(|conn| {
            ensure_session_exists(conn, session_id)?;
            let last_request = conn.query_row(&format!("SELECT {REQUEST_COLS} FROM session_human_check_requests WHERE session_id = ?1 AND kind = 'list' ORDER BY seq DESC LIMIT 1"), [session_id], row_to_request).optional()?;
            let mut rstmt = conn.prepare(&format!("SELECT {RESULT_COLS} FROM session_human_check_results r INNER JOIN (SELECT check_id, MAX(seq) AS max_seq FROM session_human_check_results WHERE session_id = ?1 GROUP BY check_id) latest ON latest.check_id = r.check_id AND latest.max_seq = r.seq WHERE r.session_id = ?1"))?;
            let mut latest: HashMap<String, HumanCheckResultRecord> = rstmt.query_map([session_id], row_to_result)?.map(|r| { let res = r?; Ok((res.check_id.clone(), res)) }).collect::<Result<_, rusqlite::Error>>()?;
            let mut istmt = conn.prepare(&format!("SELECT {ITEM_COLS} FROM session_human_checks WHERE session_id = ?1 ORDER BY list_seq DESC, position ASC"))?;
            let items: Vec<HumanCheckItemRecord> = istmt.query_map([session_id], row_to_item)?.collect::<Result<_, _>>()?;
            let mut lists: Vec<HumanCheckListView> = Vec::new();
            for item in items {
                let result = latest.remove(&item.id);
                let list_seq = item.list_seq;
                let view = HumanCheckItemView { item, result };
                if let Some(cur) = lists.last_mut().filter(|l| l.list_seq == list_seq) {
                    cur.items.push(view);
                } else {
                    lists.push(HumanCheckListView { list_id: view.item.list_id.clone(), list_seq, request_row_id: view.item.request_row_id.clone(), created_at: view.item.created_at.clone(), counts: HumanCheckCounts::default(), items: vec![view] });
                }
            }
            for list in &mut lists {
                list.counts = compute_human_check_counts(&list.items);
            }
            Ok(HumanCheckStateRecord { last_request, lists })
        })
    }

    pub fn get_human_check_item(
        &self,
        session_id: &str,
        check_id: &str,
    ) -> Result<HumanCheckItemView, DbError> {
        self.with_conn(|conn| {
            ensure_session_exists(conn, session_id)?;
            Ok(HumanCheckItemView {
                item: require_item_by_id(conn, session_id, check_id)?,
                result: latest_result_for_check(conn, session_id, check_id)?,
            })
        })
    }

    pub fn list_human_check_results(
        &self,
        session_id: &str,
        check_id: &str,
    ) -> Result<Vec<HumanCheckResultRecord>, DbError> {
        self.with_conn(|conn| {
            ensure_session_exists(conn, session_id)?;
            require_item_by_id(conn, session_id, check_id)?;
            let mut stmt = conn.prepare(&format!("SELECT {RESULT_COLS} FROM session_human_check_results r WHERE r.session_id = ?1 AND r.check_id = ?2 ORDER BY r.seq DESC"))?;
            Ok(stmt.query_map(params![session_id, check_id], row_to_result)?.collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub fn find_waiting_human_check_list_request_by_turn(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<Option<HumanCheckRequestRecord>, DbError> {
        self.with_conn(|conn| Ok(conn.query_row(
            &format!("SELECT {REQUEST_COLS} FROM session_human_check_requests WHERE session_id = ?1 AND kind = 'list' AND status = 'waiting' AND EXISTS (SELECT 1 FROM items i WHERE i.session_id = ?1 AND i.turn_id = ?2 AND i.kind = 'user_message' AND CASE WHEN json_valid(i.data) THEN json_extract(i.data, '$.clientMessageId') END = (?3 || session_human_check_requests.id)) ORDER BY seq DESC LIMIT 1"),
            params![session_id, turn_id, HUMAN_CHECK_CLIENT_MESSAGE_ID_PREFIX_LIST],
            row_to_request,
        ).optional()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_purge::purge_session_batch_on_conn;
    use crate::test_support::migrations_dir;

    fn seed_session(db: &DeskDb, sid: &str) {
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sessions (id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at) VALUES (?1, 'worker', 'user', 'p', ?2, 'write', 'prov', 'standard', 'idle', '/tmp', '2026-12-25T00:00:00Z', '2026-12-25T00:00:00Z')",
                params![sid, format!("k-{sid}")],
            )?;
            Ok(())
        }).expect("seed session");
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

    #[test]
    fn append_only_results_restart_dedup_and_session_purge() {
        let dir = std::env::temp_dir().join(format!("af-hc-db-{}", new_uuid()));
        let db_path = dir.join("agentflow.db");
        let mig = migrations_dir();
        let db = DeskDb::open(&db_path, Some(&mig)).expect("open db");
        seed_session(&db, "s-hc");
        let req = match db
            .reserve_human_check_list_request("s-hc", "req-1")
            .expect("reserve")
        {
            ReserveHumanCheckListOutcome::Reserved(r) => r,
            other => panic!("expected reserved, got {other:?}"),
        };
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
        let list = match db
            .store_human_check_list("s-hc", &req.id, &items)
            .expect("store")
        {
            StoreHumanCheckListOutcome::Stored { list, .. } => list,
            other => panic!("expected stored, got {other:?}"),
        };
        let (c0, c1) = (list.items[0].item.id.clone(), list.items[1].item.id.clone());
        let art = RegisterArtifactParams {
            id: "art-1",
            kind: "image",
            name: "a.png",
            media_type: "image/png",
            rel_path: "chat-attachments/a.png",
            size_bytes: 10,
            sha256: None,
            project_id: None,
            session_id: Some("s-hc"),
        };
        let att_ids = vec!["art-1".to_string()];
        assert!(
            db.append_human_check_result_with_artifacts(
                &AppendHumanCheckResultInput {
                    session_id: "s-hc",
                    check_id: "missing",
                    result: HumanCheckVerdict::Differs,
                    note: None,
                    attachment_ids: &att_ids,
                    commit_sha: None,
                    code_state: None,
                    approved_by: "local-human",
                    approved_by_kind: HumanCheckApprovedByKind::DesktopOwner
                },
                &[art]
            )
            .is_err()
        );
        assert_eq!(count_rows(&db, "artifacts", "s-hc"), 0);
        let art = RegisterArtifactParams {
            id: "art-1",
            kind: "image",
            name: "a.png",
            media_type: "image/png",
            rel_path: "chat-attachments/a.png",
            size_bytes: 10,
            sha256: None,
            project_id: None,
            session_id: Some("s-hc"),
        };
        db.append_human_check_result_with_artifacts(
            &AppendHumanCheckResultInput {
                session_id: "s-hc",
                check_id: &c0,
                result: HumanCheckVerdict::Matches,
                note: Some("처음"),
                attachment_ids: &[],
                commit_sha: Some("c1"),
                code_state: Some("s1"),
                approved_by: "local-human",
                approved_by_kind: HumanCheckApprovedByKind::DesktopOwner,
            },
            &[],
        )
        .expect("append matches");
        assert!(matches!(
            db.reserve_human_check_ask_fix("s-hc", &c0, "fix-bad"),
            Err(DbError::Conflict {
                code: "check_not_differs",
                ..
            })
        ));
        db.append_human_check_result_with_artifacts(
            &AppendHumanCheckResultInput {
                session_id: "s-hc",
                check_id: &c0,
                result: HumanCheckVerdict::Differs,
                note: Some("깨짐"),
                attachment_ids: &att_ids,
                commit_sha: Some("c1"),
                code_state: Some("s1"),
                approved_by: "phone",
                approved_by_kind: HumanCheckApprovedByKind::MobileStandard,
            },
            &[art],
        )
        .expect("append differs");
        let fix = match db
            .reserve_human_check_ask_fix("s-hc", &c0, "fix-1")
            .expect("reserve fix")
        {
            ReserveHumanCheckAskFixOutcome::Reserved { request, .. } => request,
            other => panic!("expected reserved, got {other:?}"),
        };
        assert!(
            db.complete_human_check_ask_fix("s-hc", &fix.id)
                .expect("complete fix")
                .changed
        );
        db.append_human_check_result_with_artifacts(
            &AppendHumanCheckResultInput {
                session_id: "s-hc",
                check_id: &c1,
                result: HumanCheckVerdict::Skipped,
                note: None,
                attachment_ids: &[],
                commit_sha: None,
                code_state: None,
                approved_by: "ssh",
                approved_by_kind: HumanCheckApprovedByKind::SshAttach,
            },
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
                .reserve_human_check_ask_fix("s-hc", &c0, "fix-1")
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
        drop(reopened);
        let _ = std::fs::remove_dir_all(&dir);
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
            conn.execute("UPDATE session_human_check_requests SET created_at = '2020-01-01T00:00:00Z' WHERE id = ?1", [&r_missing.id])?;
            conn.execute("INSERT INTO threads (session_id, id, created_at) VALUES ('s-sw', 'th', 't')", [])?;
            conn.execute("INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at) VALUES ('s-sw', 't-end', 'th', 'completed', 't', 't')", [])?;
            conn.execute("INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES ('s-sw', 'i-end', 'th', 't-end', 0, 'user_message', 'completed', ?1, 't', 't')", [json!({ "clientMessageId": r_ended.client_message_id() }).to_string()])?;
            conn.execute("INSERT INTO queued_messages (id, session_id, input, created_at) VALUES ('qm', 's-sw', ?1, 't')", [json!({ "clientMessageId": r_queued.client_message_id() }).to_string()])?;
            Ok(())
        }).expect("seed sweep fixtures");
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
        assert_eq!(status_of(&r_missing.id), "failed");
        assert_eq!(status_of(&r_ended.id), "failed");
        assert_eq!(status_of(&r_queued.id), "waiting");
        assert_eq!(status_of(&r_fresh.id), "waiting");
        let events: i64 = db.with_conn(|conn| Ok(conn.query_row("SELECT COUNT(*) FROM events WHERE session_id = 's-sw' AND type = 'session.updated'", [], |r| r.get(0))?)).expect("events");
        assert_eq!(events, 1);
    }
}
