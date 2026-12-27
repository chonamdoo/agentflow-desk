use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::turn_results::TurnResultArtifactInput;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-db-turn-results-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn open_seeded_db(label: &str) -> (PathBuf, DeskDb) {
    let dir = unique_temp_dir(label);
    let db_path = dir.join("agentflow.db");
    let mig_dir = af_desk_db::test_support::migrations_dir();
    let db = DeskDb::open(&db_path, Some(&mig_dir)).expect("open db");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
             VALUES ('p1', 'local', 'Alpha', 'alpha', '/tmp/tr-alpha', '2026-12-25T00:00:00Z', '2026-12-25T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, root_thread_id, created_at, updated_at)
             VALUES ('s1', 'p1', 'agent', '{\"kind\":\"human\"}', 'Build', 'wk1', '{\"kind\":\"repo\"}', 'fake', 'auto', 'idle', '/tmp/tr-alpha', 'th1', '2026-12-25T00:00:01Z', '2026-12-25T00:00:01Z')",
            [],
        )?;
        Ok(())
    })
    .expect("seed base rows");
    (dir, db)
}

#[test]
fn image_engine_cap_query_excludes_artifacts_with_item_id() {
    let (dir, db) = open_seeded_db("image-cap");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO artifacts (id, kind, name, media_type, path, size_bytes, project_id, session_id, thread_id, item_id, created_at)
             VALUES
             ('engine-img', 'image', 'test.png', 'image/png', 'artifacts/images/test.png', 100, 'p1', NULL, NULL, NULL, '2026-12-25T01:00:00Z'),
             ('turn-img', 'image', 'chart.png', 'image/png', 'artifacts/s1/results/chart.png', 100, 'p1', 's1', 'th1', 'it1', '2026-12-25T02:00:00Z'),
             ('item-only-img', 'image', 'other.png', 'image/png', 'artifacts/s1/results/other.png', 100, 'p1', 's1', NULL, 'it2', '2026-12-25T03:00:00Z'),
             ('doc-file', 'file', 'note.md', 'text/markdown', 'artifacts/s1/note.md', 50, 'p1', 's1', NULL, NULL, '2026-12-25T04:00:00Z')",
            [],
        )?;
        Ok(())
    })
    .expect("seed artifacts");

    let counted = db
        .list_image_engine_artifacts()
        .expect("list image engine artifacts");
    let ids: Vec<&str> = counted.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, vec!["engine-img"]);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn register_turn_results_is_idempotent_and_rejects_unsafe_paths() {
    let (dir, db) = open_seeded_db("idempotent");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO threads (session_id, id, created_at) VALUES ('s1', 'th1', '2026-12-25T00:00:01Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
             VALUES ('s1', 'it-ans', 'th1', 't1', 1, 'assistant_message', 'completed', '{}', '2026-12-25T00:00:02Z', '2026-12-25T00:00:02Z')",
            [],
        )?;
        Ok(())
    })
    .expect("seed item");

    let bad = TurnResultArtifactInput {
        kind: "file",
        name: "escape.md",
        media_type: "text/markdown",
        rel_path: "../escape.md",
        size_bytes: 5,
        sha256: None,
    };
    assert!(db.register_turn_results("s1", "t1", &[bad]).is_err());

    let ok_entry = TurnResultArtifactInput {
        kind: "file",
        name: "report.md",
        media_type: "text/markdown",
        rel_path: "artifacts/s1/results/report.md",
        size_bytes: 12,
        sha256: Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"),
    };
    let first = db
        .register_turn_results("s1", "t1", std::slice::from_ref(&ok_entry))
        .expect("first register");
    assert_eq!(first.inserted.len(), 1);
    assert_eq!(first.inserted[0].thread_id.as_deref(), Some("th1"));
    assert_eq!(first.inserted[0].item_id.as_deref(), Some("it-ans"));

    let second = db
        .register_turn_results("s1", "t1", &[ok_entry])
        .expect("second register");
    assert!(second.inserted.is_empty());
    assert_eq!(
        db.list_turn_artifacts(Some("s1"), None)
            .expect("list")
            .len(),
        1
    );

    let _ = fs::remove_dir_all(&dir);
}
