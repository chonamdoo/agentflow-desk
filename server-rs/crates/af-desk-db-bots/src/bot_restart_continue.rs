use af_desk_db_core::{
    BotMessagePhase, DbError, append_event_on_conn, estop_epoch_on_conn, has_table,
    is_estop_on_conn, new_uuid, now_millis, with_write_tx,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::GetInboxItemFn;
use crate::read_bots::stored_provider_preference_on_conn;
use crate::write_bots::{
    ScheduleUpdatedEvent, append_bot_run_event_on_conn, append_schedule_updated_on_conn,
    finalize_linked_workflow_runs_on_conn, inspect_json_str_clean,
    load_routine_cursor_meta_on_conn, resolve_trusted_linked_workflow_run_on_conn,
};

pub const MAX_BOT_RESTART_STARTS: i64 = 3;
pub const EXTERNAL_MCP_ATTACHED_EVENT_TYPE: &str = "external_mcp_attached";
pub const EXTERNAL_EFFECT_REASON: &str = "external_effect";
pub const TURN_CANCELLED_REASON: &str = "turn_cancelled";
pub const ORPHANED_ON_BOOT_REASON: &str = "orphaned_on_boot";
pub const BOOT_RECONCILE_FAILURE_CONTENT: &str = "실행 실패 · 서버 재시작으로 중단됨";
pub const USER_STOP_FAILURE_CONTENT: &str = "실행 중단 · 사용자가 멈췄습니다.";

const SIDE_EFFECT_ACTION_CLASSES: &[&str] = &[
    "write_scoped",
    "write_external",
    "send",
    "financial",
    "destructive",
    "bot_contact",
    "credential_fill",
    "af_delegate",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotRestartKind {
    BotMessage,
    RoutineRun,
}

impl BotRestartKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BotMessage => "bot_message",
            Self::RoutineRun => "routine_run",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "bot_message" => Some(Self::BotMessage),
            "routine_run" => Some(Self::RoutineRun),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotRestartContinueReason {
    WaitingForPerson,
    StartLimit,
    Stopped,
    Replaced,
    AccountChanged,
    SettingOff,
    ExternalEffect,
    PolicyDenied,
    Unavailable,
}

impl BotRestartContinueReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WaitingForPerson => "waiting_for_person",
            Self::StartLimit => "start_limit",
            Self::Stopped => "stopped",
            Self::Replaced => "replaced",
            Self::AccountChanged => "account_changed",
            Self::SettingOff => "setting_off",
            Self::ExternalEffect => "external_effect",
            Self::PolicyDenied => "policy_denied",
            Self::Unavailable => "unavailable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotRestartContinue {
    pub kind: BotRestartKind,
    pub cut_id: String,
    pub resumed_id: Option<String>,
    pub bot_id: String,
    pub conversation_id: Option<String>,
    pub routine_id: Option<String>,
    pub starts: i64,
    pub provider: String,
    pub account_id: Option<String>,
    pub estop_epoch: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotRestartContinueCheck {
    Ready,
    Held,
    Refused(BotRestartContinueReason),
    Gone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedBotMessage {
    pub new_message_id: String,
    pub conversation_id: String,
    pub bot_id: String,
    pub user_seq: i64,
    pub assistant_seq: i64,
    pub user_prompt: String,
    pub estop_epoch: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedRoutineRun {
    pub run_id: String,
    pub bot_id: String,
    pub routine_id: String,
    pub estop_epoch: i64,
    pub prompt: String,
    pub deep_drill: bool,
    pub workflow_id: Option<String>,
    pub workflow_run_id: Option<String>,
    pub initiator_kind: String,
    pub resumed_from: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoutineBootResolution {
    Done,
    PreExistingFailed,
    CancelledByWorkflow,
    ExternalEffect,
    Interrupted {
        was_precheck: bool,
        resumed_run_id: Option<String>,
    },
}

pub struct LinkedRoutineMessage {
    pub message_id: String,
    pub conversation_id: String,
    pub phase: BotMessagePhase,
    pub reason_code: Option<String>,
    pub user_prompt: String,
}

pub fn external_mcp_attached_event(server_names: &[String]) -> Value {
    json!({
        "type": EXTERNAL_MCP_ATTACHED_EVENT_TYPE,
        "mutatingRequiresApproval": true,
        "servers": server_names,
    })
}

pub fn is_external_mcp_attached_event(event: &Value) -> bool {
    event.get("type").and_then(Value::as_str) == Some(EXTERNAL_MCP_ATTACHED_EVENT_TYPE)
        && event
            .get("mutatingRequiresApproval")
            .and_then(Value::as_bool)
            == Some(true)
}

pub fn preserve_external_mcp_markers(existing_json: Option<&str>, next_events: &mut Vec<Value>) {
    let Some(raw) = existing_json.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let Ok(Value::Array(existing)) = serde_json::from_str::<Value>(raw) else {
        return;
    };
    let mut missing = Vec::new();
    for event in existing {
        if is_external_mcp_attached_event(&event) && !next_events.contains(&event) {
            missing.push(event);
        }
    }
    if !missing.is_empty() {
        let mut combined = missing;
        combined.append(next_events);
        *next_events = combined;
    }
}

pub fn tool_events_have_mutating_external_mcp(raw_json: Option<&str>) -> Result<bool, DbError> {
    let Some(raw) = raw_json.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(false);
    };
    let parsed: Value = serde_json::from_str(raw)?;
    let Some(events) = parsed.as_array() else {
        return Ok(true);
    };
    Ok(events.iter().any(is_external_mcp_attached_event))
}

pub fn has_external_effect_on_conn(
    conn: &Connection,
    bot_id: &str,
    run_id: Option<&str>,
    message_id: Option<&str>,
) -> Result<bool, DbError> {
    if has_table(conn, "bot_tool_intents")? && has_table(conn, "bot_run_steps")? {
        let classes_sql = SIDE_EFFECT_ACTION_CLASSES
            .iter()
            .map(|c| format!("'{c}'"))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT EXISTS( \
                 SELECT 1 FROM bot_tool_intents i \
                 LEFT JOIN bot_run_steps s ON s.step_id = i.step_id \
                 WHERE i.bot_id = ?1 \
                   AND ((?2 IS NOT NULL AND s.run_id = ?2) OR (?3 IS NOT NULL AND i.turn_key = ?3)) \
                   AND (COALESCE(s.side_effect, 0) = 1 OR i.action_class IN ({classes_sql})) \
             )"
        );
        let found: bool =
            conn.query_row(&sql, params![bot_id, run_id, message_id], |r| r.get(0))?;
        if found {
            return Ok(true);
        }
    }
    if has_table(conn, "direct_api_call_reservations")?
        && (message_id.is_some() || run_id.is_some())
    {
        let found: bool = conn.query_row(
            "SELECT EXISTS( \
                 SELECT 1 FROM direct_api_call_reservations \
                 WHERE bot_id = ?1 \
                   AND ((?2 IS NOT NULL AND turn_id = ?2) OR (?3 IS NOT NULL AND turn_id = ?3)) \
                   AND status <> 'RELEASED' \
             )",
            params![bot_id, message_id, run_id],
            |r| r.get(0),
        )?;
        if found {
            return Ok(true);
        }
    }
    if let Some(mid) = message_id {
        let raw_events: Option<String> = conn
            .query_row(
                "SELECT tool_events_json FROM bot_chat_messages WHERE message_id = ?1 LIMIT 1",
                [mid],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        if tool_events_have_mutating_external_mcp(raw_events.as_deref())? {
            return Ok(true);
        }
    }
    if let Some(rid) = run_id
        && has_table(conn, "outbound_send_approvals")?
        && has_table(conn, "bot_approvals")?
    {
        let sent: bool = conn.query_row(
            "SELECT EXISTS( \
                 SELECT 1 FROM outbound_send_approvals o \
                 JOIN bot_approvals a ON a.approval_id = o.approval_id \
                 WHERE a.bot_id = ?1 AND a.run_id = ?2 \
                   AND (o.executed_at IS NOT NULL OR o.effect_id IS NOT NULL OR o.status = 'executed') \
             )",
            params![bot_id, rid],
            |r| r.get(0),
        )?;
        if sent {
            return Ok(true);
        }
    }
    Ok(false)
}

fn waited_for_person_on_conn(
    conn: &Connection,
    bot_id: &str,
    run_id: Option<&str>,
    conversation_id: Option<&str>,
    prev_run_state: Option<&str>,
) -> Result<bool, DbError> {
    if matches!(
        prev_run_state,
        Some("WAITING_APPROVAL" | "WAITING_HUMAN_WALL")
    ) {
        return Ok(true);
    }
    if has_table(conn, "bot_approvals")? {
        let has_pending: bool = match (run_id, conversation_id) {
            (Some(rid), _) => conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM bot_approvals WHERE bot_id = ?1 AND run_id = ?2 AND status = 'pending')",
                params![bot_id, rid],
                |r| r.get(0),
            )?,
            (None, Some(cid)) => conn.query_row(
                "SELECT EXISTS( \
                     SELECT 1 FROM bot_approvals a \
                     WHERE a.bot_id = ?1 AND a.status = 'pending' \
                       AND EXISTS( \
                           SELECT 1 FROM bot_chat_messages m \
                           WHERE m.conversation_id = ?2 AND m.linked_approval_id = a.approval_id \
                       ) \
                 )",
                params![bot_id, cid],
                |r| r.get(0),
            )?,
            (None, None) => conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM bot_approvals WHERE bot_id = ?1 AND status = 'pending')",
                [bot_id],
                |r| r.get(0),
            )?,
        };
        if has_pending {
            return Ok(true);
        }
    }
    if has_table(conn, "bot_pending_actions")? {
        let has_waiting: bool = match (run_id, conversation_id) {
            (Some(rid), _) => conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM bot_pending_actions WHERE bot_id = ?1 AND run_id = ?2 AND status = 'waiting')",
                params![bot_id, rid],
                |r| r.get(0),
            )?,
            (None, Some(cid)) => conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM bot_pending_actions WHERE bot_id = ?1 AND conversation_id = ?2 AND status = 'waiting')",
                params![bot_id, cid],
                |r| r.get(0),
            )?,
            (None, None) => conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM bot_pending_actions WHERE bot_id = ?1 AND status = 'waiting')",
                [bot_id],
                |r| r.get(0),
            )?,
        };
        if has_waiting {
            return Ok(true);
        }
    }
    if let Some(rid) = run_id
        && has_table(conn, "outbound_send_approvals")?
        && has_table(conn, "bot_approvals")?
    {
        let pending_send: bool = conn.query_row(
            "SELECT EXISTS( \
                 SELECT 1 FROM outbound_send_approvals o \
                 JOIN bot_approvals a ON a.approval_id = o.approval_id \
                 WHERE a.bot_id = ?1 AND a.run_id = ?2 AND o.status = 'pending' \
             )",
            params![bot_id, rid],
            |r| r.get(0),
        )?;
        if pending_send {
            return Ok(true);
        }
    }
    Ok(false)
}

