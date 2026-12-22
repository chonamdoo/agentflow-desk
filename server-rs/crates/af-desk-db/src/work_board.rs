use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicI64, Ordering};

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::read_bots::parse_json_str;
use crate::write::{now_millis, sha256_lower_hex};
use crate::write_bots::{estop_epoch_on_conn, is_estop_on_conn};

const DEFAULT_LIMIT: usize = 50;
const MAX_LIMIT: usize = 200;
const EPOCH_KEY: &str = "work_board_epoch";

const NEEDS_YOU_STATES: [&str; 4] = [
    "WAITING_APPROVAL",
    "WAITING_HUMAN_WALL",
    "AWAITING_SIGNOFF",
    "NEEDS_YOU",
];
const IN_PROGRESS_STATES: [&str; 4] = ["PRECHECK", "RUNNING", "VERIFYING", "WAITING_DELEGATION"];
const PAGE_SQL: &str = "SELECT run_id, bot_id, routine_id, state, updated_at FROM bot_runs \
     ORDER BY updated_at DESC, run_id DESC";
const SEALED_SQL: &str = "SELECT EXISTS(SELECT 1 FROM bot_deliverables \
     WHERE run_id = ?1 AND receipt_state = 'SEALED')";

struct WorkBoardCursor {
    updated_at: i64,
    served_digest: String,
    row_id: String,
}

impl WorkBoardCursor {
    fn parse(raw: &str) -> Option<Self> {
        let mut parts = raw.splitn(3, ':');
        let updated_at = parts.next()?.parse().ok()?;
        let served_digest = parts
            .next()
            .filter(|digest| digest.len() == 64)?
            .to_string();
        let row_id = parts.next().filter(|id| !id.is_empty())?.to_string();
        Some(Self {
            updated_at,
            served_digest,
            row_id,
        })
    }

    fn is_before(&self, updated_at: i64, row_id: &str) -> bool {
        (updated_at, row_id) < (self.updated_at, self.row_id.as_str())
    }
}

fn digest_of(row_ids: &BTreeSet<String>) -> String {
    let joined: Vec<&str> = row_ids.iter().map(String::as_str).collect();
    sha256_lower_hex(joined.join("\n").as_bytes())
}

fn open_counts_sql() -> String {
    format!(
        "SELECT state, bot_id, COUNT(*) FROM bot_runs WHERE state IN ('{}', '{}') \
         GROUP BY state, bot_id",
        NEEDS_YOU_STATES.join("', '"),
        IN_PROGRESS_STATES.join("', '")
    )
}

