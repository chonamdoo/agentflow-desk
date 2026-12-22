#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::doctor_probe::probe_readonly;
use af_desk_db::migrate::find_migrations_dir;
use af_desk_db::rusqlite::params;
use sha2::{Digest, Sha256};
use uuid::Uuid;

struct TempDirGuard {
    path: PathBuf,
    locked_files: Vec<PathBuf>,
}

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "af-doctor-probe-{label}-{nanos}-{}",
            Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        Self {
            path: dir,
            locked_files: Vec::new(),
        }
    }

    fn track_locked_file(&mut self, path: PathBuf) {
        self.locked_files.push(path);
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(0o755));
            for file in &self.locked_files {
                let _ = fs::set_permissions(file, fs::Permissions::from_mode(0o644));
            }
        }
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn migrations_dir() -> PathBuf {
    find_migrations_dir(None).expect("locate drizzle migrations dir")
}

fn sha256_file(path: &Path) -> String {
    let bytes = fs::read(path).expect("read file for sha256");
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    format!("{:x}", hasher.finalize())
}

fn sorted_dir_entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("read dir")
        .map(|entry| {
            entry
                .expect("dir entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

fn seed_sample_rows(db: &DeskDb) {
    db.with_conn(|conn| {
        let now_ms = 1_796_000_000_000i64;
        let now_iso = "2026-12-03T00:00:00Z";
        conn.execute(
            "INSERT INTO bots (
                bot_id, slug, display_name, kind, role, soul_sha256,
                autonomy_level, exec_tier, policy_epoch, state, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, 1, 1, 'active', ?7, ?7)",
            params![
                "bot-1",
                "doctor-bot",
                "Doctor Bot",
                "specialist",
                "worker",
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                now_ms
            ],
        )?;
        conn.execute(
            "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?4)",
            params!["conv-1", "bot-1", "Checkup", now_ms],
        )?;
        conn.execute(
            "INSERT INTO bot_chat_messages (
                message_id, conversation_id, bot_id, seq, role, content, created_at, phase
            ) VALUES (?1, ?2, ?3, 1, 'assistant', ?4, ?5, 'done')",
            params![
                "msg-1",
                "conv-1",
                "bot-1",
                "sk-ant-api03-TESTSECRETVALUE1234567890abcdef",
                now_ms
            ],
        )?;
        conn.execute(
            "INSERT INTO bot_chat_messages (
                message_id, conversation_id, bot_id, seq, role, content, created_at, phase
            ) VALUES (?1, ?2, ?3, 2, 'assistant', ?4, ?5, 'pending')",
            params!["msg-2", "conv-1", "bot-1", "working", now_ms + 1],
        )?;
        conn.execute(
            "INSERT INTO p4_rooms (
                room_id, name, mode, state, turn_seq, policy_epoch, max_hops,
                chain_token_budget, pending_is_lease_retry, pending_pipeline_targets_json,
                pending_pipeline_index, standup_next_index, lease_retry_count,
                interrupt_requested, ingress_queue_json, recent_route_timestamps_json,
                hops, created_at, updated_at
            ) VALUES (
                'room-1', 'Triage Room', 'coordinator', 'IDLE', 0, 1, 4,
                50000, 0, '[]', 0, 0, 0, 0, '[]', '[]', 0, ?1, ?1
            )",
            params![now_ms],
        )?;
        conn.execute(
            "INSERT INTO usage_ledger (
                session_id, turn_id, thread_id, provider, model, role, source,
                input_tokens, output_tokens, ts, updated_at
            ) VALUES (
                'sess-1', 'turn-1', 'thread-1', 'claude', 'claude-sonnet', 'worker', 'chat',
                100, 50, ?1, ?1
            )",
            params![now_iso],
        )?;
        conn.execute(
            "INSERT INTO qa_nodes (
                node_id, session_id, label, platforms_json, project_ids_json,
                state, created_at, updated_at
            ) VALUES
                ('node-active', 'qs-1', 'Mac Mini', '[\"ios\"]', '[]', 'active', ?1, ?1),
                ('node-revoked', 'qs-2', 'Old Mac', '[\"android\"]', '[]', 'revoked', ?1, ?1)",
            params![now_iso],
        )?;
        conn.execute(
            "INSERT INTO qa_job_leases (
                lease_id, request_id, platform, attempt, node_id, granted_at,
                expires_mono_ms, last_heartbeat_at, state
            ) VALUES
                ('lease-1', 'req-1', 'ios', 1, 'node-active', ?1, 60000, ?1, 'active'),
                ('lease-2', 'req-2', 'android', 1, 'node-active', ?1, 60000, ?1, 'released')",
            params![now_iso],
        )?;
        Ok(())
    })
    .expect("seed sample rows");
}