fn bot_is_active_on_conn(conn: &Connection, bot_id: &str) -> Result<bool, DbError> {
    let state: Option<String> = conn
        .query_row(
            "SELECT state FROM bots WHERE bot_id = ?1 LIMIT 1",
            [bot_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(state.as_deref() == Some("active"))
}

fn bot_project_paused_on_conn(conn: &Connection, bot_id: &str) -> Result<bool, DbError> {
    if !has_table(conn, "projects")? {
        return Ok(false);
    }
    let project_id: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
            [format!("bot_project_id:{bot_id}")],
            |r| r.get(0),
        )
        .optional()?;
    let Some(pid) = project_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    else {
        return Ok(false);
    };
    let paused: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?1 AND kill_switch <> 0)",
        [pid],
        |r| r.get(0),
    )?;
    Ok(paused)
}

fn bot_provider_and_account_on_conn(
    conn: &Connection,
    bot_id: &str,
) -> Result<(String, Option<String>), DbError> {
    let pref = match stored_provider_preference_on_conn(conn, bot_id)? {
        crate::read_bots::StoredProviderPreference::Valid(pref) => Some(pref),
        crate::read_bots::StoredProviderPreference::Missing
        | crate::read_bots::StoredProviderPreference::Corrupt => None,
    };
    let (binding_harness, binding_account): (Option<String>, Option<String>) = conn
        .query_row(
            "SELECT pb.harness, pb.account_id \
             FROM bots b \
             LEFT JOIN provider_bindings pb ON pb.binding_id = b.binding_id \
             WHERE b.bot_id = ?1 LIMIT 1",
            [bot_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .unwrap_or((None, None));
    let provider = pref
        .as_ref()
        .and_then(|p| p.harness.clone())
        .or(binding_harness)
        .unwrap_or_default();
    let account_id = pref
        .as_ref()
        .and_then(|p| p.account_id.clone())
        .or(binding_account);
    Ok((provider, account_id))
}

fn is_routine_active_on_conn(
    conn: &Connection,
    bot_id: &str,
    routine_id: &str,
) -> Result<bool, DbError> {
    let Some((canonical_rid, _, watch_disabled, _)) =
        load_routine_cursor_meta_on_conn(conn, bot_id, routine_id)?
    else {
        return Ok(false);
    };
    if watch_disabled {
        return Ok(false);
    }
    let paused: bool = conn
        .query_row(
            "SELECT state FROM trigger_routine_state \
             WHERE routine_id = ?1 AND (bot_id = ?2 OR bot_id IS NULL) LIMIT 1",
            params![canonical_rid, bot_id],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "paused" | "needs_you"));
    Ok(!paused)
}

fn prior_starts_for_bot_message_on_conn(
    conn: &Connection,
    message_id: &str,
) -> Result<i64, DbError> {
    if !has_table(conn, "bot_restart_continues")? {
        return Ok(0);
    }
    let starts: Option<i64> = conn
        .query_row(
            "SELECT starts FROM bot_restart_continues \
             WHERE kind = 'bot_message' AND resumed_id = ?1 LIMIT 1",
            [message_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(starts.unwrap_or(0))
}

fn prior_starts_for_routine_run_on_conn(conn: &Connection, run_id: &str) -> Result<i64, DbError> {
    if !has_table(conn, "bot_restart_continues")? {
        return Ok(0);
    }
    let starts: Option<i64> = conn
        .query_row(
            "SELECT starts FROM bot_restart_continues \
             WHERE kind = 'routine_run' AND resumed_id = ?1 LIMIT 1",
            [run_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(starts.unwrap_or(0))
}

fn conversation_is_purging_on_conn(
    conn: &Connection,
    conversation_id: &str,
) -> Result<bool, DbError> {
    if !has_table(conn, "history_purge")? {
        return Ok(false);
    }
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM history_purge WHERE kind = 'bot_conversation' AND owner_id = ?1)",
        [conversation_id],
        |r| r.get(0),
    )?)
}

fn preceding_user_message_on_conn(
    conn: &Connection,
    conversation_id: &str,
    assistant_seq: i64,
) -> Result<Option<(i64, String, Option<String>)>, DbError> {
    Ok(conn
        .query_row(
            "SELECT seq, content, client_message_id FROM bot_chat_messages \
             WHERE conversation_id = ?1 AND role = 'user' AND seq < ?2 \
             ORDER BY seq DESC LIMIT 1",
            params![conversation_id, assistant_seq],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?)
}

pub fn linked_routine_message_on_conn(
    conn: &Connection,
    bot_id: &str,
    routine_id: &str,
    run_id: &str,
) -> Result<Option<LinkedRoutineMessage>, DbError> {
    let client_msg_id = format!("routine:{routine_id}:{run_id}");
    Ok(conn
        .query_row(
            "SELECT a.message_id, a.conversation_id, a.phase, a.reason_code, u.content \
             FROM bot_chat_messages u \
             JOIN bot_chat_messages a \
               ON a.conversation_id = u.conversation_id \
              AND a.seq = u.seq + 1 \
              AND a.role = 'assistant' \
             WHERE u.bot_id = ?1 AND u.role = 'user' AND u.client_message_id = ?2 \
             LIMIT 1",
            params![bot_id, client_msg_id],
            |r| {
                let phase_raw: String = r.get(2)?;
                Ok(LinkedRoutineMessage {
                    message_id: r.get(0)?,
                    conversation_id: r.get(1)?,
                    phase: BotMessagePhase::parse(&phase_raw).unwrap_or(BotMessagePhase::Pending),
                    reason_code: r.get(3)?,
                    user_prompt: r.get(4)?,
                })
            },
        )
        .optional()?)
}

pub(crate) fn is_non_resumable_internal_message_on_conn(
    conn: &Connection,
    conversation_id: &str,
    assistant_seq: i64,
) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS( \
             SELECT 1 FROM bot_chat_messages u \
             WHERE u.conversation_id = ?1 AND u.seq = ?2 - 1 AND u.role = 'user' \
               AND ( \
                   u.client_message_id LIKE 'routine:%' \
                   OR u.client_message_id LIKE 'impr:rev:%' \
                   OR u.client_message_id LIKE 'impr:prop:%' \
                   OR u.client_message_id LIKE 'session-%' \
               ) \
         )",
        params![conversation_id, assistant_seq],
        |r| r.get(0),
    )?)
}

pub fn close_pending_for_workflow_run_on_conn(
    conn: &Connection,
    workflow_run_id: &str,
    reason: BotRestartContinueReason,
) -> Result<usize, DbError> {
    if !has_table(conn, "bot_restart_continues")? || !has_table(conn, "workflow_runs")? {
        return Ok(0);
    }
    let mut stmt = conn.prepare(
        "SELECT cut_id, resumed_id, bot_id FROM bot_restart_continues \
         WHERE kind = 'routine_run' AND state = 'pending'",
    )?;
    let candidates: Vec<(String, Option<String>, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let mut closed = 0usize;
    for (cut_id, resumed_id, bot_id) in candidates {
        let matches_cut = resolve_trusted_linked_workflow_run_on_conn(
            conn,
            &bot_id,
            &cut_id,
            &[
                "PENDING",
                "RUNNING",
                "WAITING_HANDOFF",
                "CANCELLED",
                "NEEDS_YOU",
            ],
        )?
        .is_some_and(|(wf_id, _, _, _)| wf_id == workflow_run_id);
        let matches_resumed = match resumed_id.as_deref() {
            Some(rid) => resolve_trusted_linked_workflow_run_on_conn(
                conn,
                &bot_id,
                rid,
                &[
                    "PENDING",
                    "RUNNING",
                    "WAITING_HANDOFF",
                    "CANCELLED",
                    "NEEDS_YOU",
                ],
            )?
            .is_some_and(|(wf_id, _, _, _)| wf_id == workflow_run_id),
            None => false,
        };
        if (matches_cut || matches_resumed)
            && close_pending_item_on_conn(conn, BotRestartKind::RoutineRun, &cut_id, reason)?
        {
            closed += 1;
        }
    }
    Ok(closed)
}

pub fn save_bot_turn_resume_meta_on_conn(
    conn: &Connection,
    message_id: &str,
    meta: &Value,
) -> Result<(), DbError> {
    let encoded = serde_json::to_string(meta)?;
    conn.execute(
        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![
            format!("bot_turn_resume_meta:{message_id}"),
            encoded,
            now_millis()
        ],
    )?;
    Ok(())
}

pub fn load_bot_turn_resume_meta_on_conn(
    conn: &Connection,
    message_id: &str,
) -> Result<Option<Value>, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
            [format!("bot_turn_resume_meta:{message_id}")],
            |r| r.get(0),
        )
        .optional()?;
    match raw {
        Some(text) => Ok(Some(serde_json::from_str(&text)?)),
        None => Ok(None),
    }
}

