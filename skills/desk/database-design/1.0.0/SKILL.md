---
name: database-design
description: "Design and review relational (PostgreSQL, MySQL, SQLite) and NoSQL (MongoDB, Redis, DynamoDB, Cassandra) schemas, indexes, transactions, concurrency, caching, zero-downtime migrations, and query plans. Not for UI or pure HTTP APIs."
license: MIT
metadata:
  version: "1.0.0"
  author: "agentflow-desk"
---

# Database Design

Design, evolve, and review relational and non-relational stores from measured workloads, concurrency races, and failure modes rather than abstract entity diagrams.

## Scope and precedence

- Applies to data modeling, relational and NoSQL engine selection, indexing, caching, query-plan tuning, transactions, concurrency control, zero-downtime migrations, multi-tenant isolation, and cross-store sync.
- Excludes UI layout and pure HTTP wire-contract tasks unless persistence changes.
- Repository migration conventions, pinned engine versions, and approved ADRs override generic defaults. Resolve the actual engine version, driver, ORM, and pooler mode from the repository before writing DDL or queries.

## 1. Inspect raw inputs first

Start from primary artifacts rather than summarized specs or ORM classes alone:

1. **Actual schema and migrations**: read committed SQL migrations, live DDL dumps, or collection/table definitions, not only ORM models, because deployed schemas drift from code.
2. **Live query and storage telemetry** (existing systems): inspect generated SQL or commands, slow-query logs, `pg_stat_statements` or `performance_schema`, `pg_stat_user_indexes`, Redis `SLOWLOG`/memory stats, or NoSQL throttling metrics before adding indexes or rewriting queries.
3. **Workload physics**: record read/write ratios, peak QPS, hot rows or keys (global counters, popular tenants, viral items), cardinality and skew, payload sizes, growth curves, and retention or erasure rules.
4. **Runtime topology**: confirm exact engine version, connection pooler mode (such as PgBouncer transaction pooling), read-replica lag tolerance, cache topology, and rolling-deploy overlap.

State any missing input as an explicit assumption and scope the design to it.

## 2. Universal principles (engine-agnostic)

- **Access-pattern-first modeling**: write an access-pattern table (operation, QPS/ratio, filter and sort keys, expected items touched, consistency and latency budget) before defining tables, collections, or keys.
- **Avoid hot rows, hot keys, and hot partitions**: single shared counters, locked global sequences, and low-cardinality partition keys serialize writes. Shard hot counters into buckets, add write-sharding suffixes for skewed keys, or aggregate asynchronously when exact real-time totals are unneeded.
- **Control races with storage primitives**: enumerate concrete races (lost update, double-spend, duplicate webhook, check-then-act write skew, deadlock) and enforce each atomically via unique constraints, conditional writes (CAS), explicit locks in deterministic ascending key order, or serialization retries. Preflight `EXISTS` checks do not stop concurrent writes.
- **Keep transactions short and local**: never run external HTTP calls, RPCs, broker publishes, email sends, or LLM requests inside an open transaction. Long transactions hold locks, exhaust pools, and stall MVCC cleanup.
- **Idempotency and durable cross-store sync**:
  - Guard retryable writes with an atomic unique key (such as `(tenant_id, scope, idempotency_key)`) plus a request fingerprint to reject mismatched reuse.
  - Sync secondary stores, caches, and brokers via a transactional outbox (commit state and event together, relay at-least-once to idempotent consumers) or CDC (Debezium, change streams, DynamoDB Streams) rather than best-effort dual writes.
- **Cursor/keyset pagination**: replace deep `OFFSET`/`SKIP` scans with a keyset cursor and unique tie-breaker (`WHERE (created_at, id) < (:cursor_ts, :cursor_id) ORDER BY created_at DESC, id DESC LIMIT :limit`).
- **Backward-compatible evolution**: assume old and new app versions run concurrently during deploy. Use expand-and-contract (expand schema and dual-compatible code -> chunked resumable backfill -> validate and switch -> drop legacy fields in a later release).
- **Timeouts, pooling, and backpressure**: size pools to DB CPU and I/O capacity, not app thread counts. Enforce `statement_timeout`, `lock_timeout`, `idle_in_transaction_session_timeout`, client socket timeouts, and bounded jittered retries.
- **Types, multi-tenancy, retention, and recovery**:
  - Store money as `NUMERIC(p, s)` or integer minor units (`BIGINT` cents) with an explicit currency code; avoid binary floats. Store timestamps in UTC (`TIMESTAMPTZ` or Unix epoch ms). Prefer monotonic keys (`BIGINT` identity or `UUIDv7`) over random `UUIDv4` for B-tree primary keys to avoid page splits and WAL amplification.
  - Lead multi-tenant composite keys and indexes with `tenant_id`.
  - Design expiration as partition drops or native TTL rather than large `DELETE` jobs that trigger dead-tuple or tombstone storms.
  - Treat backups as unverified until a clean restore and point-in-time recovery (PITR) drill meets RPO and RTO targets.

