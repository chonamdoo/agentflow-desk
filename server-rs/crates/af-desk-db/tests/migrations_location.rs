#![forbid(unsafe_code)]

use std::fs;

use af_desk_db::DeskDb;
use af_desk_db::migrate::find_migrations_dir;
use af_desk_db::test_support::migrations_dir;

#[test]
fn migrations_live_in_af_desk_db_crate_and_resolve_without_legacy_ts_folder() {
    let dir = migrations_dir();
    assert!(dir.is_dir(), "missing migrations dir: {}", dir.display());
    assert!(dir.ends_with("af-desk-db/migrations"));
    assert!(dir.join("20261107084614_init/migration.sql").is_file());
    assert!(
        dir.join("20261107130416_factory_loop/migration.sql")
            .is_file()
    );

    let resolved = find_migrations_dir(None).expect("default migrations dir");
    assert_eq!(
        fs::canonicalize(&resolved).expect("canonical resolved"),
        fs::canonicalize(&dir).expect("canonical crate migrations")
    );

    let db = DeskDb::open_in_memory(None).expect("open with default migrations dir");
    db.with_conn(|conn| {
        let applied: i64 =
            conn.query_row("SELECT COUNT(*) FROM __drizzle_migrations", [], |r| {
                r.get(0)
            })?;
        let folders = fs::read_dir(&dir)
            .expect("read migrations dir")
            .filter_map(Result::ok)
            .filter(|e| e.path().join("migration.sql").is_file())
            .count();
        assert_eq!(applied, i64::try_from(folders).expect("folder count"));
        Ok(())
    })
    .expect("count applied migrations");
}
