use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicI64, Ordering};

use rusqlite::params;
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::read_bots::parse_json_str;
use crate::write::now_millis;
use crate::write_bots::{estop_epoch_on_conn, is_estop_on_conn};

const DEFAULT_LIMIT: usize = 50;
const MAX_LIMIT: usize = 200;
const EPOCH_KEY: &str = "work_board_epoch";

struct WorkBoardCursor {
    updated_at: i64,
    issued_as_of: i64,
    row_id: String,
}

impl WorkBoardCursor {
    fn parse(raw: &str) -> Option<Self> {
        let mut parts = raw.splitn(3, ':');
        let updated_at = parts.next()?.parse().ok()?;
        let issued_as_of = parts.next()?.parse().ok()?;
        let row_id = parts.next().filter(|id| !id.is_empty())?.to_string();
        Some(Self {
            updated_at,
            issued_as_of,
            row_id,
        })
    }

    fn is_before(&self, updated_at: i64, row_id: &str) -> bool {
        (updated_at, row_id) < (self.updated_at, self.row_id.as_str())
    }
}

pub struct WorkBoardQuery {
    bot_id: Option<String>,
    bucket: Option<String>,
    search: Option<String>,
    cursor: Option<WorkBoardCursor>,
    limit: usize,
}

fn invalid(code: &'static str, message: String) -> DbError {
    DbError::InvalidInput { code, message }
}

impl WorkBoardQuery {
    pub fn from_params(params: &BTreeMap<String, String>) -> Result<Self, DbError> {
        let text = |key: &str| {
            params
                .get(key)
                .map(|raw| raw.trim())
                .filter(|raw| !raw.is_empty())
        };
        let bucket = text("bucket").map(ToString::to_string);
        if let Some(raw) = bucket.as_deref()
            && !matches!(
                raw,
                "needs_you" | "in_progress" | "planned" | "closed" | "automations"
            )
        {
            return Err(invalid(
                "invalid_bucket",
                format!("Unknown work board bucket: {raw}"),
            ));
        }
        let limit = match params.get("limit") {
            None => DEFAULT_LIMIT,
            Some(raw) => raw
                .parse()
                .ok()
                .filter(|limit| (1..=MAX_LIMIT).contains(limit))
                .ok_or_else(|| {
                    invalid(
                        "invalid_limit",
                        format!("limit must be an integer between 1 and {MAX_LIMIT}"),
                    )
                })?,
        };
        let cursor = text("cursor")
            .map(|raw| {
                WorkBoardCursor::parse(raw).ok_or_else(|| {
                    invalid(
                        "invalid_cursor",
                        "cursor must be a nextCursor value from this endpoint".to_string(),
                    )
                })
            })
            .transpose()?;
        Ok(Self {
            bot_id: text("botId").map(ToString::to_string),
            bucket,
            search: text("search").map(str::to_lowercase),
            cursor,
            limit,
        })
    }
}

fn bucket_for_run_state(state: &str) -> &'static str {
    match state {
        "WAITING_APPROVAL" | "WAITING_HUMAN_WALL" | "AWAITING_SIGNOFF" | "NEEDS_YOU" => "needs_you",
        "PRECHECK" | "RUNNING" | "VERIFYING" | "WAITING_DELEGATION" => "in_progress",
        "DONE" | "FAILED" | "CANCELLED" | "ESTOPPED" | "QUIET_SKIP" => "closed",
        _ => "planned",
    }
}

struct BotSummary {
    display_name: String,
    state: String,
    working_count: i64,
    needs_you_count: i64,
}

fn stop_reason(run_state: &str, bucket: &str, bot_state: &str, estop: bool, epoch: i64) -> Value {
    let open = bucket != "closed";
    if run_state == "ESTOPPED" || (open && (estop || bot_state == "estopped")) {
        json!({ "kind": "estop", "estopEpoch": epoch.max(0) })
    } else if open && bot_state == "paused" {
        json!({ "kind": "human_hold", "mode": "paused" })
    } else {
        Value::Null
    }
}

