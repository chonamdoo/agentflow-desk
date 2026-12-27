use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::GetInboxItemFn;
use crate::read_bots::get_bot_on_conn;
use crate::write_bots::load_routine_cursor_meta_on_conn;
use af_desk_db_core::DbError;
use af_desk_db_core::{append_event_on_conn, now_iso, now_millis};

const FAILURES_BEFORE_NOTICE: i64 = 3;

pub fn notify_on_conn(
    conn: &Connection,
    bot_id: &str,
    routine_id: &str,
    error: Option<&str>,
    get_inbox_item: GetInboxItemFn,
) -> Result<(), DbError> {
    let Some((_, watermark, _, _)) = load_routine_cursor_meta_on_conn(conn, bot_id, routine_id)?
    else {
        return Ok(());
    };
    let forgotten = conn
        .query_row(
            "SELECT rowid FROM bot_runs \
             WHERE run_id = (SELECT value FROM desk_flags WHERE key = ?1)",
            [start_over_key(bot_id, routine_id)],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .unwrap_or(i64::MIN);
    let (succeeded_at, succeeded_row): (i64, i64) = conn
        .query_row(
            "SELECT finished_at, rowid FROM bot_runs \
             WHERE bot_id = ?1 AND routine_id = ?2 AND state = 'DONE' \
               AND finished_at IS NOT NULL AND rowid > ?3 \
             ORDER BY finished_at DESC, rowid DESC LIMIT 1",
            params![bot_id, routine_id, forgotten],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .unwrap_or((i64::MIN, i64::MIN));
    let streak: Option<(String, i64)> = conn
        .query_row(
            "SELECT r.run_id, COUNT(*) OVER () FROM bot_runs r \
             WHERE r.bot_id = ?1 AND r.routine_id = ?2 AND r.state = 'FAILED' \
               AND r.finished_at IS NOT NULL AND r.rowid > ?3 AND (r.finished_at, r.rowid) > (?4, ?5) \
               AND NOT EXISTS ( \
                   SELECT 1 FROM bot_run_events e \
                   WHERE e.run_id = r.run_id \
                     AND e.type = 'bot.run.failed' \
                     AND json_extract(e.payload_json, '$.precheckFailed') = 1 \
               ) \
             ORDER BY r.finished_at, r.rowid LIMIT 1",
            params![bot_id, routine_id, forgotten, succeeded_at, succeeded_row],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((first_failed_run, failures)) =
        streak.filter(|(_, failures)| *failures >= FAILURES_BEFORE_NOTICE)
    else {
        return Ok(());
    };
    let Some((routine_title, bot_name)) = load_notice_labels(conn, bot_id, routine_id, &watermark)?
    else {
        return Ok(());
    };
    let inbox_id = format!("routine-failed:{first_failed_run}");
    let inserted = conn.execute(
        "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, attempts, resolution, created_at, updated_at) \
         VALUES (?1, 'run_failed', 'open', 'high', 'failure', ?2, ?3, ?4, ?5, ?6, ?6) \
         ON CONFLICT(id) DO NOTHING",
        params![
            inbox_id,
            format!("반복 작업이 {failures}번 연달아 실패했어요: {routine_title}"),
            format!(
                "봇: {bot_name}\n마지막 오류: {}\n한 번 성공하기 전에는 다시 알리지 않아요.",
                error.unwrap_or("오류 내용이 없어요.")
            ),
            failures,
            json!({ "routine": { "botId": bot_id, "routineId": routine_id } }).to_string(),
            now_iso()
        ],
    )?;
    if inserted > 0 {
        let item = get_inbox_item(conn, &inbox_id)?;
        append_event_on_conn(conn, None, "inbox.created", &json!({ "item": item }))?;
    }
    Ok(())
}

pub fn notify_precheck_needs_you_on_conn(
    conn: &Connection,
    bot_id: &str,
    routine_id: &str,
    run_id: &str,
    failures: i64,
    error: Option<&str>,
    get_inbox_item: GetInboxItemFn,
) -> Result<(), DbError> {
    let Some((_, watermark, _, _)) = load_routine_cursor_meta_on_conn(conn, bot_id, routine_id)?
    else {
        return Ok(());
    };
    let Some((routine_title, bot_name)) = load_notice_labels(conn, bot_id, routine_id, &watermark)?
    else {
        return Ok(());
    };
    let project_id = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
            [format!("bot_project_id:{bot_id}")],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let inbox_id = format!("routine-precheck-needs-you:{run_id}");
    let inserted = conn.execute(
        "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, project_id, attempts, resolution, created_at, updated_at) \
         VALUES (?1, 'run_failed', 'open', 'high', 'failure', ?2, ?3, ?4, ?5, ?6, ?7, ?7) \
         ON CONFLICT(id) DO NOTHING",
        params![
            inbox_id,
            format!("사전 확인이 {failures}번 연달아 실패했어요: {routine_title}"),
            format!(
                "봇: {bot_name}\n마지막 오류: {}\n한 번 성공하기 전에는 다시 알리지 않아요.",
                error.unwrap_or("오류 내용이 없어요.")
            ),
            project_id,
            failures,
            json!({ "routine": { "botId": bot_id, "routineId": routine_id }, "reason": "precheck_failed" }).to_string(),
            now_iso()
        ],
    )?;
    if inserted > 0 {
        let item = get_inbox_item(conn, &inbox_id)?;
        append_event_on_conn(conn, None, "inbox.created", &json!({ "item": item }))?;
    }
    Ok(())
}

fn load_notice_labels(
    conn: &Connection,
    bot_id: &str,
    routine_id: &str,
    watermark: &Value,
) -> Result<Option<(String, String)>, DbError> {
    let routine_title = watermark
        .pointer("/routineMeta/title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .unwrap_or(routine_id)
        .to_string();
    let bot = get_bot_on_conn(conn, bot_id)?;
    let bot_name = bot
        .get("displayName")
        .and_then(Value::as_str)
        .unwrap_or(bot_id)
        .to_string();
    Ok(Some((routine_title, bot_name)))
}

pub(crate) fn start_over_on_conn(
    conn: &Connection,
    bot_id: &str,
    routine_id: &str,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO desk_flags (key, value, updated_at) \
         SELECT ?1, run_id, ?2 FROM bot_runs WHERE bot_id = ?3 AND routine_id = ?4 \
         ORDER BY rowid DESC LIMIT 1 \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![
            start_over_key(bot_id, routine_id),
            now_millis(),
            bot_id,
            routine_id
        ],
    )?;
    Ok(())
}

fn start_over_key(bot_id: &str, routine_id: &str) -> String {
    format!("routine_failures_after:{}", json!([bot_id, routine_id]))
}