fn seed_sample_db(db_path: &Path) {
    let mig_dir = migrations_dir();
    let db = DeskDb::open(db_path, Some(&mig_dir)).expect("open seeded desk db");
    seed_sample_rows(&db);
    db.close().expect("checkpoint and close");
}

#[test]
fn missing_db_is_not_created_and_reports_absent() {
    let guard = TempDirGuard::new("missing");
    let absent_dir = guard.path.join("never-created-dir");
    let db_path = absent_dir.join("agentflow.db");

    let report = probe_readonly(&db_path, Some(&migrations_dir()));

    assert!(!report.exists);
    assert!(!report.readable);
    assert!(!report.quick_check_ok);
    assert!(report.error.is_some());
    assert!(!db_path.exists());
    assert!(!absent_dir.exists());
}

#[test]
fn readonly_probe_leaves_mtime_size_sha256_and_sidecars_unchanged_even_on_0444_0555() {
    let mut guard = TempDirGuard::new("immutable");
    let db_path = guard.path.join("agentflow.db");
    seed_sample_db(&db_path);

    let before_meta = fs::metadata(&db_path).expect("db metadata before");
    let before_size = before_meta.len();
    let before_mtime = before_meta.modified().expect("mtime before");
    let before_sha = sha256_file(&db_path);
    let before_entries = sorted_dir_entries(&guard.path);

    let writable_report = probe_readonly(&db_path, Some(&migrations_dir()));
    assert!(writable_report.exists);
    assert!(writable_report.readable);
    assert!(writable_report.quick_check_ok);
    assert!(writable_report.error.is_none());
    assert!(writable_report.migrations_table_present);
    assert!(writable_report.applied_migrations > 0);
    assert!(writable_report.missing_migrations.is_empty());
    assert_eq!(writable_report.tables.bots, 1);
    assert_eq!(writable_report.tables.conversations, 1);
    assert_eq!(writable_report.tables.open_bot_messages, 1);
    assert_eq!(writable_report.tables.rooms, 1);
    assert_eq!(writable_report.tables.usage_ledger_rows, 1);
    assert_eq!(writable_report.tables.active_qa_nodes, 1);
    assert_eq!(writable_report.tables.active_qa_leases, 1);
    assert_eq!(writable_report.storage.db_bytes, before_size);
    assert!(writable_report.storage.free_disk_bytes.is_some());
    let meta = writable_report
        .metadata
        .as_ref()
        .expect("metadata snapshot present");
    assert_eq!(
        meta.latest_bot_conversation_created_at,
        Some(1_796_000_000_000)
    );
    assert_eq!(meta.titled_bot_conversations, Some(1));
    assert_eq!(meta.rooms_pending_lease_retry, Some(0));
    assert_eq!(meta.total_room_lease_retry_count, Some(0));
    assert_eq!(meta.rooms_with_recent_route_timestamps, Some(0));

    let mid_meta = fs::metadata(&db_path).expect("db metadata mid");
    assert_eq!(mid_meta.len(), before_size);
    assert_eq!(mid_meta.modified().expect("mtime mid"), before_mtime);
    assert_eq!(sha256_file(&db_path), before_sha);
    assert_eq!(sorted_dir_entries(&guard.path), before_entries);

    let serialized = serde_json::to_string(&writable_report).expect("serialize probe report");
    assert!(af_redact::inspect_text_clean(&serialized).is_ok());
    assert!(!serialized.contains("TESTSECRETVALUE"));
    assert!(!serialized.contains("Checkup"));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        guard.track_locked_file(db_path.clone());
        fs::set_permissions(&db_path, fs::Permissions::from_mode(0o444)).expect("chmod 0444 db");
        fs::set_permissions(&guard.path, fs::Permissions::from_mode(0o555))
            .expect("chmod 0555 dir");

        let locked_report = probe_readonly(&db_path, Some(&migrations_dir()));
        assert!(locked_report.exists);
        assert!(locked_report.readable);
        assert!(locked_report.quick_check_ok);
        assert!(locked_report.error.is_none());
        assert_eq!(locked_report.tables, writable_report.tables);
        assert!(locked_report.missing_migrations.is_empty());

        let after_meta = fs::metadata(&db_path).expect("db metadata after");
        assert_eq!(after_meta.len(), before_size);
        assert_eq!(after_meta.modified().expect("mtime after"), before_mtime);
        assert_eq!(sha256_file(&db_path), before_sha);
        assert_eq!(sorted_dir_entries(&guard.path), before_entries);
    }
}

