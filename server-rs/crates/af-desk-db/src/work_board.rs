use std::collections::BTreeMap;

use rusqlite::types::ValueRef;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::write::{now_millis, with_write_tx};
use crate::write_bots::{estop_epoch_on_conn, is_estop_on_conn};

pub const DEFAULT_WORK_BOARD_LIMIT: usize = 50;
pub const MAX_WORK_BOARD_LIMIT: usize = 200;
pub const WORK_BOARD_EPOCH_KEY: &str = "work_board_epoch";

pub struct WorkBoardQuery<'a> {
    pub bot_id: Option<&'a str>,
    pub bucket: Option<&'a str>,
    pub search: Option<&'a str>,
    pub cursor: Option<&'a str>,
    pub limit: usize,
    pub epoch: i64,
    pub seq: i64,
    pub as_of: i64,
}

pub fn parse_work_board_bucket(raw: &str) -> Result<&'static str, DbError> {
    match raw {
        "needs_you" => Ok("needs_you"),
        "in_progress" => Ok("in_progress"),
        "planned" => Ok("planned"),
        "closed" => Ok("closed"),
        "automations" => Ok("automations"),
        _ => Err(DbError::InvalidInput {
            code: "invalid_bucket",
            message: format!("Unknown work board bucket: {raw}"),
        }),
    }
}

pub fn parse_work_board_limit(raw: Option<&str>) -> Result<usize, DbError> {
    let Some(raw) = raw else {
        return Ok(DEFAULT_WORK_BOARD_LIMIT);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err(DbError::InvalidInput {
            code: "invalid_limit",
            message: format!("limit must be an integer between 1 and {MAX_WORK_BOARD_LIMIT}"),
        });
    }
    let parsed = trimmed
        .parse::<usize>()
        .map_err(|_| DbError::InvalidInput {
            code: "invalid_limit",
            message: format!("limit must be an integer between 1 and {MAX_WORK_BOARD_LIMIT}"),
        })?;
    if !(1..=MAX_WORK_BOARD_LIMIT).contains(&parsed) {
        return Err(DbError::InvalidInput {
            code: "invalid_limit",
            message: format!("limit must be an integer between 1 and {MAX_WORK_BOARD_LIMIT}"),
        });
    }
    Ok(parsed)
}

pub fn parse_work_board_cursor(raw: &str) -> Result<(i64, String), DbError> {
    let Some((ts_raw, row_id)) = raw.split_once(':') else {
        return Err(DbError::InvalidInput {
            code: "invalid_cursor",
            message: "cursor must be formatted as <updatedAt>:<rowId>".to_string(),
        });
    };
    if ts_raw.is_empty() || !ts_raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(DbError::InvalidInput {
            code: "invalid_cursor",
            message: "cursor timestamp must be a non-negative integer".to_string(),
        });
    }
    let updated_at = ts_raw.parse::<i64>().map_err(|_| DbError::InvalidInput {
        code: "invalid_cursor",
        message: "cursor timestamp must be a non-negative integer".to_string(),
    })?;
    if row_id.is_empty() || row_id.trim() != row_id {
        return Err(DbError::InvalidInput {
            code: "invalid_cursor",
            message: "cursor rowId must be a non-empty string".to_string(),
        });
    }
    Ok((updated_at, row_id.to_string()))
}

fn format_work_board_cursor(updated_at: i64, row_id: &str) -> String {
    format!("{updated_at}:{row_id}")
}

fn bucket_for_bot_run_state(state: &str) -> &'static str {
    match state {
        "WAITING_APPROVAL" | "WAITING_HUMAN_WALL" | "AWAITING_SIGNOFF" | "NEEDS_YOU" => "needs_you",
        "PRECHECK" | "RUNNING" | "VERIFYING" | "WAITING_DELEGATION" => "in_progress",
        "QUEUED" => "planned",
        "DONE" | "FAILED" | "CANCELLED" | "ESTOPPED" | "QUIET_SKIP" => "closed",
        _ => "planned",
    }
}

fn is_active_working_bot_run_state(state: &str) -> bool {
    matches!(
        state,
        "PRECHECK" | "RUNNING" | "VERIFYING" | "WAITING_DELEGATION"
    )
}

fn resolve_work_board_title(
    routine_title: Option<&str>,
    display_name: &str,
    bot_id: &str,
) -> String {
    if let Some(title) = routine_title.map(str::trim).filter(|s| !s.is_empty()) {
        return title.to_string();
    }
    let name = display_name.trim();
    if !name.is_empty() {
        return name.to_string();
    }
    bot_id.to_string()
}