pub fn delete_bot_turn_resume_meta_on_conn(
    conn: &Connection,
    message_id: &str,
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM desk_flags WHERE key = ?1",
        [format!("bot_turn_resume_meta:{message_id}")],
    )?;
    Ok(())
}

pub fn merge_tool_events_into_cancelled_bot_message_on_conn(
    conn: &Connection,
    message_id: &str,
    tool_events: &[Value],
    spill_oversized_tool_events: crate::SpillOversizedToolEventsFn,
) -> Result<bool, DbError> {
    if tool_events.is_empty() {
        return Ok(false);
    }
    let row: Option<(String, String, Option<String>, i64)> = conn
        .query_row(
            "SELECT bot_id, conversation_id, tool_events_json, content_revision \
             FROM bot_chat_messages \
             WHERE message_id = ?1 AND role = 'assistant' \
               AND phase = 'failed' AND reason_code = ?2 \
             LIMIT 1",
            params![message_id, TURN_CANCELLED_REASON],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((bot_id, conv_id, existing_json, rev)) = row else {
        return Ok(false);
    };
    let mut merged: Vec<Value> = match existing_json
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => match serde_json::from_str::<Value>(raw)? {
            Value::Array(arr) => arr,
            _ => Vec::new(),
        },
        None => Vec::new(),
    };
    for ev in tool_events {
        if !merged.contains(ev) {
            merged.push(ev.clone());
        }
    }
    preserve_external_mcp_markers(existing_json.as_deref(), &mut merged);
    spill_oversized_tool_events(conn, "bot_chat_message", message_id, &mut merged)?;
    let encoded = serde_json::to_string(&merged)?;
    inspect_json_str_clean(&encoded)?;
    let changed = conn.execute(
        "UPDATE bot_chat_messages SET tool_events_json = ?2 \
         WHERE message_id = ?1 AND role = 'assistant' AND phase = 'failed' AND reason_code = ?3",
        params![message_id, encoded, TURN_CANCELLED_REASON],
    )?;
    if changed == 0 {
        return Ok(false);
    }
    append_event_on_conn(
        conn,
        None,
        "bot.chat.message",
        &json!({
            "botId": bot_id,
            "conversationId": conv_id,
            "messageId": message_id,
            "phase": BotMessagePhase::Failed.as_str(),
            "isFinal": BotMessagePhase::Failed.is_final(),
            "reasonCode": TURN_CANCELLED_REASON,
            "contentRevision": rev,
            "toolEvents": merged,
        }),
    )?;
    Ok(true)
}