#[test]
fn live_writer_open_db_probe_leaves_dir_entries_and_db_wal_sha256_unchanged() {
    let guard = TempDirGuard::new("live-writer");
    let db_path = guard.path.join("agentflow.db");
    let mig_dir = migrations_dir();
    let live_db = DeskDb::open(&db_path, Some(&mig_dir)).expect("open live writer db");
    seed_sample_rows(&live_db);

    let wal_path = guard.path.join("agentflow.db-wal");
    assert!(wal_path.is_file());
    assert!(fs::metadata(&wal_path).expect("wal meta").len() > 0);

    let before_entries = sorted_dir_entries(&guard.path);
    let before_db_sha = sha256_file(&db_path);
    let before_wal_sha = sha256_file(&wal_path);

    let report = probe_readonly(&db_path, Some(&mig_dir));

    assert!(report.exists);
    assert!(report.readable);
    assert!(report.quick_check_ok);
    assert!(report.error.is_none());
    assert_eq!(report.tables.bots, 1);
    assert_eq!(report.tables.conversations, 1);
    assert_eq!(report.tables.open_bot_messages, 1);
    assert_eq!(report.tables.usage_ledger_rows, 1);
    assert!(report.storage.wal_exists);
    assert!(report.storage.wal_bytes > 0);

    assert_eq!(sorted_dir_entries(&guard.path), before_entries);
    assert_eq!(sha256_file(&db_path), before_db_sha);
    assert_eq!(sha256_file(&wal_path), before_wal_sha);

    drop(live_db);
}

#[test]
fn corrupt_db_reports_quick_check_failed() {
    let guard = TempDirGuard::new("corrupt");
    let db_path = guard.path.join("agentflow.db");
    fs::write(&db_path, b"corrupted non-sqlite payload bytes 1234567890").expect("write corrupt");

    let before_sha = sha256_file(&db_path);
    let report = probe_readonly(&db_path, Some(&migrations_dir()));

    assert!(report.exists);
    assert!(!report.quick_check_ok);
    assert!(report.error.is_some());
    assert_eq!(sha256_file(&db_path), before_sha);
}

#[test]
fn missing_migration_is_detected_without_mutating_db() {
    let guard = TempDirGuard::new("missing-mig");
    let db_path = guard.path.join("agentflow.db");
    seed_sample_db(&db_path);

    let synthetic_migs = guard.path.join("synthetic-migrations");
    let extra_mig = synthetic_migs.join("20990101000000_synthetic_probe_check");
    fs::create_dir_all(&extra_mig).expect("create synthetic migration dir");
    fs::write(
        extra_mig.join("migration.sql"),
        "CREATE TABLE synthetic_probe_only (id INTEGER PRIMARY KEY);",
    )
    .expect("write synthetic sql");

    let before_sha = sha256_file(&db_path);
    let before_mtime = fs::metadata(&db_path)
        .expect("meta")
        .modified()
        .expect("mtime");

    let report = probe_readonly(&db_path, Some(&synthetic_migs));

    assert!(report.exists);
    assert!(report.readable);
    assert!(report.quick_check_ok);
    assert_eq!(report.expected_migrations, Some(1));
    assert_eq!(
        report.missing_migrations,
        vec!["20990101000000_synthetic_probe_check".to_string()]
    );
    assert_eq!(sha256_file(&db_path), before_sha);
    assert_eq!(
        fs::metadata(&db_path)
            .expect("meta after")
            .modified()
            .expect("mtime after"),
        before_mtime
    );
}

#[test]
fn unknown_migration_is_reported_without_mutating_db() {
    let guard = TempDirGuard::new("unknown-mig");
    let db_path = guard.path.join("agentflow.db");
    let newer = af_desk_db::test_support::seed_crashed_newer_db(&guard.path, &db_path);
    assert_eq!(af_desk_db::test_support::future_rows(&db_path, &newer), 3);
    let before_sha = sha256_file(&db_path);

    let older = probe_readonly(&db_path, Some(&migrations_dir()));
    assert_eq!(
        older.unknown_migrations,
        [af_desk_db::test_support::FUTURE_MIGRATION]
    );
    let same = probe_readonly(&db_path, Some(&newer));
    assert!(same.error.is_none());
    assert!(same.unknown_migrations.is_empty());
    assert_eq!(sha256_file(&db_path), before_sha);
}

#[test]
fn invalid_explicit_migrations_dir_fails_closed() {
    let guard = TempDirGuard::new("bad-mig-dir");
    let db_path = guard.path.join("agentflow.db");
    seed_sample_db(&db_path);
    let nonexistent = guard.path.join("no-such-migrations");

    let report = probe_readonly(&db_path, Some(&nonexistent));

    assert!(!report.quick_check_ok);
    assert!(report.error.is_some());
}