fn routine_title(
    conn: &Connection,
    bot_id: &str,
    routine_id: &str,
) -> Result<Option<String>, DbError> {
    let watermark: Option<String> = conn
        .query_row(
            "SELECT watermark_json FROM bot_watch_cursors WHERE bot_id = ?1 AND routine_id = ?2 \
             ORDER BY updated_at DESC, watch_id DESC LIMIT 1",
            params![bot_id, routine_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(watermark.and_then(|raw| {
        parse_json_str(&raw, Value::Null)
            .pointer("/routineMeta/title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .map(ToString::to_string)
    }))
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
    if NEEDS_YOU_STATES.contains(&state) {
        "needs_you"
    } else if IN_PROGRESS_STATES.contains(&state) {
        "in_progress"
    } else if state == "QUEUED" {
        "planned"
    } else {
        "closed"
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

fn ensure_served(cursor: &WorkBoardCursor, served: &BTreeSet<String>) -> Result<(), DbError> {
    if digest_of(served) == cursor.served_digest {
        return Ok(());
    }
    Err(DbError::Conflict {
        code: "cursor_stale",
        message: "The board changed after this cursor was issued; load the first page again"
            .to_string(),
    })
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
            let conn = conn.unchecked_transaction()?;
            let seq = seq.fetch_add(1, Ordering::SeqCst) + 1;
            let as_of = now_millis();
            let estop = is_estop_on_conn(&conn)?;
            let estop_epoch = estop_epoch_on_conn(&conn)?;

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

            let mut working_count = 0i64;
            let mut needs_you_count = 0i64;
            let mut counts = conn.prepare(&open_counts_sql())?;
            let mut count_rows = counts.query([])?;
            while let Some(row) = count_rows.next()? {
                let bot_id: String = row.get(1)?;
                let Some(bot) = bots.get_mut(&bot_id) else {
                    continue;
                };
                let count: i64 = row.get(2)?;
                let selected = query.bot_id.as_ref().is_none_or(|id| *id == bot_id);
                let (bot_total, board_total) =
                    if bucket_for_run_state(&row.get::<_, String>(0)?) == "needs_you" {
                        (&mut bot.needs_you_count, &mut needs_you_count)
                    } else {
                        (&mut bot.working_count, &mut working_count)
                    };
                *bot_total += count;
                if selected {
                    *board_total += count;
                }
            }

            let mut titles: HashMap<(String, String), Option<String>> = HashMap::new();
            let mut sealed = conn.prepare(SEALED_SQL)?;
            let mut rows: Vec<Value> = Vec::new();
            let mut served: BTreeSet<String> = BTreeSet::new();
            let mut unchecked_cursor = query.cursor.as_ref();
            let mut last_key: Option<(i64, String)> = None;
            let mut has_more = false;

            let mut runs = conn.prepare(PAGE_SQL)?;
            let mut run_rows = runs.query([])?;
            while let Some(row) = run_rows.next()? {
                let run_id: String = row.get(0)?;
                let bot_id: String = row.get(1)?;
                let run_state: String = row.get(3)?;
                let updated_at: i64 = row.get(4)?;
                let row_id = format!("bot:{run_id}");
                if let Some(cursor) = unchecked_cursor
                    && cursor.is_before(updated_at, &row_id)
                {
                    ensure_served(cursor, &served)?;
                    unchecked_cursor = None;
                }

                let Some(bot) = bots.get(&bot_id) else {
                    continue;
                };
                let bucket = bucket_for_run_state(&run_state);
                if query.bot_id.as_ref().is_some_and(|id| *id != bot_id)
                    || query.bucket.as_ref().is_some_and(|b| b != bucket)
                {
                    continue;
                }
                let title = match row.get::<_, Option<String>>(2)? {
                    Some(routine_id) => match titles.entry((bot_id.clone(), routine_id)) {
                        Entry::Occupied(entry) => entry.into_mut(),
                        Entry::Vacant(entry) => {
                            let title = routine_title(&conn, &entry.key().0, &entry.key().1)?;
                            entry.insert(title)
                        }
                    }
                    .as_ref(),
                    None => None,
                }
                .unwrap_or(&bot.display_name);
                if let Some(needle) = query.search.as_deref()
                    && !title.to_lowercase().contains(needle)
                    && !row_id.to_lowercase().contains(needle)
                {
                    continue;
                }
                if unchecked_cursor.is_some() {
                    served.insert(row_id);
                    continue;
                }
                if rows.len() == query.limit {
                    has_more = true;
                    break;
                }
                rows.push(json!({
                    "truth": "bot",
                    "rowId": row_id,
                    "bucket": bucket,
                    "botId": bot_id,
                    "runId": run_id,
                    "botRunState": run_state,
                    "deliverableSealed": sealed.query_row([&run_id], |r| r.get::<_, bool>(0))?,
                    "title": title,
                    "unread": false,
                    "updatedAt": updated_at,
                    "stopReason": stop_reason(&run_state, bucket, &bot.state, estop, estop_epoch),
                }));
                served.insert(row_id.clone());
                last_key = Some((updated_at, row_id));
            }
            if let Some(cursor) = unchecked_cursor {
                ensure_served(cursor, &served)?;
            }

            let next_cursor = last_key.filter(|_| has_more).map(|(updated_at, row_id)| {
                format!("{updated_at}:{}:{row_id}", digest_of(&served))
            });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn board_queries_stay_on_indexes_so_history_does_not_hold_the_database_lock() {
        let db =
            DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db");
        let plan = |sql: &str| {
            db.with_conn(|conn| {
                let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
                let bound = vec!["run"; stmt.parameter_count()];
                let steps = stmt
                    .query_map(rusqlite::params_from_iter(bound), |r| r.get::<_, String>(3))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(steps.join("; "))
            })
            .expect("query plan")
        };

        let page = plan(PAGE_SQL);
        assert!(page.contains("bot_runs_updated_run"), "{page}");
        assert!(!page.contains("TEMP B-TREE"), "{page}");
        let counts = plan(&open_counts_sql());
        assert!(
            counts.contains("SEARCH bot_runs USING COVERING INDEX bot_runs_state_bot"),
            "{counts}"
        );
        let sealed = plan(SEALED_SQL);
        assert!(sealed.contains("bot_deliverables_run"), "{sealed}");
    }

    #[test]
    fn snapshot_reads_one_database_state_while_another_connection_writes() {
        let dir = std::env::temp_dir().join(format!("af-work-board-{}", crate::write::new_uuid()));
        let path = dir.join("board.db");
        let migrations = crate::test_support::migrations_dir();
        let reader = DeskDb::open(&path, Some(&migrations)).expect("open reader");
        let writer = DeskDb::open(&path, Some(&migrations)).expect("open writer");
        crate::test_support::seed_room_bots(&reader, &["bot"]);
        let set_state = |state: &str| {
            writer
                .with_conn(|conn| {
                    conn.execute("UPDATE bot_runs SET state = ?1", [state])?;
                    Ok(())
                })
                .expect("flip run state");
        };
        reader
            .with_write_tx(|tx| {
                for index in 0..20 {
                    tx.execute(
                        "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
                         VALUES (?1, 'bot', 'custom', ?1, 'owner', 0, 1, 1, 'RUNNING', 1, ?2, ?2)",
                        params![format!("run-{index}"), index],
                    )?;
                }
                Ok(())
            })
            .expect("seed runs");
        let query = WorkBoardQuery::from_params(&BTreeMap::new()).expect("query");
        let seq = AtomicI64::new(0);
        let done = std::sync::atomic::AtomicBool::new(false);
        let flips = AtomicI64::new(0);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(Ordering::SeqCst) {
                    set_state("DONE");
                    set_state("RUNNING");
                    flips.fetch_add(1, Ordering::SeqCst);
                }
            });
            let torn = (0..2_000)
                .map(|_| {
                    reader
                        .work_board_snapshot(&query, 1, &seq)
                        .unwrap_or_default()
                })
                .find(|snap| {
                    let open = snap["rows"].as_array().map(|rows| {
                        rows.iter()
                            .filter(|row| row["bucket"] == "in_progress")
                            .count()
                    });
                    open.is_none() || snap["workingCount"] != json!(open)
                });
            done.store(true, Ordering::SeqCst);
            assert_eq!(torn, None);
        });
        drop((reader, writer));
        std::fs::remove_dir_all(&dir).expect("remove temp dir");
        assert!(flips.load(Ordering::SeqCst) > 0);
    }
}