## 3. Widely-used relational databases (PostgreSQL, MySQL, SQLite)

Default to PostgreSQL when relational invariants, ad-hoc joins, or multi-row ACID transactions govern correctness.

- **3NF baseline and invariants**: normalize the authoritative source of truth to 3NF/BCNF first. Denormalize only for a measured bottleneck or immutable snapshot (such as invoice unit price), documenting the update path, staleness bound, and rebuild query. Enforce `NOT NULL`, `CHECK`, `UNIQUE`, `FOREIGN KEY` (with explicit `ON DELETE` rules and indexes on referencing columns), partial unique indexes (`WHERE is_active`), and PostgreSQL `EXCLUDE USING gist` for non-overlapping intervals.
- **PostgreSQL isolation, locking, MVCC, and RLS**:
  - `READ COMMITTED` (default) permits non-repeatable reads, lost updates, and write skew. `REPEATABLE READ` (Snapshot Isolation) aborts concurrent same-row updates (`40001`) but still permits write skew across disjoint rows. `SERIALIZABLE` (SSI) detects dependency cycles and aborts with `40001`, requiring bounded caller retries.
  - Use optimistic CAS (`UPDATE ... SET version = version + 1 WHERE id = :id AND version = :expected`, checking `rows_affected == 1`) for low-to-medium contention; `SELECT ... FOR NO KEY UPDATE` (or `FOR UPDATE`) for hot rows; `FOR UPDATE SKIP LOCKED` for job queues; ascending PK lock order across multi-row updates to avoid deadlocks.
  - On update-heavy tables, lower `fillfactor` (70 to 85) to keep HOT updates, tune per-table `autovacuum_vacuum_scale_factor`, and monitor bloat and XID age. Under PgBouncer transaction pooling, use `SET LOCAL` instead of session `SET` and avoid session advisory locks.
  - For Row-Level Security (RLS), enable both `ENABLE` and `FORCE ROW LEVEL SECURITY`, index policy columns, connect as a non-superuser role without `BYPASSRLS`, and bind tenant context with `SET LOCAL`. Prefer `TEXT` plus `CHECK (char_length(col) <= N)` over arbitrary `VARCHAR(N)`.
- **MySQL (InnoDB)**: secondary indexes embed the clustered primary key, so keep PKs narrow and monotonic (`BIGINT` or `UUIDv7`). `REPEATABLE READ` uses gap and next-key locks that prevent phantoms on locking reads but can deadlock range inserts; inspect `SHOW ENGINE INNODB STATUS` on deadlocks.
- **SQLite**: suited to embedded or local-first single-node stores. Enable `PRAGMA journal_mode = WAL`, `PRAGMA busy_timeout = 5000`, `PRAGMA foreign_keys = ON`, and `PRAGMA synchronous = NORMAL`. Open writes with `BEGIN IMMEDIATE` to prevent deferred read-to-write `SQLITE_BUSY` upgrade failures, and keep write transactions brief under the single-writer lock.
- **B-tree indexing, N+1, and zero-downtime DDL**:
  - Order composite B-tree columns by **ESR (Equality -> Sort -> Range)** and leftmost-prefix reuse. Use covering (`INCLUDE`), partial (`WHERE ...`), and expression/GIN/GiST indexes only for matching predicates.
  - Control write amplification: extra indexes slow writes, grow WAL, and disable PostgreSQL HOT updates when indexed columns change. Drop unused (`idx_scan = 0`) and redundant prefix indexes. Eliminate N+1 queries via joins, `ANY(:ids)`/`IN (...)` batching, or DataLoaders, checking actual ORM SQL.
  - Guard production DDL with `lock_timeout` (`2s` to `5s`) and retry loops so waiting `ACCESS EXCLUSIVE` locks never queue live traffic. PostgreSQL: add `CHECK`/`FOREIGN KEY` as `NOT VALID`, then `VALIDATE CONSTRAINT` (`SHARE UPDATE EXCLUSIVE`); run `CREATE INDEX CONCURRENTLY` outside a transaction block and confirm validity. MySQL: verify `ALGORITHM=INPLACE, LOCK=NONE` (or `INSTANT`), or use `gh-ost`/`pt-online-schema-change`. Irreversible drops and lossy backfills need a tested forward-fix plan and PITR, not a `down.sql` script.

## 4. Widely-used non-relational (NoSQL) and specialized stores