fn resolve_stop_reason(
    run_state: &str,
    bucket: &str,
    bot_state: &str,
    estop_active: bool,
    estop_epoch: i64,
) -> Option<Value> {
    if run_state == "ESTOPPED" || (bucket != "closed" && (estop_active || bot_state == "estopped"))
    {
        return Some(json!({
            "kind": "estop",
            "estopEpoch": estop_epoch.max(0),
        }));
    }
    if bucket != "closed" && bot_state == "paused" {
        return Some(json!({
            "kind": "human_hold",
            "mode": "paused",
        }));
    }
    None
}

struct BotSummaryAcc {
    display_name: String,
    state: String,
    working_count: i64,
    needs_you_count: i64,
}

impl DeskDb {
    pub fn bump_work_board_epoch(&self) -> Result<i64, DbError> {
        let now = now_millis().max(0);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let stored: Option<String> = tx
                    .query_row(
                        "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                        params![WORK_BOARD_EPOCH_KEY],
                        |r| r.get(0),
                    )
                    .optional()?;
                let next = match stored {
                    None => 1i64,
                    Some(raw) => {
                        let parsed = raw
                            .trim()
                            .parse::<i64>()
                            .ok()
                            .filter(|v| *v >= 1)
                            .ok_or_else(|| DbError::InvalidInput {
                                code: "invalid_work_board_epoch",
                                message: "Stored work board epoch must be a positive integer"
                                    .to_string(),
                            })?;
                        parsed.checked_add(1).ok_or_else(|| DbError::InvalidInput {
                            code: "invalid_work_board_epoch",
                            message: "Stored work board epoch overflowed".to_string(),
                        })?
                    }
                };
                tx.execute(
                    "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                    params![WORK_BOARD_EPOCH_KEY, next.to_string(), now],
                )?;
                Ok(next)
            })
        })
    }

    pub fn get_work_board_snapshot(&self, query: &WorkBoardQuery<'_>) -> Result<Value, DbError> {
        if !(1..=MAX_WORK_BOARD_LIMIT).contains(&query.limit) {
            return Err(DbError::InvalidInput {
                code: "invalid_limit",
                message: format!("limit must be an integer between 1 and {MAX_WORK_BOARD_LIMIT}"),
            });
        }
        if query.epoch < 0 || query.seq < 0 || query.as_of < 0 {
            return Err(DbError::InvalidInput {
                code: "invalid_snapshot_clock",
                message: "snapshot epoch, seq, and asOf must be non-negative".to_string(),
            });
        }
        let bucket_filter = match query.bucket {
            Some(raw) => Some(parse_work_board_bucket(raw)?),
            None => None,
        };
        let cursor_filter = match query.cursor {
            Some(raw) => Some(parse_work_board_cursor(raw)?),
            None => None,
        };
        let bot_filter = query.bot_id.map(str::trim).filter(|s| !s.is_empty());
        let search_filter = query
            .search
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase);

        self.with_conn(|conn| {
            let estop_active = is_estop_on_conn(conn)?;
            let estop_epoch = estop_epoch_on_conn(conn)?;

            let mut bot_stmt = conn.prepare(
                "SELECT bot_id, display_name, state FROM bots WHERE state != 'archived' ORDER BY bot_id ASC",
            )?;
            let bot_rows = bot_stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;

            let mut bot_map: BTreeMap<String, BotSummaryAcc> = BTreeMap::new();
            for (bot_id, display_name, state) in bot_rows {
                let resolved_name = if display_name.trim().is_empty() {
                    bot_id.clone()
                } else {
                    display_name.trim().to_string()
                };
                bot_map.insert(
                    bot_id,
                    BotSummaryAcc {
                        display_name: resolved_name,
                        state,
                        working_count: 0,
                        needs_you_count: 0,
                    },
                );
            }

            let mut run_stmt = conn.prepare(
                "SELECT r.run_id, r.bot_id, r.state, r.updated_at, b.display_name, b.state, \
                 (SELECT json_extract(c.watermark_json, '$.routineMeta.title') \
                  FROM bot_watch_cursors c \
                  WHERE c.bot_id = r.bot_id AND c.routine_id = r.routine_id \
                  ORDER BY c.updated_at DESC \
                  LIMIT 1), \
                 EXISTS( \
                   SELECT 1 FROM bot_deliverables d \
                   WHERE d.run_id = r.run_id AND d.receipt_state = 'SEALED' \
                 ) \
                 FROM bot_runs r \
                 INNER JOIN bots b ON b.bot_id = r.bot_id \
                 WHERE b.state != 'archived' \
                 ORDER BY r.updated_at DESC, ('bot:' || r.run_id) DESC",
            )?;

            let mut total_working = 0i64;
            let mut total_needs_you = 0i64;
            let mut page_candidates: Vec<(i64, String, Value)> = Vec::new();
            let mut rows_iter = run_stmt.query([])?;

            while let Some(row) = rows_iter.next()? {
                let run_id: String = row.get(0)?;
                let bot_id: String = row.get(1)?;
                let run_state: String = row.get(2)?;
                let updated_at = row.get::<_, i64>(3)?.max(0);
                let display_name: String = row.get(4)?;
                let bot_state: String = row.get(5)?;
                let routine_title = match row.get_ref(6)? {
                    ValueRef::Text(bytes) => std::str::from_utf8(bytes).ok().map(ToString::to_string),
                    _ => None,
                };
                let deliverable_sealed = row.get::<_, i64>(7)? != 0;

                let bucket = bucket_for_bot_run_state(&run_state);
                let is_working = is_active_working_bot_run_state(&run_state);
                let is_needs_you = bucket == "needs_you";

                if let Some(acc) = bot_map.get_mut(&bot_id) {
                    if is_working {
                        acc.working_count += 1;
                    }
                    if is_needs_you {
                        acc.needs_you_count += 1;
                    }
                }

                if bot_filter.is_some_and(|target| target != bot_id) {
                    continue;
                }
                if is_working {
                    total_working += 1;
                }
                if is_needs_you {
                    total_needs_you += 1;
                }

                if page_candidates.len() > query.limit {
                    continue;
                }
                if bucket_filter.is_some_and(|target| target != bucket) {
                    continue;
                }
                let row_id = format!("bot:{run_id}");
                let title = resolve_work_board_title(routine_title.as_deref(), &display_name, &bot_id);
                if let Some(needle) = search_filter.as_deref()
                    && !title.to_lowercase().contains(needle)
                    && !row_id.to_lowercase().contains(needle)
                {
                    continue;
                }
                if let Some((cursor_ts, cursor_row_id)) = cursor_filter.as_ref()
                    && (updated_at > *cursor_ts
                        || (updated_at == *cursor_ts && row_id.as_str() >= cursor_row_id.as_str()))
                {
                    continue;
                }

                let stop_reason = resolve_stop_reason(
                    &run_state,
                    bucket,
                    &bot_state,
                    estop_active,
                    estop_epoch,
                );
                let row_json = json!({
                    "truth": "bot",
                    "rowId": row_id,
                    "bucket": bucket,
                    "botId": bot_id,
                    "runId": run_id,
                    "botRunState": run_state,
                    "deliverableSealed": deliverable_sealed,
                    "title": title,
                    "unread": false,
                    "updatedAt": updated_at,
                    "stopReason": stop_reason,
                });
                page_candidates.push((updated_at, row_id, row_json));
            }

            let has_more = page_candidates.len() > query.limit;
            if has_more {
                page_candidates.truncate(query.limit);
            }
            let next_cursor = if has_more {
                page_candidates
                    .last()
                    .map(|(ts, rid, _)| format_work_board_cursor(*ts, rid))
            } else {
                None
            };
            let rows: Vec<Value> = page_candidates.into_iter().map(|(_, _, v)| v).collect();

            let bots: Vec<Value> = bot_map
                .into_iter()
                .map(|(bot_id, acc)| {
                    json!({
                        "botId": bot_id,
                        "displayName": acc.display_name,
                        "workingCount": acc.working_count,
                        "needsYouCount": acc.needs_you_count,
                        "activeRing": acc.working_count > 0,
                        "estopped": estop_active || acc.state == "estopped",
                    })
                })
                .collect();

            Ok(json!({
                "kind": "snapshot",
                "epoch": query.epoch,
                "seq": query.seq,
                "asOf": query.as_of,
                "workingCount": total_working,
                "needsYouCount": total_needs_you,
                "bots": bots,
                "rows": rows,
                "nextCursor": next_cursor,
            }))
        })
    }
}
