use crate::DeskDb;
use crate::personal_connections::ensure_schema;

#[test]
fn ensure_schema_omits_redundant_approval_id_index() {
    let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db");
    db.with_conn(|conn| {
            ensure_schema(conn)?;
            let redundant_count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'personal_action_approval_idx'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(redundant_count, 0);

            let mut stmt = conn.prepare("PRAGMA index_list('personal_action_approvals')")?;
            let indexes: Vec<(String, i64)> = stmt
                .query_map([], |r| Ok((r.get(1)?, r.get(2)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            assert!(indexes.iter().any(|(name, unique)| {
                name == "personal_action_dedup_idx" && *unique == 0
            }));
            assert!(indexes.iter().any(|(name, unique)| {
                name == "personal_action_conn_state_idx" && *unique == 0
            }));
            assert!(indexes.iter().any(|(name, unique)| {
                if *unique != 1 {
                    return false;
                }
                let Ok(mut info) = conn.prepare(&format!("PRAGMA index_info('{name}')")) else {
                    return false;
                };
                let cols: Vec<String> = info
                    .query_map([], |r| r.get(2))
                    .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
                    .unwrap_or_default();
                cols == ["approval_id"]
            }));

            let detail: String = conn.query_row(
                "EXPLAIN QUERY PLAN SELECT device_scope FROM personal_action_approvals WHERE approval_id = ?1",
                ["ap-1"],
                |r| r.get(3),
            )?;
            assert!(
                detail.contains("USING INDEX sqlite_autoindex_personal_action_approvals_"),
                "unexpected query plan: {detail}"
            );
            Ok(())
        })
        .expect("verify personal_action_approvals indexes");
}
