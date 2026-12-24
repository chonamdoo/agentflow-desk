use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("migrations")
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

#[cfg(unix)]
const FAKE_LAUNCHER: &str = "#!/bin/sh\nIFS= read -r af_fake_shebang < \"$0.body\"\ncase $af_fake_shebang in\n'#!/bin/sh') . \"$0.body\" ;;\n*) exec ${af_fake_shebang#??} \"$0.body\" \"$@\" ;;\nesac\n";

pub fn write_fake_script(path: &Path, body: &str) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
        _ => {}
    }
    #[cfg(unix)]
    if runs_through_launcher(body) {
        let mut stored = path.as_os_str().to_owned();
        stored.push(".body");
        fs::write(stored, body)?;
        if fs::hard_link(fake_launcher()?, path).is_ok() {
            return Ok(());
        }
    }
    fs::write(path, body)?;
    #[cfg(unix)]
    fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    Ok(())
}

#[cfg(unix)]
fn runs_through_launcher(body: &str) -> bool {
    let first = body.lines().next().unwrap_or_default();
    first == "#!/bin/sh"
        || (first.starts_with("#!") && !body.contains("__file__") && !body.contains("sys.argv[0]"))
}

#[cfg(unix)]
fn fake_launcher() -> io::Result<PathBuf> {
    static DRAFTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let binary = std::env::current_exe()?;
    let dir = binary.parent().ok_or(io::ErrorKind::NotFound)?;
    let version = sha2::Digest::finalize(<sha2::Sha256 as sha2::Digest>::new_with_prefix(
        FAKE_LAUNCHER,
    ));
    let path = dir.join(format!(
        "af-fake-launcher-{:02x}{:02x}",
        version[0], version[1]
    ));
    if !path.exists() {
        let draft = dir.join(format!(
            ".af-fake-launcher-{}-{}",
            std::process::id(),
            DRAFTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::write(&draft, FAKE_LAUNCHER)?;
        fs::set_permissions(&draft, std::os::unix::fs::PermissionsExt::from_mode(0o555))?;
        let linked = fs::hard_link(&draft, &path);
        fs::remove_file(&draft)?;
        match linked {
            Err(err) if err.kind() != io::ErrorKind::AlreadyExists => return Err(err),
            _ => {}
        }
    }
    Ok(path)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn fake_scripts_see_their_own_path_and_arguments() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("af-fake-script-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir)?;
        let fake = dir.join("fake");
        for (body, expected) in [
            (
                "#!/bin/sh\nprintf '%s|%s|%s' \"$0\" \"$#\" \"$2\"\n",
                format!("{}|2|b c", fake.display()),
            ),
            (
                "#!/usr/bin/env bash\nprintf '%s|%s' \"$#\" \"$2\"\n",
                "2|b c".to_string(),
            ),
        ] {
            write_fake_script(&fake, body)?;
            let output = std::process::Command::new(&fake)
                .args(["a", "b c"])
                .output()?;
            assert_eq!(output.status.code(), Some(0), "{body}");
            assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
        }
        write_fake_script(&fake, "#!/bin/sh\nexit 7\n")?;
        assert_eq!(std::process::Command::new(&fake).status()?.code(), Some(7));
        fs::remove_dir_all(dir)
    }
}