fn close_routine_run_rows_on_conn(
    conn: &Connection,
    bot_id: &str,
    run_id: &str,
    target_state: &str,
    reason_code: &str,
    now_ms: i64,
) -> Result<bool, DbError> {
    let changed = conn.execute(
        "UPDATE bot_runs SET state = ?2, updated_at = ?3, finished_at = COALESCE(finished_at, ?3) \
         WHERE run_id = ?1 AND bot_id = ?4 AND finished_at IS NULL \
           AND state IN ('QUEUED','PRECHECK','RUNNING','WAITING_APPROVAL','WAITING_HUMAN_WALL','WAITING_DELEGATION','AWAITING_SIGNOFF')",
        params![run_id, target_state, now_ms, bot_id],
    )?;
    if changed == 0 {
        return Ok(false);
    }
    let routine_id: Option<String> = conn
        .query_row(
            "SELECT routine_id FROM bot_runs WHERE run_id = ?1 LIMIT 1",
            [run_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let step_state = if target_state == "NEEDS_YOU" {
        "failed"
    } else {
        "skipped"
    };
    conn.execute(
        "UPDATE bot_run_steps SET state = ?2, ended_at = COALESCE(ended_at, ?3) \
         WHERE run_id = ?1 AND ended_at IS NULL",
        params![run_id, step_state, now_ms],
    )?;
    finalize_linked_workflow_runs_on_conn(conn, bot_id, run_id, target_state, now_ms)?;
    conn.execute(
        "DELETE FROM desk_flags WHERE key = ?1",
        [format!("routine_run_input:{run_id}")],
    )?;
    let bot_event = if target_state == "NEEDS_YOU" {
        "bot.run.needs_you"
    } else {
        "bot.run.cancelled"
    };
    append_bot_run_event_on_conn(
        conn,
        run_id,
        bot_event,
        &json!({
            "runId": run_id,
            "botId": bot_id,
            "state": target_state,
            "reason": reason_code,
        }),
        Some(now_ms),
    )?;
    if routine_id.is_some() {
        let schedule_action = if target_state == "NEEDS_YOU" {
            "routine_run_needs_you"
        } else {
            "routine_run_failed"
        };
        append_schedule_updated_on_conn(
            conn,
            &ScheduleUpdatedEvent {
                action: schedule_action,
                bot_id: Some(bot_id),
                routine_id: routine_id.as_deref(),
                run_id: Some(run_id),
                paused: None,
                estop: None,
            },
        )?;
    }
    Ok(true)
}

fn close_waiting_queued_run_on_conn(
    conn: &Connection,
    bot_id: &str,
    routine_id: Option<&str>,
    resumed_run_id: &str,
    reason: BotRestartContinueReason,
    now_ms: i64,
    get_inbox_item: Option<GetInboxItemFn>,
) -> Result<(), DbError> {
    let next_state = match reason {
        BotRestartContinueReason::ExternalEffect => "NEEDS_YOU",
        _ => "CANCELLED",
    };
    close_routine_run_rows_on_conn(
        conn,
        bot_id,
        resumed_run_id,
        next_state,
        reason.as_str(),
        now_ms,
    )?;
    if let Some(get_inbox) = get_inbox_item
        && let Some(rid) = routine_id
        && !matches!(
            reason,
            BotRestartContinueReason::Stopped | BotRestartContinueReason::ExternalEffect
        )
    {
        crate::routine_failure_notice::notify_on_conn(
            conn,
            bot_id,
            rid,
            Some("서버가 다시 켜져서 실행이 끊겼어요."),
            get_inbox,
        )?;
    }
    Ok(())
}

fn close_matching_pending_on_conn(
    conn: &Connection,
    where_sql: &str,
    bind_values: &[&dyn rusqlite::ToSql],
    reason: BotRestartContinueReason,
    get_inbox_item: Option<GetInboxItemFn>,
) -> Result<usize, DbError> {
    if !has_table(conn, "bot_restart_continues")? {
        return Ok(0);
    }
    let now_ms = now_millis();
    let select_sql = format!(
        "SELECT kind, cut_id, resumed_id, bot_id, routine_id FROM bot_restart_continues \
         WHERE state = 'pending' AND ({where_sql})"
    );
    let mut stmt = conn.prepare(&select_sql)?;
    let rows: Vec<(String, String, Option<String>, String, Option<String>)> = stmt
        .query_map(bind_values, |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let mut closed = 0usize;
    for (kind, cut_id, resumed_id, bot_id, routine_id) in rows {
        let changed = conn.execute(
            "UPDATE bot_restart_continues SET state = 'closed', reason = ?3 \
             WHERE kind = ?1 AND cut_id = ?2 AND state = 'pending'",
            params![kind, cut_id, reason.as_str()],
        )?;
        if changed > 0 {
            closed += 1;
            if kind == BotRestartKind::RoutineRun.as_str()
                && let Some(rid) = resumed_id.as_deref()
            {
                close_waiting_queued_run_on_conn(
                    conn,
                    &bot_id,
                    routine_id.as_deref(),
                    rid,
                    reason,
                    now_ms,
                    get_inbox_item,
                )?;
            }
        }
    }
    Ok(closed)
}

pub fn close_pending_for_conversation_on_conn(
    conn: &Connection,
    conversation_id: &str,
    reason: BotRestartContinueReason,
) -> Result<usize, DbError> {
    close_matching_pending_on_conn(
        conn,
        "conversation_id = ?1",
        &[&conversation_id],
        reason,
        None,
    )
}

pub fn close_pending_for_bot_on_conn(
    conn: &Connection,
    bot_id: &str,
    reason: BotRestartContinueReason,
) -> Result<usize, DbError> {
    close_matching_pending_on_conn(conn, "bot_id = ?1", &[&bot_id], reason, None)
}

pub fn close_pending_for_routine_on_conn(
    conn: &Connection,
    bot_id: &str,
    routine_id: &str,
    reason: BotRestartContinueReason,
) -> Result<usize, DbError> {
    close_matching_pending_on_conn(
        conn,
        "kind = 'routine_run' AND bot_id = ?1 AND routine_id = ?2",
        &[&bot_id, &routine_id],
        reason,
        None,
    )
}

pub fn close_pending_for_project_on_conn(
    conn: &Connection,
    project_id: Option<&str>,
    reason: BotRestartContinueReason,
) -> Result<usize, DbError> {
    match project_id {
        None => close_all_pending_on_conn(conn, reason),
        Some(pid) => close_matching_pending_on_conn(
            conn,
            "EXISTS(SELECT 1 FROM desk_flags f WHERE f.key = 'bot_project_id:' || bot_restart_continues.bot_id AND f.value = ?1)",
            &[&pid],
            reason,
            None,
        ),
    }
}

pub fn close_all_pending_with_notice_on_conn(
    conn: &Connection,
    reason: BotRestartContinueReason,
    get_inbox_item: Option<GetInboxItemFn>,
) -> Result<usize, DbError> {
    close_matching_pending_on_conn(conn, "1 = 1", &[], reason, get_inbox_item)
}

pub fn close_all_pending_on_conn(
    conn: &Connection,
    reason: BotRestartContinueReason,
) -> Result<usize, DbError> {
    close_all_pending_with_notice_on_conn(conn, reason, None)
}

pub fn close_pending_item_with_notice_on_conn(
    conn: &Connection,
    kind: BotRestartKind,
    cut_id: &str,
    reason: BotRestartContinueReason,
    get_inbox_item: Option<GetInboxItemFn>,
) -> Result<bool, DbError> {
    if !has_table(conn, "bot_restart_continues")? {
        return Ok(false);
    }
    let row: Option<(Option<String>, String, Option<String>)> = conn
        .query_row(
            "SELECT resumed_id, bot_id, routine_id FROM bot_restart_continues \
             WHERE kind = ?1 AND cut_id = ?2 AND state = 'pending'",
            params![kind.as_str(), cut_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((resumed_id, bot_id, routine_id)) = row else {
        return Ok(false);
    };
    let changed = conn.execute(
        "UPDATE bot_restart_continues SET state = 'closed', reason = ?3 \
         WHERE kind = ?1 AND cut_id = ?2 AND state = 'pending'",
        params![kind.as_str(), cut_id, reason.as_str()],
    )?;
    if changed > 0
        && kind == BotRestartKind::RoutineRun
        && let Some(rid) = resumed_id.as_deref()
    {
        close_waiting_queued_run_on_conn(
            conn,
            &bot_id,
            routine_id.as_deref(),
            rid,
            reason,
            now_millis(),
            get_inbox_item,
        )?;
    }
    Ok(changed > 0)
}

pub fn close_pending_item_on_conn(
    conn: &Connection,
    kind: BotRestartKind,
    cut_id: &str,
    reason: BotRestartContinueReason,
) -> Result<bool, DbError> {
    close_pending_item_with_notice_on_conn(conn, kind, cut_id, reason, None)
}

pub fn close_open_bot_messages_on_estop_on_conn(conn: &Connection) -> Result<usize, DbError> {
    let mut stmt = conn.prepare(
        "SELECT bot_id, conversation_id, message_id FROM bot_chat_messages \
         WHERE role = 'assistant' AND phase NOT IN ('done', 'failed')",
    )?;
    let open: Vec<(String, String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let mut count = 0usize;
    for (bot_id, conv_id, msg_id) in open {
        let updated: Option<(i64, String)> = conn
            .query_row(
                "UPDATE bot_chat_messages \
                 SET content = CASE phase WHEN 'pending' THEN ?2 ELSE content END, \
                     phase = 'failed', \
                     reason_code = ?3, \
                     content_revision = content_revision + 1 \
                 WHERE message_id = ?1 AND role = 'assistant' AND phase NOT IN ('done', 'failed') \
                 RETURNING content_revision, content",
                params![msg_id, USER_STOP_FAILURE_CONTENT, TURN_CANCELLED_REASON],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((rev, content)) = updated {
            count += 1;
            let _ = delete_bot_turn_resume_meta_on_conn(conn, &msg_id);
            append_event_on_conn(
                conn,
                None,
                "bot.chat.message",
                &json!({
                    "botId": bot_id,
                    "conversationId": conv_id,
                    "messageId": msg_id,
                    "phase": BotMessagePhase::Failed.as_str(),
                    "isFinal": BotMessagePhase::Failed.is_final(),
                    "reasonCode": TURN_CANCELLED_REASON,
                    "contentRevision": rev,
                    "content": content,
                }),
            )?;
        }
    }
    let _ = close_all_pending_on_conn(conn, BotRestartContinueReason::Stopped)?;
    Ok(count)
}

pub fn stop_open_bot_conversation_turns_on_conn(
    conn: &Connection,
    bot_id: &str,
    conversation_id: &str,
    now_ms: i64,
) -> Result<usize, DbError> {
    let mut stmt = conn.prepare(
        "SELECT message_id, seq FROM bot_chat_messages \
         WHERE bot_id = ?1 AND conversation_id = ?2 AND role = 'assistant' \
           AND phase NOT IN ('done', 'failed')",
    )?;
    let open: Vec<(String, i64)> = stmt
        .query_map(params![bot_id, conversation_id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let mut count = 0usize;
    for (msg_id, seq) in open {
        let updated: Option<(i64, String)> = conn
            .query_row(
                "UPDATE bot_chat_messages \
                 SET content = CASE phase WHEN 'pending' THEN ?2 ELSE content END, \
                     phase = 'failed', \
                     reason_code = ?3, \
                     content_revision = content_revision + 1 \
                 WHERE message_id = ?1 AND phase NOT IN ('done', 'failed') \
                 RETURNING content_revision, content",
                params![msg_id, USER_STOP_FAILURE_CONTENT, TURN_CANCELLED_REASON],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((rev, content)) = updated {
            count += 1;
            let _ = delete_bot_turn_resume_meta_on_conn(conn, &msg_id);
            append_event_on_conn(
                conn,
                None,
                "bot.chat.message",
                &json!({
                    "botId": bot_id,
                    "conversationId": conversation_id,
                    "messageId": msg_id,
                    "phase": BotMessagePhase::Failed.as_str(),
                    "isFinal": BotMessagePhase::Failed.is_final(),
                    "reasonCode": TURN_CANCELLED_REASON,
                    "contentRevision": rev,
                    "content": content,
                }),
            )?;
            let routine_client_id: Option<String> = conn
                .query_row(
                    "SELECT client_message_id FROM bot_chat_messages \
                     WHERE conversation_id = ?1 AND seq = ?2 - 1 AND role = 'user' LIMIT 1",
                    params![conversation_id, seq],
                    |r| r.get(0),
                )
                .optional()?
                .flatten();
            if let Some(cmid) = routine_client_id
                && let Some(rest) = cmid.strip_prefix("routine:")
                && let Some((_, run_id)) = rest.rsplit_once(':')
                && !run_id.trim().is_empty()
            {
                if close_routine_run_rows_on_conn(
                    conn,
                    bot_id,
                    run_id,
                    "CANCELLED",
                    TURN_CANCELLED_REASON,
                    now_ms,
                )? {
                    let _ = close_matching_pending_on_conn(
                        conn,
                        "kind = 'routine_run' AND (cut_id = ?1 OR resumed_id = ?1)",
                        &[&run_id],
                        BotRestartContinueReason::Stopped,
                        None,
                    )?;
                }
            }
        }
    }
    let _ = close_pending_for_conversation_on_conn(
        conn,
        conversation_id,
        BotRestartContinueReason::Stopped,
    )?;
    Ok(count)
}

pub fn record_bot_message_external_mcp_attached_on_conn(
    conn: &Connection,
    message_id: &str,
    server_names: &[String],
) -> Result<(), DbError> {
    if server_names.is_empty() {
        return Ok(());
    }
    let existing: Option<String> = conn
        .query_row(
            "SELECT tool_events_json FROM bot_chat_messages WHERE message_id = ?1 AND role = 'assistant' LIMIT 1",
            [message_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let mut events: Vec<Value> = match existing.as_deref().map(str::trim).filter(|s| !s.is_empty())
    {
        Some(raw) => match serde_json::from_str::<Value>(raw)? {
            Value::Array(arr) => arr,
            _ => Vec::new(),
        },
        None => Vec::new(),
    };
    let marker = external_mcp_attached_event(server_names);
    if !events.contains(&marker) {
        events.insert(0, marker);
    }
    let encoded = serde_json::to_string(&events)?;
    let changed = conn.execute(
        "UPDATE bot_chat_messages SET tool_events_json = ?2 WHERE message_id = ?1 AND role = 'assistant'",
        params![message_id, encoded],
    )?;
    if changed == 0 {
        return Err(DbError::NotFound {
            code: "bot_chat_message_not_found",
            message: format!("Assistant message {message_id} not found for external MCP marker"),
        });
    }
    Ok(())
}

pub fn reconcile_open_bot_messages_with_restart_on_conn(
    conn: &Connection,
    restart_enabled: bool,
) -> Result<usize, DbError> {
    let now_ms = now_millis();
    let has_table_restart = has_table(conn, "bot_restart_continues")?;
    let mut stmt = conn.prepare(
        "SELECT message_id, conversation_id, bot_id, seq, phase \
         FROM bot_chat_messages \
         WHERE role = 'assistant' AND phase NOT IN ('done', 'failed') \
         ORDER BY created_at ASC, rowid ASC",
    )?;
    let open_rows: Vec<(String, String, String, i64, String)> = stmt
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let mut changed_count = 0usize;
    for (msg_id, conv_id, bot_id, seq, _phase) in open_rows {
        let external_effect = has_external_effect_on_conn(conn, &bot_id, None, Some(&msg_id))?;
        let next_reason = if external_effect {
            EXTERNAL_EFFECT_REASON
        } else {
            ORPHANED_ON_BOOT_REASON
        };
        let changed = conn.execute(
            "UPDATE bot_chat_messages \
             SET content = CASE phase WHEN 'pending' THEN ?1 ELSE content END, \
                 phase = 'failed', \
                 reason_code = ?2, \
                 content_revision = content_revision + 1 \
             WHERE message_id = ?3 \
               AND role = 'assistant' \
               AND phase NOT IN ('done', 'failed')",
            params![BOOT_RECONCILE_FAILURE_CONTENT, next_reason, msg_id],
        )?;
        if changed == 0 {
            continue;
        }
        changed_count += 1;
        if !has_table_restart {
            continue;
        }
        if is_non_resumable_internal_message_on_conn(conn, &conv_id, seq)? {
            continue;
        }
        let user_msg = preceding_user_message_on_conn(conn, &conv_id, seq)?;
        if user_msg.is_none() {
            continue;
        }
        let already_resumed: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM bot_chat_messages WHERE resumed_from = ?1)",
            [&msg_id],
            |r| r.get(0),
        )?;
        if already_resumed {
            continue;
        }
        let binding_id: Option<String> = conn
            .query_row(
                "SELECT binding_id FROM bots WHERE bot_id = ?1 LIMIT 1",
                [&bot_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        let is_direct_api_bot = crate::read_bots::bot_references_direct_api_on_conn(
            conn,
            &bot_id,
            binding_id.as_deref(),
        )?;
        let resume_meta = load_bot_turn_resume_meta_on_conn(conn, &msg_id)?;
        let resumable_meta = resume_meta
            .as_ref()
            .is_some_and(|v| v.get("unsupported").and_then(Value::as_bool) == Some(false));
        let starts = prior_starts_for_bot_message_on_conn(conn, &msg_id)?;
        let (provider, account_id) = bot_provider_and_account_on_conn(conn, &bot_id)?;
        let estop_epoch = estop_epoch_on_conn(conn)?;
        let refusal = if external_effect {
            Some(BotRestartContinueReason::ExternalEffect)
        } else if conversation_is_purging_on_conn(conn, &conv_id)?
            || is_estop_on_conn(conn)?
            || !bot_is_active_on_conn(conn, &bot_id)?
            || bot_project_paused_on_conn(conn, &bot_id)?
        {
            Some(BotRestartContinueReason::Stopped)
        } else if waited_for_person_on_conn(conn, &bot_id, None, Some(&conv_id), None)? {
            Some(BotRestartContinueReason::WaitingForPerson)
        } else if starts >= MAX_BOT_RESTART_STARTS {
            Some(BotRestartContinueReason::StartLimit)
        } else if !restart_enabled {
            Some(BotRestartContinueReason::SettingOff)
        } else if is_direct_api_bot || !resumable_meta {
            Some(BotRestartContinueReason::Unavailable)
        } else {
            None
        };
        let (state, reason) = match refusal {
            None => ("pending", None),
            Some(r) => ("closed", Some(r.as_str())),
        };
        conn.execute(
            "INSERT OR IGNORE INTO bot_restart_continues \
             (kind, cut_id, resumed_id, bot_id, conversation_id, routine_id, state, reason, starts, provider, account_id, estop_epoch, created_at_ms) \
             VALUES ('bot_message', ?1, NULL, ?2, ?3, NULL, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                msg_id,
                bot_id,
                conv_id,
                state,
                reason,
                starts,
                provider,
                account_id,
                estop_epoch,
                now_ms
            ],
        )?;
    }
    Ok(changed_count)
}

pub(crate) struct RoutineRunBootInput<'a> {
    pub run_id: &'a str,
    pub bot_id: &'a str,
    pub routine_id: &'a str,
    pub prev_state: &'a str,
    pub restart_enabled: bool,
    pub now_ms: i64,
}

pub(crate) fn resolve_routine_run_boot_on_tx(
    tx: &Connection,
    input: &RoutineRunBootInput<'_>,
) -> Result<RoutineBootResolution, DbError> {
    let RoutineRunBootInput {
        run_id,
        bot_id,
        routine_id,
        prev_state,
        restart_enabled,
        now_ms,
    } = *input;
    let was_precheck = prev_state == "PRECHECK";
    let linked = linked_routine_message_on_conn(tx, bot_id, routine_id, run_id)?;
    let wf_cancelled = if has_table(tx, "workflow_runs")? {
        resolve_trusted_linked_workflow_run_on_conn(tx, bot_id, run_id, &["CANCELLED"])?.is_some()
    } else {
        false
    };
    if let Some(ref msg) = linked
        && msg.phase == BotMessagePhase::Done
    {
        tx.execute(
            "UPDATE bot_runs SET state = 'DONE', finished_at = ?2, updated_at = ?2 \
             WHERE run_id = ?1 AND finished_at IS NULL",
            params![run_id, now_ms],
        )?;
        cleanup_routine_boot_side_rows(tx, bot_id, run_id, now_ms)?;
        finalize_linked_workflow_runs_on_conn(tx, bot_id, run_id, "DONE", now_ms)?;
        append_schedule_updated_on_conn(
            tx,
            &ScheduleUpdatedEvent {
                action: "routine_run_done",
                bot_id: Some(bot_id),
                routine_id: Some(routine_id),
                run_id: Some(run_id),
                paused: None,
                estop: None,
            },
        )?;
        return Ok(RoutineBootResolution::Done);
    }
    if let Some(ref msg) = linked
        && msg.phase == BotMessagePhase::Failed
        && !matches!(
            msg.reason_code.as_deref(),
            Some(ORPHANED_ON_BOOT_REASON | EXTERNAL_EFFECT_REASON)
        )
    {
        tx.execute(
            "UPDATE bot_runs SET state = 'FAILED', finished_at = ?2, updated_at = ?2 \
             WHERE run_id = ?1 AND finished_at IS NULL",
            params![run_id, now_ms],
        )?;
        cleanup_routine_boot_side_rows(tx, bot_id, run_id, now_ms)?;
        finalize_linked_workflow_runs_on_conn(tx, bot_id, run_id, "FAILED", now_ms)?;
        append_schedule_updated_on_conn(
            tx,
            &ScheduleUpdatedEvent {
                action: "routine_run_failed",
                bot_id: Some(bot_id),
                routine_id: Some(routine_id),
                run_id: Some(run_id),
                paused: None,
                estop: None,
            },
        )?;
        return Ok(RoutineBootResolution::PreExistingFailed);
    }
    if wf_cancelled {
        tx.execute(
            "UPDATE bot_runs SET state = 'CANCELLED', finished_at = ?2, updated_at = ?2 \
             WHERE run_id = ?1 AND finished_at IS NULL",
            params![run_id, now_ms],
        )?;
        if let Some(ref msg) = linked
            && !msg.phase.is_final()
        {
            tx.execute(
                "UPDATE bot_chat_messages \
                 SET phase = 'failed', reason_code = ?2, content_revision = content_revision + 1 \
                 WHERE message_id = ?1 AND phase NOT IN ('done', 'failed')",
                params![msg.message_id, TURN_CANCELLED_REASON],
            )?;
        }
        cleanup_routine_boot_side_rows(tx, bot_id, run_id, now_ms)?;
        return Ok(RoutineBootResolution::CancelledByWorkflow);
    }
    let linked_msg_id = linked.as_ref().map(|m| m.message_id.as_str());
    let external_effect = has_external_effect_on_conn(tx, bot_id, Some(run_id), linked_msg_id)?;
    let has_table_restart = has_table(tx, "bot_restart_continues")?;
    if external_effect {
        tx.execute(
            "UPDATE bot_runs SET state = 'NEEDS_YOU', finished_at = ?2, updated_at = ?2 \
             WHERE run_id = ?1 AND finished_at IS NULL",
            params![run_id, now_ms],
        )?;
        if let Some(ref msg) = linked
            && !msg.phase.is_final()
        {
            tx.execute(
                "UPDATE bot_chat_messages \
                 SET content = CASE phase WHEN 'pending' THEN ?2 ELSE content END, \
                     phase = 'failed', reason_code = ?3, content_revision = content_revision + 1 \
                 WHERE message_id = ?1 AND phase NOT IN ('done', 'failed')",
                params![
                    msg.message_id,
                    BOOT_RECONCILE_FAILURE_CONTENT,
                    EXTERNAL_EFFECT_REASON
                ],
            )?;
        }
        cleanup_routine_boot_side_rows(tx, bot_id, run_id, now_ms)?;
        finalize_linked_workflow_runs_on_conn(tx, bot_id, run_id, "NEEDS_YOU", now_ms)?;
        if has_table_restart {
            let (provider, account_id) = bot_provider_and_account_on_conn(tx, bot_id)?;
            tx.execute(
                "INSERT OR IGNORE INTO bot_restart_continues \
                 (kind, cut_id, resumed_id, bot_id, conversation_id, routine_id, state, reason, starts, provider, account_id, estop_epoch, created_at_ms) \
                 VALUES ('routine_run', ?1, NULL, ?2, ?3, ?4, 'closed', 'external_effect', 0, ?5, ?6, ?7, ?8)",
                params![
                    run_id,
                    bot_id,
                    linked.as_ref().map(|m| m.conversation_id.as_str()),
                    routine_id,
                    provider,
                    account_id,
                    estop_epoch_on_conn(tx)?,
                    now_ms
                ],
            )?;
        }
        append_bot_run_event_on_conn(
            tx,
            run_id,
            "bot.run.needs_you",
            &json!({
                "runId": run_id,
                "botId": bot_id,
                "routineId": routine_id,
                "reason": EXTERNAL_EFFECT_REASON
            }),
            Some(now_ms),
        )?;
        append_schedule_updated_on_conn(
            tx,
            &ScheduleUpdatedEvent {
                action: "routine_run_needs_you",
                bot_id: Some(bot_id),
                routine_id: Some(routine_id),
                run_id: Some(run_id),
                paused: None,
                estop: None,
            },
        )?;
        return Ok(RoutineBootResolution::ExternalEffect);
    }

    let saved_input_raw: Option<String> = tx
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
            [format!("routine_run_input:{run_id}")],
            |r| r.get(0),
        )
        .optional()?;
    let run_meta: Option<(String, Option<String>, String, String, i64, i64, i64, i64)> = tx
        .query_row(
            "SELECT domain, studio_id, chain_id, root_principal, taint, authority_ceiling, policy_epoch, token_budget \
             FROM bot_runs WHERE run_id = ?1 LIMIT 1",
            [run_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            },
        )
        .optional()?;
    let starts = prior_starts_for_routine_run_on_conn(tx, run_id)?;
    let waited = waited_for_person_on_conn(
        tx,
        bot_id,
        Some(run_id),
        linked.as_ref().map(|m| m.conversation_id.as_str()),
        Some(prev_state),
    )?;
    let already_resumed: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM bot_runs WHERE resumed_from = ?1)",
        [run_id],
        |r| r.get(0),
    )?;
    let binding_id: Option<String> = tx
        .query_row(
            "SELECT binding_id FROM bots WHERE bot_id = ?1 LIMIT 1",
            [bot_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let is_direct_api_bot =
        crate::read_bots::bot_references_direct_api_on_conn(tx, bot_id, binding_id.as_deref())?;
    let parsed_saved_input: Option<Value> = saved_input_raw
        .as_deref()
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
    let resolved_prompt = parsed_saved_input
        .as_ref()
        .and_then(|v| v.get("prompt"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| {
            linked
                .as_ref()
                .map(|m| m.user_prompt.trim().to_string())
                .filter(|s| !s.is_empty())
        });
    let linked_wf_before_close = if has_table(tx, "workflow_runs")? {
        resolve_trusted_linked_workflow_run_on_conn(tx, bot_id, run_id, &["RUNNING", "PENDING"])?
    } else {
        None
    };
    let refusal = if waited {
        Some(BotRestartContinueReason::WaitingForPerson)
    } else if starts >= MAX_BOT_RESTART_STARTS {
        Some(BotRestartContinueReason::StartLimit)
    } else if is_estop_on_conn(tx)?
        || !bot_is_active_on_conn(tx, bot_id)?
        || bot_project_paused_on_conn(tx, bot_id)?
        || !is_routine_active_on_conn(tx, bot_id, routine_id)?
    {
        Some(BotRestartContinueReason::Stopped)
    } else if !restart_enabled {
        Some(BotRestartContinueReason::SettingOff)
    } else if is_direct_api_bot || resolved_prompt.is_none() {
        Some(BotRestartContinueReason::Unavailable)
    } else {
        None
    };

    tx.execute(
        "UPDATE bot_runs SET state = 'FAILED', finished_at = ?2, updated_at = ?2 \
         WHERE run_id = ?1 AND finished_at IS NULL",
        params![run_id, now_ms],
    )?;
    if let Some(ref msg) = linked
        && !msg.phase.is_final()
    {
        tx.execute(
            "UPDATE bot_chat_messages \
             SET content = CASE phase WHEN 'pending' THEN ?2 ELSE content END, \
                 phase = 'failed', reason_code = ?3, content_revision = content_revision + 1 \
             WHERE message_id = ?1 AND phase NOT IN ('done', 'failed')",
            params![
                msg.message_id,
                BOOT_RECONCILE_FAILURE_CONTENT,
                ORPHANED_ON_BOOT_REASON
            ],
        )?;
    }
    cleanup_routine_boot_side_rows(tx, bot_id, run_id, now_ms)?;
    finalize_linked_workflow_runs_on_conn(tx, bot_id, run_id, "FAILED", now_ms)?;
    let mut fail_payload = json!({
        "runId": run_id,
        "botId": bot_id,
        "routineId": routine_id,
        "reason": "interrupted_by_restart"
    });
    if was_precheck && let Some(obj) = fail_payload.as_object_mut() {
        obj.insert("precheckFailed".to_string(), json!(true));
    }
    append_bot_run_event_on_conn(tx, run_id, "bot.run.failed", &fail_payload, Some(now_ms))?;
    append_schedule_updated_on_conn(
        tx,
        &ScheduleUpdatedEvent {
            action: "routine_run_failed",
            bot_id: Some(bot_id),
            routine_id: Some(routine_id),
            run_id: Some(run_id),
            paused: None,
            estop: None,
        },
    )?;

    let mut resumed_run_id = None;
    if has_table_restart && !already_resumed {
        let (provider, account_id) = bot_provider_and_account_on_conn(tx, bot_id)?;
        let estop_epoch = estop_epoch_on_conn(tx)?;
        match refusal {
            Some(reason) => {
                tx.execute(
                    "INSERT OR IGNORE INTO bot_restart_continues \
                     (kind, cut_id, resumed_id, bot_id, conversation_id, routine_id, state, reason, starts, provider, account_id, estop_epoch, created_at_ms) \
                     VALUES ('routine_run', ?1, NULL, ?2, ?3, ?4, 'closed', ?5, ?6, ?7, ?8, ?9, ?10)",
                    params![
                        run_id,
                        bot_id,
                        linked.as_ref().map(|m| m.conversation_id.as_str()),
                        routine_id,
                        reason.as_str(),
                        starts,
                        provider,
                        account_id,
                        estop_epoch,
                        now_ms
                    ],
                )?;
            }
            None => {
                if let Some((
                    domain,
                    studio_id,
                    chain_id,
                    root_principal,
                    taint,
                    authority_ceiling,
                    policy_epoch,
                    token_budget,
                )) = run_meta
                {
                    let new_run_id = new_uuid();
                    tx.execute(
                        "INSERT INTO bot_runs \
                         (run_id, bot_id, domain, parent_run_id, chain_id, routine_id, studio_id, \
                          root_principal, taint, authority_ceiling, policy_epoch, state, \
                          consecutive_failures, token_budget, tokens_used, last_event_seq, \
                          created_at, updated_at, finished_at, resumed_from) \
                         VALUES (?1, ?2, ?3, NULL, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'QUEUED', 0, ?11, 0, 0, ?12, ?12, NULL, ?13)",
                        params![
                            new_run_id,
                            bot_id,
                            domain,
                            chain_id,
                            routine_id,
                            studio_id,
                            root_principal,
                            taint,
                            authority_ceiling,
                            policy_epoch,
                            token_budget,
                            now_ms,
                            run_id
                        ],
                    )?;
                    let mut input_payload = parsed_saved_input.unwrap_or_else(|| {
                        json!({
                            "prompt": resolved_prompt.clone().unwrap_or_default(),
                            "deepDrill": false,
                            "triggerSource": "restart_continue",
                            "initiatorKind": "owner_routine",
                        })
                    });
                    let new_wf_id = input_payload
                        .get("workflowId")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .map(ToString::to_string)
                        .or_else(|| {
                            linked_wf_before_close
                                .as_ref()
                                .map(|(_, actual_wf_id, _, _)| actual_wf_id.clone())
                        });
                    if let Some(obj) = input_payload.as_object_mut() {
                        obj.insert("resumedFrom".to_string(), json!(run_id));
                        if let Some(ref wf_id) = new_wf_id
                            && obj
                                .get("workflowId")
                                .and_then(Value::as_str)
                                .is_none_or(|s| s.trim().is_empty())
                        {
                            obj.insert("workflowId".to_string(), json!(wf_id));
                        }
                        if obj
                            .get("prompt")
                            .and_then(Value::as_str)
                            .is_none_or(|s| s.trim().is_empty())
                        {
                            obj.insert(
                                "prompt".to_string(),
                                json!(resolved_prompt.clone().unwrap_or_default()),
                            );
                        }
                    }
                    let encoded = serde_json::to_string(&input_payload)?;
                    tx.execute(
                        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                        params![format!("routine_run_input:{new_run_id}"), encoded, now_ms],
                    )?;
                    let step_id = new_uuid();
                    tx.execute(
                        "INSERT INTO bot_run_steps (step_id, run_id, seq, kind, action_class, side_effect, state) \
                         VALUES (?1, ?2, 1, 'llm_turn', 'write_external', 1, 'planned')",
                        params![step_id, new_run_id],
                    )?;
                    let mut created_wf_run_id: Option<String> = None;
                    if let Some((_, _, _, _)) = linked_wf_before_close.as_ref()
                        && let Some(wf_id) = new_wf_id.as_deref()
                    {
                        let gen_wf_run_id = new_uuid();
                        let wf_state = json!({
                            "botRunId": new_run_id,
                            "routineId": routine_id,
                            "workflowId": wf_id,
                        });
                        let wf_state_str = serde_json::to_string(&wf_state)?;
                        let wf_sha = af_desk_db_core::sha256_lower_hex(wf_state_str.as_bytes());
                        let wf_run_number =
                            crate::bot_workflows::next_workflow_run_number_on_conn(tx, wf_id)?;
                        tx.execute(
                            "INSERT INTO workflow_runs (workflow_run_id, workflow_id, definition_version, \
                             definition_sha256, bot_id, status, step_count, completed_steps, current_step_index, \
                             state_seq, state_json, state_sha256, taint, authority_ceiling, policy_epoch, created_at, updated_at, run_number) \
                             VALUES (?1, ?2, 1, ?3, ?4, 'PENDING', 1, 0, 0, 1, ?5, ?3, ?6, ?7, ?8, ?9, ?9, ?10)",
                            params![
                                gen_wf_run_id,
                                wf_id,
                                wf_sha,
                                bot_id,
                                wf_state_str,
                                taint,
                                authority_ceiling,
                                policy_epoch,
                                now_ms,
                                wf_run_number
                            ],
                        )?;
                        created_wf_run_id = Some(gen_wf_run_id);
                    }
                    let start_payload = json!({
                        "runId": new_run_id,
                        "botId": bot_id,
                        "stepId": step_id,
                        "routineId": routine_id,
                        "workflowId": new_wf_id,
                        "workflowRunId": created_wf_run_id,
                        "state": "QUEUED",
                        "resumedFrom": run_id,
                    });
                    append_bot_run_event_on_conn(
                        tx,
                        &new_run_id,
                        "bot.run.started",
                        &start_payload,
                        Some(now_ms),
                    )?;
                    tx.execute(
                        "INSERT INTO bot_restart_continues \
                         (kind, cut_id, resumed_id, bot_id, conversation_id, routine_id, state, reason, starts, provider, account_id, estop_epoch, created_at_ms) \
                         VALUES ('routine_run', ?1, ?2, ?3, ?4, ?5, 'pending', NULL, ?6, ?7, ?8, ?9, ?10)",
                        params![
                            run_id,
                            new_run_id,
                            bot_id,
                            linked.as_ref().map(|m| m.conversation_id.as_str()),
                            routine_id,
                            starts,
                            provider,
                            account_id,
                            estop_epoch,
                            now_ms
                        ],
                    )?;
                    resumed_run_id = Some(new_run_id);
                }
            }
        }
    }

    Ok(RoutineBootResolution::Interrupted {
        was_precheck,
        resumed_run_id,
    })
}

fn cleanup_routine_boot_side_rows(
    tx: &Connection,
    bot_id: &str,
    run_id: &str,
    now_ms: i64,
) -> Result<(), DbError> {
    tx.execute(
        "UPDATE bot_approvals SET status = 'void' \
         WHERE bot_id = ?1 AND run_id = ?2 AND status = 'pending'",
        params![bot_id, run_id],
    )?;
    crate::document_drafts::cancel_document_drafts_for_run_on_tx(tx, bot_id, run_id, now_ms)?;
    tx.execute(
        "DELETE FROM desk_flags WHERE key = ?1",
        params![format!("routine_run_input:{run_id}")],
    )?;
    Ok(())
}

pub fn next_bot_restart_continue_except_on_conn(
    conn: &Connection,
    skipped: &[(String, String)],
) -> Result<Option<BotRestartContinue>, DbError> {
    if !has_table(conn, "bot_restart_continues")? {
        return Ok(None);
    }
    let mut stmt = conn.prepare(
        "SELECT kind, cut_id, resumed_id, bot_id, conversation_id, routine_id, \
                starts, provider, account_id, estop_epoch \
         FROM bot_restart_continues \
         WHERE state = 'pending' \
         ORDER BY created_at_ms ASC, kind ASC, cut_id ASC",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let kind_raw: String = row.get(0)?;
        let Some(kind) = BotRestartKind::parse(&kind_raw) else {
            continue;
        };
        let cut_id: String = row.get(1)?;
        let key_kind = format!("bot:{}", kind.as_str());
        if skipped.iter().any(|(s, c)| s == &key_kind && c == &cut_id) {
            continue;
        }
        return Ok(Some(BotRestartContinue {
            kind,
            cut_id,
            resumed_id: row.get(2)?,
            bot_id: row.get(3)?,
            conversation_id: row.get(4)?,
            routine_id: row.get(5)?,
            starts: row.get(6)?,
            provider: row.get(7)?,
            account_id: row.get(8)?,
            estop_epoch: row.get(9)?,
        }));
    }
    Ok(None)
}

pub fn check_bot_restart_continue_on_conn(
    conn: &Connection,
    kind: BotRestartKind,
    cut_id: &str,
    process_clear: impl FnOnce(&Connection, &str, &str) -> Result<bool, DbError>,
) -> Result<BotRestartContinueCheck, DbError> {
    if !has_table(conn, "bot_restart_continues")? {
        return Ok(BotRestartContinueCheck::Gone);
    }
    let row: Option<(Option<String>, String, Option<String>, Option<String>, i64, String, Option<String>, i64)> = conn
        .query_row(
            "SELECT resumed_id, bot_id, conversation_id, routine_id, starts, provider, account_id, estop_epoch \
             FROM bot_restart_continues \
             WHERE kind = ?1 AND cut_id = ?2 AND state = 'pending'",
            params![kind.as_str(), cut_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            },
        )
        .optional()?;
    let Some((resumed_id, bot_id, conv_id, routine_id, starts, provider, account_id, estop_epoch)) =
        row
    else {
        return Ok(BotRestartContinueCheck::Gone);
    };
    if is_estop_on_conn(conn)?
        || estop_epoch_on_conn(conn)? != estop_epoch
        || !bot_is_active_on_conn(conn, &bot_id)?
        || bot_project_paused_on_conn(conn, &bot_id)?
    {
        return Ok(BotRestartContinueCheck::Refused(
            BotRestartContinueReason::Stopped,
        ));
    }
    if starts >= MAX_BOT_RESTART_STARTS {
        return Ok(BotRestartContinueCheck::Refused(
            BotRestartContinueReason::StartLimit,
        ));
    }
    let (live_provider, live_account) = bot_provider_and_account_on_conn(conn, &bot_id)?;
    if live_provider != provider || live_account != account_id {
        return Ok(BotRestartContinueCheck::Refused(
            BotRestartContinueReason::AccountChanged,
        ));
    }
    match kind {
        BotRestartKind::BotMessage => {
            let Some(cid) = conv_id.as_deref() else {
                return Ok(BotRestartContinueCheck::Refused(
                    BotRestartContinueReason::Unavailable,
                ));
            };
            if conversation_is_purging_on_conn(conn, cid)? {
                return Ok(BotRestartContinueCheck::Refused(
                    BotRestartContinueReason::Stopped,
                ));
            }
            let cut_meta: Option<(i64, String, Option<String>)> = conn
                .query_row(
                    "SELECT seq, phase, reason_code FROM bot_chat_messages \
                     WHERE message_id = ?1 AND role = 'assistant' LIMIT 1",
                    [cut_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((cut_seq, phase, reason_code)) = cut_meta else {
                return Ok(BotRestartContinueCheck::Gone);
            };
            if phase != BotMessagePhase::Failed.as_str()
                || reason_code.as_deref() != Some(ORPHANED_ON_BOOT_REASON)
            {
                return Ok(BotRestartContinueCheck::Refused(
                    BotRestartContinueReason::Stopped,
                ));
            }
            if is_non_resumable_internal_message_on_conn(conn, cid, cut_seq)? {
                return Ok(BotRestartContinueCheck::Refused(
                    BotRestartContinueReason::Unavailable,
                ));
            }
            let resume_meta = load_bot_turn_resume_meta_on_conn(conn, cut_id)?;
            if !resume_meta
                .as_ref()
                .is_some_and(|v| v.get("unsupported").and_then(Value::as_bool) == Some(false))
            {
                return Ok(BotRestartContinueCheck::Refused(
                    BotRestartContinueReason::Unavailable,
                ));
            }
            if has_external_effect_on_conn(conn, &bot_id, None, Some(cut_id))? {
                return Ok(BotRestartContinueCheck::Refused(
                    BotRestartContinueReason::ExternalEffect,
                ));
            }
            if waited_for_person_on_conn(conn, &bot_id, None, Some(cid), None)? {
                return Ok(BotRestartContinueCheck::Refused(
                    BotRestartContinueReason::WaitingForPerson,
                ));
            }
            let newer_exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM bot_chat_messages WHERE conversation_id = ?1 AND seq > ?2)",
                params![cid, cut_seq],
                |r| r.get(0),
            )?;
            let already_resumed: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM bot_chat_messages WHERE resumed_from = ?1)",
                [cut_id],
                |r| r.get(0),
            )?;
            if newer_exists || already_resumed {
                return Ok(BotRestartContinueCheck::Refused(
                    BotRestartContinueReason::Replaced,
                ));
            }
            if !process_clear(conn, cid, cut_id)? {
                return Ok(BotRestartContinueCheck::Held);
            }
            Ok(BotRestartContinueCheck::Ready)
        }
        BotRestartKind::RoutineRun => {
            let Some(rid) = routine_id.as_deref() else {
                return Ok(BotRestartContinueCheck::Refused(
                    BotRestartContinueReason::Unavailable,
                ));
            };
            if !is_routine_active_on_conn(conn, &bot_id, rid)? {
                return Ok(BotRestartContinueCheck::Refused(
                    BotRestartContinueReason::Stopped,
                ));
            }
            let Some(new_run_id) = resumed_id.as_deref() else {
                return Ok(BotRestartContinueCheck::Gone);
            };
            let queued: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM bot_runs WHERE run_id = ?1 AND state = 'QUEUED' AND finished_at IS NULL)",
                [new_run_id],
                |r| r.get(0),
            )?;
            if !queued {
                return Ok(BotRestartContinueCheck::Gone);
            }
            let other_active: bool = conn.query_row(
                "SELECT EXISTS( \
                     SELECT 1 FROM bot_runs \
                     WHERE bot_id = ?1 AND routine_id = ?2 AND run_id <> ?3 \
                       AND finished_at IS NULL \
                       AND state IN ('PRECHECK', 'RUNNING', 'WAITING_APPROVAL', 'WAITING_HUMAN_WALL', 'WAITING_DELEGATION', 'AWAITING_SIGNOFF') \
                 )",
                params![bot_id, rid, new_run_id],
                |r| r.get(0),
            )?;
            if other_active {
                return Ok(BotRestartContinueCheck::Refused(
                    BotRestartContinueReason::Replaced,
                ));
            }
            if has_table(conn, "workflow_runs")? {
                let cut_cancelled = resolve_trusted_linked_workflow_run_on_conn(
                    conn,
                    &bot_id,
                    cut_id,
                    &["CANCELLED"],
                )?
                .is_some();
                let new_cancelled = resolve_trusted_linked_workflow_run_on_conn(
                    conn,
                    &bot_id,
                    new_run_id,
                    &["CANCELLED"],
                )?
                .is_some();
                if cut_cancelled || new_cancelled {
                    return Ok(BotRestartContinueCheck::Refused(
                        BotRestartContinueReason::Stopped,
                    ));
                }
            }
            let linked = linked_routine_message_on_conn(conn, &bot_id, rid, cut_id)?;
            let linked_msg_id = linked.as_ref().map(|m| m.message_id.as_str());
            if has_external_effect_on_conn(conn, &bot_id, Some(cut_id), linked_msg_id)? {
                return Ok(BotRestartContinueCheck::Refused(
                    BotRestartContinueReason::ExternalEffect,
                ));
            }
            if waited_for_person_on_conn(
                conn,
                &bot_id,
                Some(cut_id),
                linked.as_ref().map(|m| m.conversation_id.as_str()),
                None,
            )? {
                return Ok(BotRestartContinueCheck::Refused(
                    BotRestartContinueReason::WaitingForPerson,
                ));
            }
            if let Some(msg) = linked
                && !process_clear(conn, &msg.conversation_id, &msg.message_id)?
            {
                return Ok(BotRestartContinueCheck::Held);
            }
            Ok(BotRestartContinueCheck::Ready)
        }
    }
}

pub fn claim_bot_message_continue_on_conn(
    conn: &Connection,
    cut_id: &str,
    placeholder: &str,
    process_clear: impl FnOnce(&Connection, &str, &str) -> Result<bool, DbError>,
) -> Result<ClaimedBotMessage, DbError> {
    with_write_tx(conn, |tx| {
        match check_bot_restart_continue_on_conn(
            tx,
            BotRestartKind::BotMessage,
            cut_id,
            process_clear,
        )? {
            BotRestartContinueCheck::Ready => {}
            BotRestartContinueCheck::Held => {
                return Err(DbError::Conflict {
                    code: "previous_cli_unverified",
                    message: "Previous bot CLI process is not yet verified gone".to_string(),
                });
            }
            BotRestartContinueCheck::Refused(_) | BotRestartContinueCheck::Gone => {
                return Err(DbError::Conflict {
                    code: "restart_continue_gone",
                    message: "The cut bot message is no longer waiting to continue".to_string(),
                });
            }
        }
        let (bot_id, conv_id, estop_epoch): (String, String, i64) = tx.query_row(
            "SELECT bot_id, conversation_id, estop_epoch FROM bot_restart_continues \
             WHERE kind = 'bot_message' AND cut_id = ?1 AND state = 'pending'",
            [cut_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let cut_seq: i64 = tx.query_row(
            "SELECT seq FROM bot_chat_messages WHERE message_id = ?1 LIMIT 1",
            [cut_id],
            |r| r.get(0),
        )?;
        let Some((user_seq, user_prompt, _)) =
            preceding_user_message_on_conn(tx, &conv_id, cut_seq)?
        else {
            return Err(DbError::Conflict {
                code: "restart_continue_gone",
                message: "No user message found for cut bot message".to_string(),
            });
        };
        let next_seq: i64 = tx.query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM bot_chat_messages WHERE conversation_id = ?1",
            [&conv_id],
            |r| r.get(0),
        )?;
        let new_message_id = new_uuid();
        let now_ms = now_millis();
        tx.execute(
            "INSERT INTO bot_chat_messages \
             (message_id, conversation_id, bot_id, seq, role, content, phase, created_at, resumed_from) \
             VALUES (?1, ?2, ?3, ?4, 'assistant', ?5, ?6, ?7, ?8)",
            params![
                new_message_id,
                conv_id,
                bot_id,
                next_seq,
                placeholder,
                BotMessagePhase::Pending.as_str(),
                now_ms,
                cut_id
            ],
        )?;
        tx.execute(
            "UPDATE bot_restart_continues \
             SET state = 'started', resumed_id = ?2, starts = starts + 1 \
             WHERE kind = 'bot_message' AND cut_id = ?1 AND state = 'pending'",
            params![cut_id, new_message_id],
        )?;
        append_event_on_conn(
            tx,
            None,
            "bot.chat.message",
            &json!({
                "botId": bot_id,
                "conversationId": conv_id,
                "messageId": new_message_id,
                "phase": BotMessagePhase::Pending.as_str(),
                "isFinal": BotMessagePhase::Pending.is_final(),
                "resumedFrom": cut_id,
                "toolEvents": [],
            }),
        )?;
        Ok(ClaimedBotMessage {
            new_message_id,
            conversation_id: conv_id,
            bot_id,
            user_seq,
            assistant_seq: next_seq,
            user_prompt,
            estop_epoch,
        })
    })
}

pub fn claim_routine_run_continue_on_conn(
    conn: &Connection,
    cut_id: &str,
    process_clear: impl FnOnce(&Connection, &str, &str) -> Result<bool, DbError>,
) -> Result<ClaimedRoutineRun, DbError> {
    with_write_tx(conn, |tx| {
        match check_bot_restart_continue_on_conn(
            tx,
            BotRestartKind::RoutineRun,
            cut_id,
            process_clear,
        )? {
            BotRestartContinueCheck::Ready => {}
            BotRestartContinueCheck::Held => {
                return Err(DbError::Conflict {
                    code: "previous_cli_unverified",
                    message: "Previous routine CLI process is not yet verified gone".to_string(),
                });
            }
            BotRestartContinueCheck::Refused(_) | BotRestartContinueCheck::Gone => {
                return Err(DbError::Conflict {
                    code: "restart_continue_gone",
                    message: "The cut routine run is no longer waiting to continue".to_string(),
                });
            }
        }
        let (run_id, bot_id, routine_id, estop_epoch): (String, String, String, i64) = tx
            .query_row(
                "SELECT resumed_id, bot_id, routine_id, estop_epoch FROM bot_restart_continues \
                 WHERE kind = 'routine_run' AND cut_id = ?1 AND state = 'pending'",
                [cut_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
        let saved_input_raw: Option<String> = tx
            .query_row(
                "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                [format!("routine_run_input:{run_id}")],
                |r| r.get(0),
            )
            .optional()?;
        let saved: Value = saved_input_raw
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_else(|| json!({}));
        let prompt = saved
            .get("prompt")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let deep_drill = saved
            .get("deepDrill")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let workflow_id = saved
            .get("workflowId")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let initiator_kind = saved
            .get("initiatorKind")
            .and_then(Value::as_str)
            .unwrap_or("owner_routine")
            .to_string();
        let workflow_run_id =
            resolve_trusted_linked_workflow_run_on_conn(tx, &bot_id, &run_id, &["PENDING"])?
                .map(|(id, _, _, _)| id);
        let now_ms = now_millis();
        let changed = tx.execute(
            "UPDATE bot_runs SET state = 'RUNNING', updated_at = ?2 \
             WHERE run_id = ?1 AND state = 'QUEUED' AND finished_at IS NULL",
            params![run_id, now_ms],
        )?;
        if changed == 0 {
            return Err(DbError::Conflict {
                code: "restart_continue_gone",
                message: "Queued resumed routine run is no longer available".to_string(),
            });
        }
        tx.execute(
            "UPDATE bot_run_steps SET state = 'gated', started_at = ?2 \
             WHERE run_id = ?1 AND state = 'planned'",
            params![run_id, now_ms],
        )?;
        if let Some((wf_run_id_live, _, wf_status, wf_seq)) =
            resolve_trusted_linked_workflow_run_on_conn(tx, &bot_id, &run_id, &["PENDING"])?
        {
            tx.execute(
                "UPDATE workflow_runs SET status = 'RUNNING', state_seq = state_seq + 1, updated_at = ?5 \
                 WHERE workflow_run_id = ?1 AND bot_id = ?2 AND status = ?3 AND state_seq = ?4",
                params![wf_run_id_live, bot_id, wf_status, wf_seq, now_ms],
            )?;
        }
        tx.execute(
            "UPDATE bot_restart_continues \
             SET state = 'started', starts = starts + 1 \
             WHERE kind = 'routine_run' AND cut_id = ?1 AND state = 'pending'",
            [cut_id],
        )?;
        append_schedule_updated_on_conn(
            tx,
            &ScheduleUpdatedEvent {
                action: "routine_run_started",
                bot_id: Some(&bot_id),
                routine_id: Some(&routine_id),
                run_id: Some(&run_id),
                paused: None,
                estop: None,
            },
        )?;
        Ok(ClaimedRoutineRun {
            run_id,
            bot_id,
            routine_id,
            estop_epoch,
            prompt,
            deep_drill,
            workflow_id,
            workflow_run_id,
            initiator_kind,
            resumed_from: cut_id.to_string(),
        })
    })
}
