# SQL & Migration Review Rules

Focus on injection, data loss, locking, and transactional safety.

- **SQL injection**: Flag string-concatenated or interpolated values in queries, dynamic identifiers without strict allowlist validation, and unsafe `ORDER BY`/`LIMIT` construction.
- **Destructive & locking migrations**: Flag `DROP TABLE`/`DROP COLUMN`, `DELETE`/`UPDATE` without `WHERE`, non-nullable columns added without defaults on populated tables, and long-held table locks without safe rollout.
- **Transaction & idempotency**: Check missing transactions across multi-statement state mutations, race conditions on check-then-insert (prefer `ON CONFLICT` / unique constraints), and non-idempotent backfill scripts.
- **Query bounds & indexes**: Flag unbounded `SELECT` queries without `LIMIT`, N+1 loops, and `WHERE`/`JOIN` filters on unindexed high-cardinality columns.