Adopt NoSQL only when a concrete access pattern, latency bound, horizontal write scale, or ephemeral-data need justifies trading away relational joins or multi-row ACID defaults.

- **Document stores (MongoDB)**:
  - Embed 1:1 and bounded 1:few subdocuments accessed together; reference unbounded 1:many relations. Never allow unbounded arrays (causes document rewrites, index bloat, and hits the 16 MB BSON limit).
  - Apply **ESR (Equality -> Sort -> Range)** to compound indexes; avoid indexing two high-cardinality array fields together (multikey explosion).
  - Set explicit write and read concerns (`w: "majority"`, `readConcern: "majority"` where durability matters). Avoid cross-shard multi-document transactions on hot paths by aligning document boundaries to the atomic write unit. Enforce evolution with `$jsonSchema` and schema-version fields.
- **Key-Value and cache stores (Redis / Valkey)**:
  - Prevent cache stampedes on hot keys with TTL jitter, single-flight coalescing, probabilistic early refresh, or short negative caching.
  - Set `maxmemory` and match eviction policy: `allkeys-lru` or `allkeys-lfu` for caches, `noeviction` for queues, rate limiters, or state stores.
  - Ban blocking `O(N)` commands on hot instances (`KEYS`, huge `SMEMBERS`/`HGETALL`, synchronous large `DEL`); use `SCAN`/`HSCAN`, `UNLINK`, and bounded structures.
  - Use atomic commands (`SET key val NX EX ttl`, `INCR`, Lua scripts, `WATCH`/`MULTI`) for counters and CAS. Treat TTL locks as efficiency leases paired with storage-layer fencing tokens, not sole correctness proofs. Prefer cache-aside with bounded TTL plus outbox/CDC invalidation over uncoordinated dual writes.
- **Partitioned KV and wide-column stores (DynamoDB, Cassandra / ScyllaDB)**:
  - Choose high-cardinality partition keys that spread writes evenly across physical partitions. Never partition solely by `status`, `date`, or unsharded `tenant_id` when whale tenants exist; use composite keys or write-sharded suffixes, and sort keys for range queries.
  - Enforce write invariants with conditional writes (`attribute_not_exists`, version checks) and idempotent upserts; keep Cassandra lightweight transactions (Paxos) off hot paths.
  - Account for eventual consistency on Global Secondary Indexes (GSIs): project only needed attributes, and size DynamoDB GSI capacity so GSI backpressure cannot throttle base-table writes. In Cassandra/ScyllaDB, bound partition size (< 100 MB), match compaction (TWCS for time-series), and prefer TTL over heavy `DELETE` tombstones.
- **Secondary Search, Vector, and Time-Series stores** (Elasticsearch/OpenSearch, pgvector/Qdrant/Milvus, TimescaleDB/ClickHouse):
  - Never treat a search or vector index as the sole primary source of truth. Persist canonical state in a primary store and sync asynchronously via transactional outbox or CDC with idempotent upserts, version/timestamp guards against out-of-order updates, and a full-reindex rebuild path.
  - For vector indexes (HNSW/IVFFlat), budget RAM for graph memory, verify filter selectivity (pre- vs post-filter recall loss), and plan rebuild cost. For time-series/OLAP stores, align chunking, compression, and TTL downsampling to query windows.

## 5. Deliverables and objective verification gate

Deliver: (1) workload and access-pattern summary with explicit assumptions, (2) schema/key/index DDL and concurrency/invariant matrix, (3) expand-and-contract migration, sync, and recovery plan, and (4) engine-level verification evidence whenever execution is available:

- **Query plan and cost proof**: `EXPLAIN (ANALYZE, BUFFERS)` (PostgreSQL), `EXPLAIN ANALYZE` (MySQL), `EXPLAIN QUERY PLAN` (SQLite), `.explain("executionStats")` (MongoDB), or consumed RCU/WCU and Redis latency/command checks on realistic row counts and skewed distributions, confirming index scans, bounded buffers, and no unexpected disk sorts or N+1 loops.
- **Constraint and isolation tests**: automated tests against the target engine proving invalid writes fail at the storage layer and cross-tenant reads/writes fail under the non-privileged app role.
- **Concurrency stress tests**: barrier-synchronized parallel workers hitting the same hot row, unique key, interval, balance, or cold cache key to prove zero lost updates, zero double-spends, stampede containment, and clean deadlock or serialization retry convergence.
- **Migration and operational checks**: lock-mode/duration check on populated data, old-app query compatibility against the expanded schema, migration linter pass (`squawk`, `atlas`, `sqlfluff`) where installed, and outbox-replay or restore-drill verification.

Separate executed observations from static reasoning. Mark every unrun check `Unverified` with the exact command or harness required to run it.
