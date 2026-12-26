use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, params};
use serde_json::json;

use af_desk_db::storage_maintenance::restore_offline_verified_backup_staged;
use af_desk_db::write_bots::AppendMemoryNoteInput;
use af_desk_db::{DbError, DeskDb};
use af_desk_db_base::storage_maintenance::{
    MemoryRestoreSnapshot, MemoryTombstoneRecord, VerifiedOfflineServerLock,
    reconcile_staged_memory_tombstones,
};

fn acquire_test_offline_lock(dir: &Path) -> VerifiedOfflineServerLock {
    let lock_path = dir.join("desk.server.lock");
    fs::write(&lock_path, format!("{}\n", std::process::id())).expect("write test server lock");
    VerifiedOfflineServerLock::verify_owned_lock_file(&lock_path).expect("verify test lock")
}

static SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "af-817-{label}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("migrations")
}

fn create_test_bot(db: &DeskDb, bot_id: &str, slug: &str) {
    db.upsert_provider_binding(
        &format!("bind-{bot_id}"),
        &json!({
            "harness": "codex",
            "model": "gpt-5",
            "authMode": "host_cli_login"
        }),
    )
    .expect("upsert binding");
    db.create_bot(&json!({
        "botId": bot_id,
        "slug": slug,
        "displayName": format!("Bot {slug}"),
        "kind": "assistant",
        "role": "Helper",
        "bindingId": format!("bind-{bot_id}")
    }))
    .expect("create bot");
}