impl DeskDb {
    pub fn advance_work_board_epoch(&self) -> Result<i64, DbError> {
        let now = now_millis();
        self.with_write_tx(|tx| {
            Ok(tx.query_row(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?2) \
                 ON CONFLICT(key) DO UPDATE SET \
                   value = MAX(CAST(value AS INTEGER) + 1, CAST(excluded.value AS INTEGER)), \
                   updated_at = excluded.updated_at \
                 RETURNING CAST(value AS INTEGER)",
                params![EPOCH_KEY, now],
                |r| r.get(0),
            )?)
        })
    }

    pub fn work_board_snapshot(
        &self,
        query: &WorkBoardQuery,
        epoch: i64,
        seq: &AtomicI64,
    ) -> Result<Value, DbError> {
        self.with_conn(|conn| {
            let seq = seq.fetch_add(1, Ordering::SeqCst) + 1;
            let as_of = now_millis();
            let estop = is_estop_on_conn(conn)?;
            let estop_epoch = estop_epoch_on_conn(conn)?;

            let mut bots: BTreeMap<String, BotSummary> = conn
                .prepare("SELECT bot_id, display_name, state FROM bots WHERE state != 'archived'")?
                .query_map([], |r| {
                    let bot_id: String = r.get(0)?;
                    let name: String = r.get(1)?;
                    let display_name = match name.trim() {
                        "" => bot_id.clone(),
                        trimmed => trimmed.to_string(),
                    };
                    Ok((
                        bot_id,
                        BotSummary {
                            display_name,
                            state: r.get(2)?,
                            working_count: 0,
                            needs_you_count: 0,
                        },
                    ))
                })?
                .collect::<Result<_, _>>()?;

            let mut routine_titles: HashMap<(String, String), String> = HashMap::new();
            let mut titles = conn.prepare(
                "SELECT bot_id, routine_id, watermark_json FROM bot_watch_cursors \
                 ORDER BY updated_at ASC, watch_id ASC",
            )?;
            let mut title_rows = titles.query([])?;
            while let Some(row) = title_rows.next()? {
                let meta = parse_json_str(&row.get::<_, String>(2)?, Value::Null);
                if let Some(title) = meta
                    .pointer("/routineMeta/title")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|title| !title.is_empty())
                {
                    routine_titles.insert((row.get(0)?, row.get(1)?), title.to_string());
                }
            }

            let sealed_runs: HashSet<String> = conn
                .prepare("SELECT run_id FROM bot_deliverables WHERE receipt_state = 'SEALED'")?
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?;

            let mut working_count = 0i64;
            let mut needs_you_count = 0i64;
            let mut rows: Vec<Value> = Vec::new();
            let mut page_len = 0usize;
            let mut last_key: Option<(i64, String)> = None;
            let mut has_more = false;

            let mut runs = conn.prepare(
                "SELECT run_id, bot_id, routine_id, state, updated_at FROM bot_runs \
                 ORDER BY updated_at DESC, run_id DESC",
            )?;
            let mut run_rows = runs.query([])?;
            while let Some(row) = run_rows.next()? {
                let bot_id: String = row.get(1)?;
                let Some(bot) = bots.get_mut(&bot_id) else {
                    continue;
                };
                let run_state: String = row.get(3)?;
                let bucket = bucket_for_run_state(&run_state);
                let selected = query.bot_id.as_ref().is_none_or(|id| *id == bot_id);
                if bucket == "in_progress" {
                    bot.working_count += 1;
                    working_count += i64::from(selected);
                } else if bucket == "needs_you" {
                    bot.needs_you_count += 1;
                    needs_you_count += i64::from(selected);
                }
                if has_more || !selected || query.bucket.as_ref().is_some_and(|b| b != bucket) {
                    continue;
                }

                let run_id: String = row.get(0)?;
                let row_id = format!("bot:{run_id}");
                let updated_at: i64 = row.get(4)?;
                let in_page = query
                    .cursor
                    .as_ref()
                    .is_none_or(|cursor| cursor.is_before(updated_at, &row_id));
                let changed_since_cursor = query
                    .cursor
                    .as_ref()
                    .is_some_and(|cursor| updated_at >= cursor.issued_as_of);
                if !in_page && !changed_since_cursor {
                    continue;
                }

                let title = row
                    .get::<_, Option<String>>(2)?
                    .and_then(|routine_id| routine_titles.get(&(bot_id.clone(), routine_id)))
                    .unwrap_or(&bot.display_name);
                if let Some(needle) = query.search.as_deref()
                    && !title.to_lowercase().contains(needle)
                    && !row_id.to_lowercase().contains(needle)
                {
                    continue;
                }
                if in_page {
                    if page_len == query.limit {
                        has_more = true;
                        continue;
                    }
                    page_len += 1;
                    last_key = Some((updated_at, row_id.clone()));
                }
                rows.push(json!({
                    "truth": "bot",
                    "rowId": row_id,
                    "bucket": bucket,
                    "botId": bot_id,
                    "runId": run_id,
                    "botRunState": run_state,
                    "deliverableSealed": sealed_runs.contains(&run_id),
                    "title": title,
                    "unread": false,
                    "updatedAt": updated_at,
                    "stopReason": stop_reason(&run_state, bucket, &bot.state, estop, estop_epoch),
                }));
            }

            let next_cursor = last_key
                .filter(|_| has_more)
                .map(|(updated_at, row_id)| format!("{updated_at}:{as_of}:{row_id}"));
            let bots: Vec<Value> = bots
                .into_iter()
                .map(|(bot_id, bot)| {
                    json!({
                        "botId": bot_id,
                        "displayName": bot.display_name,
                        "workingCount": bot.working_count,
                        "needsYouCount": bot.needs_you_count,
                        "activeRing": bot.working_count > 0,
                        "estopped": estop || bot.state == "estopped",
                    })
                })
                .collect();

            Ok(json!({
                "kind": "snapshot",
                "epoch": epoch,
                "seq": seq,
                "asOf": as_of,
                "workingCount": working_count,
                "needsYouCount": needs_you_count,
                "bots": bots,
                "rows": rows,
                "nextCursor": next_cursor,
            }))
        })
    }
}
