use std::path::{Path, PathBuf};

pub fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("migrations")
}

pub fn open_existing_install_in_memory() -> crate::DeskDb {
    let db = crate::DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    db.ensure_limit_resume_install_origin(
        crate::settings::LimitResumeInstallOrigin::VerifiedExistingInstall,
    )
    .expect("record install origin");
    db
}

pub fn seed_room_bots(db: &crate::DeskDb, ids: &[&str]) {
    for id in ids {
        db.create_bot(&serde_json::json!({"botId":id, "slug":id, "displayName":id}))
            .expect("create room member");
    }
}

pub fn report_qa_attempt_with_evidence_at(
    db: &crate::DeskDb,
    request_id: Option<&str>,
    platform: Option<&str>,
    attempt: Option<i64>,
    input: &serde_json::Value,
    commit_mono_ms: i64,
) -> Result<serde_json::Value, crate::DbError> {
    db.report_qa_attempt_with_evidence_at(request_id, platform, attempt, input, commit_mono_ms)
}

pub fn report_qa_attempt_with_evidence_files_at(
    db: &crate::DeskDb,
    request_id: Option<&str>,
    platform: Option<&str>,
    attempt: Option<i64>,
    input: &serde_json::Value,
    evidence_root: &std::path::Path,
    commit_then_pre_update_mono_ms: (i64, i64),
) -> Result<serde_json::Value, crate::DbError> {
    db.report_qa_attempt_with_evidence_files_at(
        request_id,
        platform,
        attempt,
        input,
        evidence_root,
        commit_then_pre_update_mono_ms,
    )
}

pub const FUTURE_MIGRATION: &str = "29990101000000_future";

pub fn newer_migrations_dir(root: &Path) -> PathBuf {
    let newer = root.join("newer-migrations");
    for entry in std::fs::read_dir(migrations_dir()).expect("read migrations dir") {
        let entry = entry.expect("migration entry");
        let sql = entry.path().join("migration.sql");
        if sql.is_file() {
            let dir = newer.join(entry.file_name());
            std::fs::create_dir_all(&dir).expect("create migration dir");
            std::fs::copy(sql, dir.join("migration.sql")).expect("copy migration");
        }
    }
    let future = newer.join(FUTURE_MIGRATION);
    std::fs::create_dir_all(&future).expect("create future migration dir");
    std::fs::write(
        future.join("migration.sql"),
        "CREATE TABLE future_only (value TEXT NOT NULL);",
    )
    .expect("write future migration");
    newer
}

pub fn seed_crashed_newer_db(root: &Path, db_path: &Path) -> PathBuf {
    let newer = newer_migrations_dir(root);
    let source = root.join("newer-live.sqlite");
    let db = crate::DeskDb::open(&source, Some(&newer)).expect("newer server opens");
    db.close().expect("checkpoint schema");
    db.with_conn(|conn| {
        conn.execute_batch("INSERT INTO future_only VALUES ('wal-1'), ('wal-2'), ('wal-3');")?;
        Ok(())
    })
    .expect("write rows after the checkpoint");
    for suffix in ["", "-wal"] {
        std::fs::copy(
            format!("{}{suffix}", source.display()),
            format!("{}{suffix}", db_path.display()),
        )
        .expect("copy files of a crashed server");
    }
    newer
}

pub fn future_rows(db_path: &Path, newer: &Path) -> i64 {
    crate::DeskDb::open(db_path, Some(newer))
        .expect("newer server opens")
        .with_conn(|conn| {
            Ok(conn.query_row("SELECT count(*) FROM future_only", [], |row| row.get(0))?)
        })
        .expect("count rows")
}

pub fn db_file_bytes(db_path: &Path) -> (Vec<u8>, Option<Vec<u8>>) {
    (
        std::fs::read(db_path).expect("read database"),
        std::fs::read(format!("{}-wal", db_path.display())).ok(),
    )
}