#[test]
fn forgotten_memory_does_not_resurrect_after_backup_restore_and_reopen_while_normal_memory_persists()
 {
    let dir = unique_temp_dir("single-restore");
    let db_path = dir.join("agentflow.db");
    let backup_path = dir.join("backup-before-forget.db");

    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
    create_test_bot(&db, "bot-c55", "bot-c55");

    db.append_bot_memory_note(AppendMemoryNoteInput {
        bot_id: "bot-c55",
        note_id: "note-revoked",
        title: "Revoked Secret Note",
        body: "QAXREVOKED must never resurrect",
        pinned: true,
        priority: 10,
        expires_at: None,
        scope_ref: None,
    })
    .expect("append revoked note");

    db.append_bot_memory_note(AppendMemoryNoteInput {
        bot_id: "bot-c55",
        note_id: "note-normal",
        title: "Normal Retained Note",
        body: "QAXNORMAL stays across restore",
        pinned: false,
        priority: 5,
        expires_at: None,
        scope_ref: None,
    })
    .expect("append normal note");

    db.upsert_bot_chat_turn(
        "bot-c55",
        &json!({
            "conversationId": "conv-c55",
            "clientMessageId": "cm-1",
            "content": "hello"
        }),
    )
    .expect("create conversation");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_conversations \
                 SET resume_token = 'tok-stale-before-forget', \
                     resume_binding_hash = 'hash-stale-before-forget' \
                 WHERE conversation_id = 'conv-c55'",
            [],
        )?;
        Ok(())
    })
    .expect("seed resume token");

    let turn_before = db
        .prepare_bot_turn_context(
            "bot-c55",
            &json!({
                "conversationId": "conv-c55",
                "turnKey": "turn-before",
                "userText": "check memory"
            }),
        )
        .expect("prepare before forget");
    assert!(
        turn_before["memoryRenderedText"]
            .as_str()
            .unwrap_or("")
            .contains("QAXREVOKED")
    );
    let cached_key_before = turn_before["cacheKey"].clone();

    db.vacuum_into_verified(&backup_path)
        .expect("create backup before forget");

    let forgotten = db
        .forget_bot_memory_note("bot-c55", "note-revoked", 1)
        .expect("forget revoked note");
    assert_eq!(forgotten["tombstoneRev"], 2);

    db.with_conn(|conn| {
        let tok: Option<String> = conn.query_row(
            "SELECT resume_token FROM bot_conversations WHERE conversation_id = 'conv-c55'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(tok, None);
        Ok(())
    })
    .expect("forget clears active resume token");

    db.close().expect("close live db before offline restore");
    drop(db);
    let offline_lock = acquire_test_offline_lock(&dir);

    let ((), mem_report) = restore_offline_verified_backup_staged(
        &offline_lock,
        &db_path,
        &backup_path,
        Some(&migrations_dir()),
        |_, _| Ok(()),
    )
    .expect("restore older backup");
    assert_eq!(mem_report.preserved_tombstones, 1);
    assert_eq!(mem_report.purged_memory_notes, 1);
    assert_eq!(mem_report.cleared_resume_tokens, 1);
    assert_eq!(mem_report.bumped_memory_generations, 1);

    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen after restore");

    let listed_active = db
        .list_bot_memory_notes("bot-c55", false)
        .expect("list active after restore");
    let listed_all = db
        .list_bot_memory_notes("bot-c55", true)
        .expect("list all after restore");
    assert_eq!(listed_active.len(), 1);
    assert_eq!(listed_all.len(), 1);
    assert_eq!(listed_active[0]["noteId"], "note-normal");
    assert!(!listed_all.iter().any(|n| n["noteId"] == "note-revoked"));

    let pack_after = db
        .build_bot_memory_pack("bot-c55", None, None)
        .expect("pack after restore");
    let rendered_pack = pack_after["renderedText"].as_str().unwrap_or("");
    assert!(!rendered_pack.contains("QAXREVOKED"));
    assert!(rendered_pack.contains("QAXNORMAL"));

    let turn_after = db
        .prepare_bot_turn_context(
            "bot-c55",
            &json!({
                "conversationId": "conv-c55",
                "turnKey": "turn-after-restore",
                "userText": "check memory after restore",
                "cachedKey": cached_key_before
            }),
        )
        .expect("prepare after restore");
    assert_eq!(turn_after["cacheHit"], false);
    assert_eq!(turn_after["cacheMissReason"], "memory_generation_changed");
    let rendered_turn = turn_after["memoryRenderedText"].as_str().unwrap_or("");
    assert!(!rendered_turn.contains("QAXREVOKED"));
    assert!(rendered_turn.contains("QAXNORMAL"));
    assert_eq!(turn_after["memoryNoteIds"], json!(["note-normal"]));

    let resurrect_err = db
        .append_bot_memory_note(AppendMemoryNoteInput {
            bot_id: "bot-c55",
            note_id: "note-revoked",
            title: "Try Recreate",
            body: "QAXREVOKED again",
            pinned: false,
            priority: 0,
            expires_at: None,
            scope_ref: None,
        })
        .expect_err("re-appending forgotten note must fail");
    assert!(matches!(
        resurrect_err,
        DbError::Conflict {
            code: "note_forgotten",
            ..
        }
    ));

    db.with_conn(|conn| {
            let raw_count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM p4_bot_memory_notes WHERE bot_id = 'bot-c55' AND note_id = 'note-revoked'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(raw_count, 0);
            let tok: Option<String> = conn.query_row(
                "SELECT resume_token FROM bot_conversations WHERE conversation_id = 'conv-c55'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(tok, None);
            Ok(())
        })
        .expect("verify raw table and resume token cleared");

    drop(db);

    let reopened = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen db");
    let notes_reopened = reopened
        .list_bot_memory_notes("bot-c55", true)
        .expect("list after reopen");
    assert_eq!(notes_reopened.len(), 1);
    assert_eq!(notes_reopened[0]["noteId"], "note-normal");
    let pack_reopened = reopened
        .build_bot_memory_pack("bot-c55", None, None)
        .expect("pack after reopen");
    assert!(
        !pack_reopened["renderedText"]
            .as_str()
            .unwrap_or("")
            .contains("QAXREVOKED")
    );
    assert!(
        pack_reopened["renderedText"]
            .as_str()
            .unwrap_or("")
            .contains("QAXNORMAL")
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn two_hop_restore_through_backup_missing_bot_still_preserves_tombstone_and_blocks_second_restore()
{
    let dir = unique_temp_dir("two-hop-missing-bot");
    let db_path = dir.join("agentflow.db");
    let backup_before_bot2 = dir.join("backup-0-before-bot2.db");
    let backup_with_bot2 = dir.join("backup-1-with-bot2.db");

    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
    create_test_bot(&db, "bot-alpha", "bot-alpha");
    db.append_bot_memory_note(AppendMemoryNoteInput {
        bot_id: "bot-alpha",
        note_id: "alpha-keep",
        title: "Alpha Keep",
        body: "ALPHA_KEEP_TEXT",
        pinned: false,
        priority: 1,
        expires_at: None,
        scope_ref: None,
    })
    .expect("append alpha note");

    db.vacuum_into_verified(&backup_before_bot2)
        .expect("create backup 0 without bot-beta");

    create_test_bot(&db, "bot-beta", "bot-beta");
    db.append_bot_memory_note(AppendMemoryNoteInput {
        bot_id: "bot-beta",
        note_id: "beta-revoked",
        title: "Beta Revoked",
        body: "QAXREVOKED_BETA_TWO_HOP",
        pinned: true,
        priority: 9,
        expires_at: None,
        scope_ref: None,
    })
    .expect("append beta revoked");
    db.append_bot_memory_note(AppendMemoryNoteInput {
        bot_id: "bot-beta",
        note_id: "beta-normal",
        title: "Beta Normal",
        body: "BETA_NORMAL_TEXT",
        pinned: false,
        priority: 2,
        expires_at: None,
        scope_ref: None,
    })
    .expect("append beta normal");

    db.upsert_bot_chat_turn(
        "bot-beta",
        &json!({
            "conversationId": "conv-beta-null-resume",
            "clientMessageId": "cm-beta-1",
            "content": "hello beta"
        }),
    )
    .expect("create beta conversation with null resume fields");

    let turn_before_forget = db
        .prepare_bot_turn_context(
            "bot-beta",
            &json!({
                "conversationId": "conv-beta-null-resume",
                "turnKey": "beta-turn-before",
                "userText": "remember beta"
            }),
        )
        .expect("prepare before forget");
    let cached_key_before_forget = turn_before_forget["cacheKey"].clone();
    let gen_before_forget = turn_before_forget["memoryGeneration"].as_i64().unwrap();

    db.vacuum_into_verified(&backup_with_bot2)
        .expect("create backup 1 with bot-beta");

    db.forget_bot_memory_note("bot-beta", "beta-revoked", 1)
        .expect("forget beta-revoked");

    let turn_after_forget = db
        .prepare_bot_turn_context(
            "bot-beta",
            &json!({
                "conversationId": "conv-beta-null-resume",
                "turnKey": "beta-turn-after-forget",
                "userText": "remember beta after forget"
            }),
        )
        .expect("prepare after forget");
    let cached_key_after_forget = turn_after_forget["cacheKey"].clone();
    let gen_after_forget = turn_after_forget["memoryGeneration"].as_i64().unwrap();
    assert!(gen_after_forget > gen_before_forget);

    let epoch_after_forget: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT resume_epoch FROM bot_conversations WHERE conversation_id = 'conv-beta-null-resume'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .expect("read epoch after forget");
    assert!(epoch_after_forget >= 1);

    db.close().expect("close live db before hop 1");
    drop(db);
    let offline_lock = acquire_test_offline_lock(&dir);

    let ((), report_hop1) = restore_offline_verified_backup_staged(
        &offline_lock,
        &db_path,
        &backup_before_bot2,
        Some(&migrations_dir()),
        |_, _| Ok(()),
    )
    .expect("restore backup 0 without bot-beta must succeed and keep tombstone");
    assert_eq!(report_hop1.preserved_tombstones, 1);
    assert_eq!(report_hop1.purged_memory_notes, 0);

    {
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen after hop 1");
        db.with_conn(|conn| {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM bot_memory_tombstones WHERE bot_id = 'bot-beta' AND note_id = 'beta-revoked'",
                    [],
                    |r| r.get(0),
                )?;
                assert_eq!(count, 1);
                let gen_floor: i64 = conn.query_row(
                    "SELECT min_generation FROM bot_memory_generation_floors WHERE bot_id = 'bot-beta'",
                    [],
                    |r| r.get(0),
                )?;
                assert!(gen_floor >= gen_after_forget);
                let resume_floor: i64 = conn.query_row(
                    "SELECT min_resume_epoch FROM bot_conversation_resume_floors WHERE conversation_id = 'conv-beta-null-resume'",
                    [],
                    |r| r.get(0),
                )?;
                assert!(resume_floor >= epoch_after_forget);
                Ok(())
            })
            .expect("orphan tombstone and monotonic floors preserved after hop 1");
        db.close().expect("close db before hop 2");
    }

    let ((), report_hop2) = restore_offline_verified_backup_staged(
        &offline_lock,
        &db_path,
        &backup_with_bot2,
        Some(&migrations_dir()),
        |_, _| Ok(()),
    )
    .expect("restore backup 1 with bot-beta must purge forgotten note");
    assert_eq!(report_hop2.preserved_tombstones, 1);
    assert_eq!(report_hop2.purged_memory_notes, 1);
    assert!(report_hop2.bumped_resume_epochs >= 1);

    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen after hop 2");

    let beta_notes = db
        .list_bot_memory_notes("bot-beta", true)
        .expect("list beta notes after hop 2");
    assert_eq!(beta_notes.len(), 1);
    assert_eq!(beta_notes[0]["noteId"], "beta-normal");

    let beta_pack = db
        .build_bot_memory_pack("bot-beta", None, None)
        .expect("pack beta after hop 2");
    let rendered = beta_pack["renderedText"].as_str().unwrap_or("");
    assert!(!rendered.contains("QAXREVOKED_BETA_TWO_HOP"));
    assert!(rendered.contains("BETA_NORMAL_TEXT"));

    let turn_vs_before = db
        .prepare_bot_turn_context(
            "bot-beta",
            &json!({
                "conversationId": "conv-beta-null-resume",
                "turnKey": "beta-turn-hop2-vs-before",
                "userText": "check cache before",
                "cachedKey": cached_key_before_forget
            }),
        )
        .expect("prepare vs before forget");
    assert_eq!(turn_vs_before["cacheHit"], false);
    assert_eq!(
        turn_vs_before["cacheMissReason"],
        "memory_generation_changed"
    );

    let turn_vs_after = db
        .prepare_bot_turn_context(
            "bot-beta",
            &json!({
                "conversationId": "conv-beta-null-resume",
                "turnKey": "beta-turn-hop2-vs-after",
                "userText": "check cache after",
                "cachedKey": cached_key_after_forget
            }),
        )
        .expect("prepare vs after forget");
    assert_eq!(turn_vs_after["cacheHit"], false);
    assert_eq!(
        turn_vs_after["cacheMissReason"],
        "memory_generation_changed"
    );
    let gen_after_hop2 = turn_vs_after["memoryGeneration"].as_i64().unwrap();
    assert!(gen_after_hop2 > gen_after_forget);

    let epoch_after_hop2: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT resume_epoch FROM bot_conversations WHERE conversation_id = 'conv-beta-null-resume'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .expect("read epoch after hop 2");
    assert!(epoch_after_hop2 > epoch_after_forget);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn restore_unions_live_and_backup_tombstones_and_upgrades_legacy_fk_backup() {
    let dir = unique_temp_dir("union-and-legacy-fk");
    let db_path = dir.join("agentflow.db");
    let backup_path = dir.join("backup-legacy-fk.db");

    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
    create_test_bot(&db, "bot-union", "bot-union");
    db.append_bot_memory_note(AppendMemoryNoteInput {
        bot_id: "bot-union",
        note_id: "note-a",
        title: "Note A",
        body: "QAXREVOKED_A",
        pinned: false,
        priority: 1,
        expires_at: None,
        scope_ref: None,
    })
    .expect("append note-a");
    db.append_bot_memory_note(AppendMemoryNoteInput {
        bot_id: "bot-union",
        note_id: "note-b",
        title: "Note B",
        body: "QAXREVOKED_B",
        pinned: false,
        priority: 1,
        expires_at: None,
        scope_ref: None,
    })
    .expect("append note-b");
    db.append_bot_memory_note(AppendMemoryNoteInput {
        bot_id: "bot-union",
        note_id: "note-c",
        title: "Note C",
        body: "NORMAL_C",
        pinned: false,
        priority: 1,
        expires_at: None,
        scope_ref: None,
    })
    .expect("append note-c");

    db.forget_bot_memory_note("bot-union", "note-b", 1)
        .expect("forget note-b before backup");
    db.vacuum_into_verified(&backup_path)
        .expect("backup with note-b tombstone");

    {
        let conn =
            Connection::open(&backup_path).expect("open backup to simulate pre-migration fk");
        conn.execute_batch(
                "PRAGMA foreign_keys = OFF;
                 CREATE TABLE __legacy_bot_memory_tombstones (
                     bot_id text NOT NULL,
                     note_id text NOT NULL,
                     rev integer NOT NULL,
                     forgotten_at integer NOT NULL,
                     CONSTRAINT bot_memory_tombstones_pk PRIMARY KEY(bot_id, note_id),
                     CONSTRAINT fk_bot_memory_tombstones_bot_id_bots_bot_id_fk FOREIGN KEY (bot_id) REFERENCES bots(bot_id),
                     CONSTRAINT bot_memory_tombstones_rev_chk CHECK(rev >= 1),
                     CONSTRAINT bot_memory_tombstones_forgotten_at_chk CHECK(forgotten_at >= 0)
                 );
                 INSERT INTO __legacy_bot_memory_tombstones SELECT bot_id, note_id, rev, forgotten_at FROM bot_memory_tombstones;
                 DROP TABLE bot_memory_tombstones;
                 ALTER TABLE __legacy_bot_memory_tombstones RENAME TO bot_memory_tombstones;
                 DROP TABLE IF EXISTS bot_memory_generation_floors;
                 DROP TABLE IF EXISTS bot_conversation_resume_floors;
                 DELETE FROM __drizzle_migrations WHERE name = '20261213010000_bot_memory_tombstones_detached';
                 PRAGMA foreign_keys = ON;",
            )
            .expect("simulate pre-migration fk backup");
    }

    db.forget_bot_memory_note("bot-union", "note-a", 1)
        .expect("forget note-a after backup");
    create_test_bot(&db, "bot-future", "bot-future");
    db.append_bot_memory_note(AppendMemoryNoteInput {
        bot_id: "bot-future",
        note_id: "future-revoked",
        title: "Future Revoked",
        body: "QAXREVOKED_FUTURE",
        pinned: false,
        priority: 1,
        expires_at: None,
        scope_ref: None,
    })
    .expect("append future-revoked");
    db.forget_bot_memory_note("bot-future", "future-revoked", 1)
        .expect("forget future-revoked");

    db.close().expect("close live db before union restore");
    drop(db);
    let offline_lock = acquire_test_offline_lock(&dir);

    let ((), report) = restore_offline_verified_backup_staged(
        &offline_lock,
        &db_path,
        &backup_path,
        Some(&migrations_dir()),
        |_, _| Ok(()),
    )
    .expect("restore pre-migration fk backup with union and orphan tombstone");
    assert_eq!(report.preserved_tombstones, 3);
    assert_eq!(report.purged_memory_notes, 1);

    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen after union");

    let notes = db
        .list_bot_memory_notes("bot-union", true)
        .expect("list notes after union restore");
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0]["noteId"], "note-c");

    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT bot_id, note_id FROM bot_memory_tombstones ORDER BY bot_id ASC, note_id ASC",
        )?;
        let pairs: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(
            pairs,
            vec![
                ("bot-future".to_string(), "future-revoked".to_string()),
                ("bot-union".to_string(), "note-a".to_string()),
                ("bot-union".to_string(), "note-b".to_string()),
            ]
        );
        Ok(())
    })
    .expect("verify union of tombstones");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn reconcile_fails_closed_when_staged_db_lacks_tombstone_table() {
    let dir = unique_temp_dir("fail-closed");
    let staged_path = dir.join("staged-missing-table.db");
    {
        let conn = Connection::open(&staged_path).expect("create minimal db");
        conn.execute("CREATE TABLE bots (bot_id TEXT PRIMARY KEY)", params![])
            .expect("create bots table");
    }

    let snapshot = MemoryRestoreSnapshot {
        tombstones: vec![MemoryTombstoneRecord {
            bot_id: "bot-1".to_string(),
            note_id: "note-1".to_string(),
            rev: 2,
            forgotten_at: 1000,
        }],
        memory_generations: Default::default(),
        resume_epochs: Default::default(),
    };
    let err = reconcile_staged_memory_tombstones(&staged_path, &snapshot)
        .expect_err("missing bot_memory_tombstones table must fail closed");
    assert!(matches!(
        err,
        DbError::Conflict {
            code: "backup_verification_failed",
            ..
        }
    ));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn offline_restore_fails_closed_on_readonly_memory_md_and_preserves_original_until_writable() {
    let dir = unique_temp_dir("offline-readonly-memory-md");
    let db_path = dir.join("agentflow.db");
    let backup_path = dir.join("backup-offline.db");

    {
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
        create_test_bot(&db, "bot-off", "bot-off");
        db.append_bot_memory_note(AppendMemoryNoteInput {
            bot_id: "bot-off",
            note_id: "off-revoked",
            title: "Offline Revoked",
            body: "QAXREVOKED_OFFLINE",
            pinned: true,
            priority: 5,
            expires_at: None,
            scope_ref: None,
        })
        .expect("append revoked");
        db.append_bot_memory_note(AppendMemoryNoteInput {
            bot_id: "bot-off",
            note_id: "off-normal",
            title: "Offline Normal",
            body: "QAXNORMAL_OFFLINE",
            pinned: false,
            priority: 1,
            expires_at: None,
            scope_ref: None,
        })
        .expect("append normal");
        db.vacuum_into_verified(&backup_path)
            .expect("create backup");
        db.forget_bot_memory_note("bot-off", "off-revoked", 1)
            .expect("forget revoked");
        db.append_bot_memory_note(AppendMemoryNoteInput {
            bot_id: "bot-off",
            note_id: "off-live-only",
            title: "Live Only",
            body: "LIVE_ONLY_MARKER",
            pinned: false,
            priority: 1,
            expires_at: None,
            scope_ref: None,
        })
        .expect("append live-only note");
        db.close().expect("close live db");
    }

    let bot_dir = dir.join("bots").join("bot-off");
    fs::create_dir_all(&bot_dir).expect("mkdir bot dir");
    let memory_md = bot_dir.join("MEMORY.md");
    fs::write(&memory_md, "QAXREVOKED_OFFLINE stale file").expect("write stale MEMORY.md");
    let offline_lock = acquire_test_offline_lock(&dir);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&bot_dir, fs::Permissions::from_mode(0o555)).expect("chmod readonly");

        let err = restore_offline_verified_backup_staged(
            &offline_lock,
            &db_path,
            &backup_path,
            Some(&migrations_dir()),
            |_, _| Ok(()),
        )
        .expect_err("readonly bot dir must fail closed");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "projected_memory_cleanup_failed",
                ..
            }
        ));

        fs::set_permissions(&bot_dir, fs::Permissions::from_mode(0o755))
            .expect("restore permissions");
        assert_eq!(
            fs::read_to_string(&memory_md).expect("read preserved MEMORY.md"),
            "QAXREVOKED_OFFLINE stale file"
        );
        let check_db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen live db");
        let notes = check_db
            .list_bot_memory_notes("bot-off", true)
            .expect("list preserved live notes");
        assert!(notes.iter().any(|n| n["noteId"] == "off-live-only"));
        check_db.close().expect("close check db");
    }

    let ((), report) = restore_offline_verified_backup_staged(
        &offline_lock,
        &db_path,
        &backup_path,
        Some(&migrations_dir()),
        |_, _| Ok(()),
    )
    .expect("offline restore succeeds when writable");
    assert_eq!(report.preserved_tombstones, 1);
    assert_eq!(report.purged_memory_notes, 1);
    assert_eq!(report.cleared_projected_memory_files, 1);
    assert!(!memory_md.exists());

    let reopened = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen after restore");
    let notes = reopened
        .list_bot_memory_notes("bot-off", true)
        .expect("list after offline restore");
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0]["noteId"], "off-normal");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn restore_failure_preserves_original_live_db_and_projected_memory_md() {
    let dir = unique_temp_dir("failure-preserves-original");
    let db_path = dir.join("agentflow.db");
    let backup_path = dir.join("backup-orig.db");

    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
    create_test_bot(&db, "bot-keep", "bot-keep");
    db.append_bot_memory_note(AppendMemoryNoteInput {
        bot_id: "bot-keep",
        note_id: "keep-note",
        title: "Keep",
        body: "KEEP_BEFORE_FAIL",
        pinned: false,
        priority: 1,
        expires_at: None,
        scope_ref: None,
    })
    .expect("append keep note");
    db.vacuum_into_verified(&backup_path)
        .expect("create backup");
    db.append_bot_memory_note(AppendMemoryNoteInput {
        bot_id: "bot-keep",
        note_id: "live-post-backup",
        title: "Live Post Backup",
        body: "MUST_SURVIVE_FAILED_RESTORE",
        pinned: false,
        priority: 1,
        expires_at: None,
        scope_ref: None,
    })
    .expect("append live-only note");

    let bot_dir = dir.join("bots").join("bot-keep");
    fs::create_dir_all(&bot_dir).expect("mkdir bot dir");
    let memory_md = bot_dir.join("MEMORY.md");
    fs::write(&memory_md, "ORIGINAL_MEMORY_MD").expect("write MEMORY.md");

    db.close().expect("close live db");
    drop(db);
    let offline_lock = acquire_test_offline_lock(&dir);

    let err = restore_offline_verified_backup_staged(
        &offline_lock,
        &db_path,
        &backup_path,
        Some(&migrations_dir()),
        |_, _| {
            Err::<(), _>(DbError::Conflict {
                code: "backup_verification_failed",
                message: "simulated sanitization failure".to_string(),
            })
        },
    )
    .expect_err("failed sanitize must reject restore");
    assert!(matches!(
        err,
        DbError::Conflict {
            code: "backup_verification_failed",
            ..
        }
    ));

    assert_eq!(
        fs::read_to_string(&memory_md).expect("read MEMORY.md"),
        "ORIGINAL_MEMORY_MD"
    );
    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen live db");
    let notes = db
        .list_bot_memory_notes("bot-keep", true)
        .expect("list live notes");
    assert!(notes.iter().any(|n| n["noteId"] == "live-post-backup"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn offline_restore_requires_owned_desk_server_lock() {
    let dir = unique_temp_dir("offline-lock-guard");
    let db_path = dir.join("agentflow.db");
    let backup_path = dir.join("backup-lock.db");
    {
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
        create_test_bot(&db, "bot-lock", "bot-lock");
        db.vacuum_into_verified(&backup_path)
            .expect("create backup");
        db.close().expect("close db");
    }

    let missing_lock = dir.join("desk.server.lock");
    let err = VerifiedOfflineServerLock::verify_owned_lock_file(&missing_lock)
        .err()
        .expect("missing lock must fail");
    assert!(matches!(
        err,
        DbError::Conflict {
            code: "server_lock_required",
            ..
        }
    ));

    let wrong_name = dir.join("other.lock");
    fs::write(&wrong_name, format!("{}\n", std::process::id())).expect("write wrong name");
    let err = VerifiedOfflineServerLock::verify_owned_lock_file(&wrong_name)
        .err()
        .expect("wrong lock filename must fail");
    assert!(matches!(
        err,
        DbError::Conflict {
            code: "server_lock_required",
            ..
        }
    ));

    fs::write(&missing_lock, "99999999\n").expect("write foreign pid");
    let err = VerifiedOfflineServerLock::verify_owned_lock_file(&missing_lock)
        .err()
        .expect("foreign pid lock must fail");
    assert!(matches!(
        err,
        DbError::Conflict {
            code: "server_lock_required",
            ..
        }
    ));

    let owned_lock = acquire_test_offline_lock(&dir);
    fs::write(&missing_lock, "99999999\n").expect("overwrite lock with foreign pid");
    let err = restore_offline_verified_backup_staged(
        &owned_lock,
        &db_path,
        &backup_path,
        Some(&migrations_dir()),
        |_, _| Ok(()),
    )
    .expect_err("lost lock ownership must fail closed");
    assert!(matches!(
        err,
        DbError::Conflict {
            code: "server_lock_required",
            ..
        }
    ));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn recreating_bot_and_conversation_after_missing_bot_backup_respects_monotonic_floors() {
    let dir = unique_temp_dir("recreate-floors");
    let db_path = dir.join("agentflow.db");
    let backup_without_bot = dir.join("backup-0-without-bot.db");

    let (gen_after_forget, epoch_after_forget, cached_key_before_restore) = {
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
        create_test_bot(&db, "bot-anchor", "bot-anchor");
        db.vacuum_into_verified(&backup_without_bot)
            .expect("create backup 0 without bot-reborn");

        create_test_bot(&db, "bot-reborn", "bot-reborn");
        db.append_bot_memory_note(AppendMemoryNoteInput {
            bot_id: "bot-reborn",
            note_id: "reborn-revoked",
            title: "Reborn Revoked",
            body: "QAXREVOKED_REBORN",
            pinned: true,
            priority: 9,
            expires_at: None,
            scope_ref: None,
        })
        .expect("append revoked");
        db.upsert_bot_chat_turn(
            "bot-reborn",
            &json!({
                "conversationId": "conv-reborn",
                "clientMessageId": "cm-reborn-1",
                "content": "hello reborn"
            }),
        )
        .expect("create conv-reborn");
        db.forget_bot_memory_note("bot-reborn", "reborn-revoked", 1)
            .expect("forget reborn-revoked");

        let turn = db
            .prepare_bot_turn_context(
                "bot-reborn",
                &json!({
                    "conversationId": "conv-reborn",
                    "turnKey": "turn-before-restore",
                    "userText": "check before restore"
                }),
            )
            .expect("prepare before restore");
        let mem_gen = turn["memoryGeneration"].as_i64().expect("memoryGeneration");
        let cached_key = turn["cacheKey"].clone();
        let epoch: i64 = db
                .with_conn(|conn| {
                    Ok(conn.query_row(
                        "SELECT resume_epoch FROM bot_conversations WHERE conversation_id = 'conv-reborn'",
                        [],
                        |r| r.get(0),
                    )?)
                })
                .expect("read epoch");
        db.close().expect("close live db");
        (mem_gen, epoch, cached_key)
    };

    let offline_lock = acquire_test_offline_lock(&dir);
    let ((), report) = restore_offline_verified_backup_staged(
        &offline_lock,
        &db_path,
        &backup_without_bot,
        Some(&migrations_dir()),
        |_, _| Ok(()),
    )
    .expect("restore backup 0 without bot-reborn");
    assert_eq!(report.preserved_tombstones, 1);

    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen after restore");
    create_test_bot(&db, "bot-reborn", "bot-reborn");
    let reborn_bot = db.get_bot("bot-reborn").expect("get recreated bot");
    let gen_on_recreate = reborn_bot["memoryGeneration"]
        .as_i64()
        .expect("recreated memoryGeneration");
    assert!(gen_on_recreate > gen_after_forget);

    let err = db
        .append_bot_memory_note(AppendMemoryNoteInput {
            bot_id: "bot-reborn",
            note_id: "reborn-revoked",
            title: "Retry Revoked",
            body: "QAXREVOKED_REBORN",
            pinned: false,
            priority: 1,
            expires_at: None,
            scope_ref: None,
        })
        .expect_err("revoked note must stay blocked on recreated bot");
    assert!(matches!(
        err,
        DbError::Conflict {
            code: "note_forgotten",
            ..
        }
    ));

    db.upsert_bot_chat_turn(
        "bot-reborn",
        &json!({
            "conversationId": "conv-reborn",
            "clientMessageId": "cm-reborn-2",
            "content": "hello reborn again"
        }),
    )
    .expect("recreate conv-reborn");

    let epoch_on_recreate: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT resume_epoch FROM bot_conversations WHERE conversation_id = 'conv-reborn'",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("read recreated epoch");
    assert!(epoch_on_recreate > epoch_after_forget);

    let turn_after_recreate = db
        .prepare_bot_turn_context(
            "bot-reborn",
            &json!({
                "conversationId": "conv-reborn",
                "turnKey": "turn-after-recreate",
                "userText": "check after recreate",
                "cachedKey": cached_key_before_restore
            }),
        )
        .expect("prepare after recreate");
    assert_eq!(turn_after_recreate["cacheHit"], false);
    assert_eq!(
        turn_after_recreate["cacheMissReason"],
        "memory_generation_changed"
    );

    db.append_bot_memory_note(AppendMemoryNoteInput {
        bot_id: "bot-reborn",
        note_id: "reborn-new-note",
        title: "Fresh Note",
        body: "FRESH_REBORN_NOTE",
        pinned: false,
        priority: 1,
        expires_at: None,
        scope_ref: None,
    })
    .expect("append new note bumps floor");
    let (gen_after_append, floor_after_append): (i64, i64) = db
            .with_conn(|conn| {
                let g: i64 = conn.query_row(
                    "SELECT memory_generation FROM bots WHERE bot_id = 'bot-reborn'",
                    [],
                    |r| r.get(0),
                )?;
                let f: i64 = conn.query_row(
                    "SELECT min_generation FROM bot_memory_generation_floors WHERE bot_id = 'bot-reborn'",
                    [],
                    |r| r.get(0),
                )?;
                Ok((g, f))
            })
            .expect("read bumped gen and floor");
    assert!(gen_after_append > gen_on_recreate);
    assert_eq!(floor_after_append, gen_after_append);

    let (epoch_after_consume, resume_floor_after_consume): (i64, i64) = db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE bot_conversations SET resume_token = 'tok-reborn', resume_binding_hash = 'bind-hash' WHERE conversation_id = 'conv-reborn'",
                    [],
                )?;
                Ok(())
            })
            .and_then(|()| {
                db.consume_bot_conversation_resume_token("bot-reborn", "conv-reborn")?;
                db.with_conn(|conn| {
                    let e: i64 = conn.query_row(
                        "SELECT resume_epoch FROM bot_conversations WHERE conversation_id = 'conv-reborn'",
                        [],
                        |r| r.get(0),
                    )?;
                    let f: i64 = conn.query_row(
                        "SELECT min_resume_epoch FROM bot_conversation_resume_floors WHERE conversation_id = 'conv-reborn'",
                        [],
                        |r| r.get(0),
                    )?;
                    Ok((e, f))
                })
            })
            .expect("consume resume token bumps floor");
    assert!(epoch_after_consume > epoch_on_recreate);
    assert_eq!(resume_floor_after_consume, epoch_after_consume);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn adaptive_incremental_vacuum_pages_scales_with_freelist_and_stays_bounded() {
    use af_desk_db_base::storage_maintenance::{
        INCREMENTAL_VACUUM_MAX_PAGES, INCREMENTAL_VACUUM_PAGES, adaptive_incremental_vacuum_pages,
    };

    assert_eq!(
        adaptive_incremental_vacuum_pages(INCREMENTAL_VACUUM_PAGES, 0, 4096),
        0
    );
    assert_eq!(
        adaptive_incremental_vacuum_pages(INCREMENTAL_VACUUM_PAGES, 1024, 4096),
        INCREMENTAL_VACUUM_PAGES
    );
    assert_eq!(
        adaptive_incremental_vacuum_pages(INCREMENTAL_VACUUM_PAGES, 64, 4096),
        64
    );
    assert_eq!(
        adaptive_incremental_vacuum_pages(INCREMENTAL_VACUUM_PAGES, 4096, 4096),
        INCREMENTAL_VACUUM_PAGES * 8
    );
    assert_eq!(
        adaptive_incremental_vacuum_pages(INCREMENTAL_VACUUM_PAGES, 16_384, 4096),
        INCREMENTAL_VACUUM_PAGES * 16
    );
    assert_eq!(
        adaptive_incremental_vacuum_pages(INCREMENTAL_VACUUM_PAGES, 65_536, 4096),
        INCREMENTAL_VACUUM_MAX_PAGES
    );
    assert_eq!(
        adaptive_incremental_vacuum_pages(INCREMENTAL_VACUUM_PAGES, 8192, 16_384),
        512
    );
}

#[test]
fn adaptive_incremental_vacuum_reclaims_large_freelist_with_adaptive_tiers() {
    use af_desk_db_base::storage_maintenance::{
        INCREMENTAL_VACUUM_PAGES, SHORT_LIVED_SQLITE_CACHE_SIZE_KIB,
        configure_short_lived_cache_size, vacuum_into_verified_from_path,
    };
    use rusqlite::OpenFlags;

    let dir = unique_temp_dir("adaptive-inc-vacuum");
    let db_path = dir.join("agentflow.db");
    let backup_path = dir.join("backup.db");
    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");

    let long_lived_cache: i64 = db
        .with_conn(|conn| Ok(conn.query_row("PRAGMA cache_size;", [], |r| r.get(0))?))
        .expect("read long-lived cache_size");
    assert_ne!(long_lived_cache, SHORT_LIVED_SQLITE_CACHE_SIZE_KIB);

    db.with_conn(|conn| {
        conn.execute_batch("CREATE TABLE vac_scratch (id INTEGER PRIMARY KEY, payload BLOB);")?;
        let tx = conn.unchecked_transaction()?;
        for id in 0..68i64 {
            tx.execute(
                "INSERT INTO vac_scratch (id, payload) VALUES (?1, zeroblob(1048576))",
                params![id],
            )?;
        }
        tx.commit()?;
        conn.execute("DELETE FROM vac_scratch;", [])?;
        Ok(())
    })
    .expect("seed freelist");

    let read_freelist = || -> i64 {
        db.with_conn(|conn| Ok(conn.query_row("PRAGMA freelist_count;", [], |r| r.get(0))?))
            .expect("read freelist_count")
    };

    let initial_freelist = read_freelist();
    assert!(initial_freelist >= 16_384);

    let ran_large = db
        .run_incremental_vacuum_adaptive(INCREMENTAL_VACUUM_PAGES)
        .expect("large adaptive vacuum");
    assert!(ran_large);
    let after_large = read_freelist();
    assert_eq!(
        initial_freelist - after_large,
        INCREMENTAL_VACUUM_PAGES * 16
    );
    assert!(after_large < 16_384);

    let ran_medium = db
        .run_incremental_vacuum_adaptive(INCREMENTAL_VACUUM_PAGES)
        .expect("medium adaptive vacuum");
    assert!(ran_medium);
    let after_medium = read_freelist();
    assert_eq!(after_large - after_medium, INCREMENTAL_VACUUM_PAGES * 8);

    let meta = vacuum_into_verified_from_path(&db_path, &backup_path).expect("vacuum into");
    assert!(meta.integrity_ok);
    assert!(meta.foreign_keys_ok);

    let ro = Connection::open_with_flags(&backup_path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    configure_short_lived_cache_size(&ro).expect("set short-lived cache_size");
    let ro_cache: i64 = ro
        .query_row("PRAGMA cache_size;", [], |r| r.get(0))
        .expect("read short-lived cache_size");
    assert_eq!(ro_cache, SHORT_LIVED_SQLITE_CACHE_SIZE_KIB);
    drop(ro);

    let long_lived_cache_after: i64 = db
        .with_conn(|conn| Ok(conn.query_row("PRAGMA cache_size;", [], |r| r.get(0))?))
        .expect("re-read long-lived cache_size");
    assert_eq!(long_lived_cache_after, long_lived_cache);

    let _ = fs::remove_dir_all(&dir);
}
