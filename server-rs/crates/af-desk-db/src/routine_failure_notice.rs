use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::DbError;
use crate::read::get_inbox_item_on_conn;
use crate::read_bots::get_bot_on_conn;
use crate::write::{append_event_on_conn, now_iso, now_millis};
use crate::write_bots::load_routine_cursor_meta_on_conn;

const FAILURES_BEFORE_NOTICE: i64 = 3;

pub(crate) fn notify_on_conn(
    conn: &Connection,
    bot_id: &str,
    routine_id: &str,
    error: Option<&str>,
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
            "SELECT run_id, COUNT(*) OVER () FROM bot_runs \
             WHERE bot_id = ?1 AND routine_id = ?2 AND state = 'FAILED' \
               AND finished_at IS NOT NULL AND rowid > ?3 AND (finished_at, rowid) > (?4, ?5) \
             ORDER BY finished_at, rowid LIMIT 1",
            params![bot_id, routine_id, forgotten, succeeded_at, succeeded_row],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((first_failed_run, failures)) =
        streak.filter(|(_, failures)| *failures >= FAILURES_BEFORE_NOTICE)
    else {
        return Ok(());
    };
    let routine_title = watermark
        .pointer("/routineMeta/title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .unwrap_or(routine_id);
    let bot = get_bot_on_conn(conn, bot_id)?;
    let bot_name = bot
        .get("displayName")
        .and_then(Value::as_str)
        .unwrap_or(bot_id);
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
        let item = get_inbox_item_on_conn(conn, &inbox_id)?;
        append_event_on_conn(conn, None, "inbox.created", &json!({ "item": item }))?;
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use serde_json::json;

    use crate::DeskDb;
    use crate::models::InboxItemRecord;
    use crate::write_usage::UsageInitiatorKind;

    fn open_temp_db() -> (PathBuf, DeskDb) {
        let dir = std::env::temp_dir().join(format!("af-routine-failure-{}", uuid::Uuid::new_v4()));
        let migrations = crate::test_support::migrations_dir();
        let db = DeskDb::open(&dir.join("desk.sqlite"), Some(&migrations)).expect("open test db");
        (dir, db)
    }

    fn create_bot(db: &DeskDb, name: &str, provider: &str) -> String {
        let bot = db
            .create_bot(&json!({
                "displayName": name,
                "role": "ops",
                "agentHarness": provider
            }))
            .expect("create bot");
        bot["botId"].as_str().expect("botId").to_string()
    }

    fn create_routine(db: &DeskDb, bot_id: &str, slug: &str, title: &str) -> String {
        db.create_bot_routine(
            bot_id,
            &json!({
                "routineId": slug,
                "title": title,
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "paused": false
            }),
        )
        .expect("create routine");
        format!("{bot_id}:{slug}")
    }

    fn start_run(db: &DeskDb, bot_id: &str, routine_id: &str) -> String {
        let run = db
            .create_bot_run(
                bot_id,
                &json!({ "domain": "custom", "routineId": routine_id }),
                UsageInitiatorKind::Unknown,
            )
            .expect("create run");
        assert_eq!(run["state"], "RUNNING");
        run["runId"].as_str().expect("runId").to_string()
    }

    fn end_run(db: &DeskDb, bot_id: &str, routine_id: &str, state: &str) {
        let run_id = start_run(db, bot_id, routine_id);
        db.finish_bot_run(&run_id, state, (state == "FAILED").then_some("boom"))
            .expect("finish run");
    }

    fn notices(db: &DeskDb) -> Vec<InboxItemRecord> {
        db.list_inbox(None, None, 50)
            .expect("list inbox")
            .into_iter()
            .filter(|item| item.kind == "run_failed")
            .collect()
    }

    #[test]
    fn comes_once_at_the_third_failure_in_a_row() {
        for provider in crate::settings::KNOWN_PROVIDER_IDS
            .iter()
            .copied()
            .chain(["local-llm"])
        {
            let (dir, db) = open_temp_db();
            let bot_id = create_bot(&db, "점검 봇", provider);
            let routine_id = create_routine(&db, &bot_id, "watch", "아침 점검");
            let fail = || end_run(&db, &bot_id, &routine_id, "FAILED");

            fail();
            fail();
            assert!(notices(&db).is_empty(), "{provider}");
            let seq = db.head_seq().expect("seq");

            fail();
            let found = notices(&db);
            assert_eq!(found.len(), 1, "{provider}");
            let notice = &found[0];
            assert_eq!(notice.status, "open");
            assert_eq!(notice.notify, "failure");
            assert_eq!(notice.attempts, 3);
            assert_eq!(notice.title, "반복 작업이 3번 연달아 실패했어요: 아침 점검");
            assert_eq!(
                notice.resolution,
                Some(json!({ "routine": { "botId": bot_id, "routineId": routine_id } }))
            );
            let body = notice.body.as_deref().unwrap_or_default();
            assert!(body.contains("점검 봇") && body.contains("boom"), "{body}");

            fail();
            db.mutate_inbox_items(std::slice::from_ref(&notice.id), "dismissed", None)
                .expect("dismiss notice");
            fail();
            let after = notices(&db);
            assert_eq!(after.len(), 1, "{provider}");
            assert_ne!(after[0].status, "open", "{provider}");
            let created: Vec<_> = db
                .list_events_after(seq, 500)
                .expect("events")
                .into_iter()
                .filter(|event| event.event_type == "inbox.created")
                .collect();
            assert_eq!(created.len(), 1, "{provider}");
            assert_eq!(created[0].payload["item"]["id"], json!(notice.id));

            drop(db);
            fs::remove_dir_all(dir).expect("cleanup temp dir");
        }
    }

    #[test]
    fn counts_again_from_zero_after_a_success() {
        let (dir, db) = open_temp_db();
        let bot_id = create_bot(&db, "점검 봇", "local-llm");
        let routine_id = create_routine(&db, &bot_id, "watch", "아침 점검");
        let end = |states: &[&str]| {
            for state in states {
                end_run(&db, &bot_id, &routine_id, state);
            }
            notices(&db).len()
        };

        assert_eq!(end(&["FAILED", "FAILED", "DONE", "FAILED", "FAILED"]), 0);
        assert_eq!(end(&["FAILED"]), 1);
        assert_eq!(end(&["DONE", "FAILED", "FAILED"]), 1);
        assert_eq!(end(&["FAILED"]), 2);
        assert_eq!(end(&["FAILED", "FAILED"]), 2);

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn ignores_cancelled_runs() {
        let (dir, db) = open_temp_db();
        let bot_id = create_bot(&db, "점검 봇", "local-llm");
        let routine_id = create_routine(&db, &bot_id, "watch", "아침 점검");
        for state in ["FAILED", "CANCELLED", "FAILED", "CANCELLED", "CANCELLED"] {
            end_run(&db, &bot_id, &routine_id, state);
        }
        assert!(notices(&db).is_empty());
        end_run(&db, &bot_id, &routine_id, "FAILED");
        assert_eq!(notices(&db).len(), 1);

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn never_mixes_routines_or_bots() {
        let (dir, db) = open_temp_db();
        let first = create_bot(&db, "첫째 봇", "local-llm");
        let second = create_bot(&db, "둘째 봇", "local-llm");
        let watch = create_routine(&db, &first, "watch", "아침 점검");
        let report = create_routine(&db, &first, "report", "저녁 보고");
        let other = create_routine(&db, &second, "watch", "다른 봇 점검");

        for _ in 0..2 {
            end_run(&db, &first, &watch, "FAILED");
            end_run(&db, &first, &report, "FAILED");
            end_run(&db, &second, &other, "FAILED");
        }
        assert!(notices(&db).is_empty());

        end_run(&db, &first, &report, "DONE");
        end_run(&db, &second, &other, "DONE");
        end_run(&db, &first, &watch, "FAILED");
        let found = notices(&db);
        assert_eq!(found.len(), 1);
        assert!(found[0].title.ends_with("아침 점검"), "{}", found[0].title);

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn keeps_the_count_when_another_bot_deletes_the_same_routine_id() {
        let (dir, db) = open_temp_db();
        let first = create_bot(&db, "첫째 봇", "local-llm");
        let second = create_bot(&db, "둘째 봇", "local-llm");
        for bot_id in [&first, &second] {
            db.upsert_bot_watch_cursor(&json!({ "botId": bot_id }))
                .expect("create watch");
        }
        end_run(&db, &first, "default", "FAILED");
        end_run(&db, &first, "default", "FAILED");
        end_run(&db, &second, "default", "FAILED");
        db.delete_bot_routine(&second, "default")
            .expect("delete the other bot's routine");
        assert!(notices(&db).is_empty());

        end_run(&db, &first, "default", "FAILED");
        let found = notices(&db);
        assert_eq!(found.len(), 1);
        assert_eq!(
            found[0].resolution,
            Some(json!({ "routine": { "botId": first, "routineId": "default" } }))
        );

        db.upsert_bot_watch_cursor(&json!({ "botId": second }))
            .expect("create the other bot's watch again");
        end_run(&db, &second, "default", "FAILED");
        db.delete_bot_routine(&second, "default")
            .expect("delete the other bot's routine again");
        for _ in 0..3 {
            end_run(&db, &first, "default", "FAILED");
        }
        assert_eq!(notices(&db).len(), 1);

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn keeps_the_count_after_a_restart() {
        let (dir, db) = open_temp_db();
        let bot_id = create_bot(&db, "점검 봇", "local-llm");
        let routine_id = create_routine(&db, &bot_id, "watch", "아침 점검");
        end_run(&db, &bot_id, &routine_id, "FAILED");
        end_run(&db, &bot_id, &routine_id, "FAILED");
        start_run(&db, &bot_id, &routine_id);
        drop(db);

        let reopen = || {
            DeskDb::open(
                &dir.join("desk.sqlite"),
                Some(&crate::test_support::migrations_dir()),
            )
            .expect("reopen db")
        };
        let db = reopen();
        assert!(notices(&db).is_empty());
        assert_eq!(
            db.reconcile_orphaned_bot_routine_runs_on_boot()
                .expect("reconcile"),
            1
        );
        let found = notices(&db);
        assert_eq!(found.len(), 1);
        let body = found[0].body.as_deref().unwrap_or_default();
        assert!(body.contains("서버가 다시 켜져서"), "{body}");
        drop(db);

        let db = reopen();
        end_run(&db, &bot_id, &routine_id, "FAILED");
        assert_eq!(notices(&db).len(), 1);

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn is_skipped_for_a_deleted_routine_and_a_plain_run() {
        let (dir, db) = open_temp_db();
        let bot_id = create_bot(&db, "점검 봇", "local-llm");
        let routine_id = create_routine(&db, &bot_id, "watch", "아침 점검");
        end_run(&db, &bot_id, &routine_id, "FAILED");
        end_run(&db, &bot_id, &routine_id, "FAILED");
        let last = start_run(&db, &bot_id, &routine_id);
        db.delete_bot_routine(&bot_id, &routine_id)
            .expect("delete routine");
        let finished = db
            .finish_bot_run(&last, "FAILED", Some("boom"))
            .expect("finish after delete");
        assert_eq!(finished["state"], "FAILED");

        for _ in 0..3 {
            let run = db
                .create_bot_run(
                    &bot_id,
                    &json!({ "domain": "custom" }),
                    UsageInitiatorKind::Unknown,
                )
                .expect("plain run");
            db.finish_bot_run(
                run["runId"].as_str().expect("runId"),
                "FAILED",
                Some("boom"),
            )
            .expect("finish plain run");
        }
        assert!(notices(&db).is_empty());

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn counts_from_zero_for_a_routine_made_again_with_the_same_id() {
        for failures_before in [2, 3] {
            let (dir, db) = open_temp_db();
            let bot_id = create_bot(&db, "점검 봇", "local-llm");
            let routine_id = create_routine(&db, &bot_id, "watch", "옛 점검");
            for _ in 0..failures_before {
                end_run(&db, &bot_id, &routine_id, "FAILED");
            }
            let old = notices(&db).len();
            assert_eq!(old, usize::from(failures_before == 3));
            let still_running = start_run(&db, &bot_id, &routine_id);
            db.delete_bot_routine(&bot_id, &routine_id)
                .expect("delete routine");

            create_routine(&db, &bot_id, "watch", "새 점검");
            db.finish_bot_run(&still_running, "FAILED", Some("boom"))
                .expect("finish old run");
            end_run(&db, &bot_id, &routine_id, "FAILED");
            end_run(&db, &bot_id, &routine_id, "FAILED");
            assert_eq!(notices(&db).len(), old, "{failures_before}");
            end_run(&db, &bot_id, &routine_id, "FAILED");
            let found = notices(&db);
            assert_eq!(found.len(), old + 1, "{failures_before}");
            assert!(found.iter().any(|item| item.title.ends_with("새 점검")));

            drop(db);
            fs::remove_dir_all(dir).expect("cleanup temp dir");
        }
    }
}
