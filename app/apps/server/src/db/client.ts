import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { drizzle } from "drizzle-orm/node-sqlite";
import { migrate } from "drizzle-orm/node-sqlite/migrator";
import { backfillLegacyProjectRekeys } from "../events/legacy-project-rekeys";
import { migrateLegacyAfProjectBindings } from "../events/project-rekey";
import { EventStore } from "../events/store";
import * as schema from "./schema";

export type Db = ReturnType<typeof createDrizzle>;

function createDrizzle(client: DatabaseSync) {
  return drizzle({ client });
}

/** Locate the drizzle migrations folder in dev (`apps/server/drizzle`) or a bundle (`dist/drizzle`). */
export function findMigrationsDir(explicit?: string): string {
  const here = import.meta.dirname;
  const candidates = [
    explicit,
    resolve(here, "../../drizzle"),
    resolve(here, "drizzle"),
    resolve(here, "../drizzle"),
  ].filter((c): c is string => Boolean(c));
  const found = candidates.find((c) => existsSync(c));
  if (!found) throw new Error(`Drizzle migrations not found (looked in ${candidates.join(", ")})`);
  return found;
}

export interface Database {
  db: Db;
  client: DatabaseSync;
  close(): void;
}

const AF_DELEGATION_APPROVALS_RUN_STEP_MIGRATION =
  "20261126121645_af_delegation_approvals_run_step";
const AF_DELEGATION_APPROVALS_RUN_STEP_MILLIS = Date.UTC(2026, 10, 26, 12, 16, 45);

function reconcilePreAppliedAfDelegationApprovalColumns(
  client: DatabaseSync,
  migrationsFolder: string,
): void {
  const migrationSqlPath = join(
    migrationsFolder,
    AF_DELEGATION_APPROVALS_RUN_STEP_MIGRATION,
    "migration.sql",
  );
  if (!existsSync(migrationSqlPath)) return;
  const hasTable = (name: string) =>
    Boolean(
      client
        .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = ?")
        .get(name),
    );
  if (!hasTable("af_delegation_approvals") || !hasTable("__drizzle_migrations")) return;
  const cols = new Set(
    (
      client.prepare("PRAGMA table_info(af_delegation_approvals)").all() as Array<{
        readonly name: string;
      }>
    ).map((c) => c.name),
  );
  if (!cols.has("run_id") && !cols.has("step_id")) return;
  if (!cols.has("run_id")) {
    client.exec("ALTER TABLE af_delegation_approvals ADD COLUMN run_id TEXT");
  }
  if (!cols.has("step_id")) {
    client.exec("ALTER TABLE af_delegation_approvals ADD COLUMN step_id TEXT");
  }
  const sqlText = readFileSync(migrationSqlPath, "utf8");
  const hash = createHash("sha256").update(sqlText).digest("hex");
  const migCols = new Set(
    (
      client.prepare("PRAGMA table_info(__drizzle_migrations)").all() as Array<{
        readonly name: string;
      }>
    ).map((c) => c.name),
  );
  if (migCols.has("name")) {
    const existing = client
      .prepare("SELECT 1 AS hit FROM __drizzle_migrations WHERE name = ? OR hash = ? LIMIT 1")
      .get(AF_DELEGATION_APPROVALS_RUN_STEP_MIGRATION, hash);
    if (!existing) {
      client
        .prepare(
          `INSERT INTO __drizzle_migrations ("hash", "created_at", "name", "applied_at")
           VALUES (?, ?, ?, ?)`,
        )
        .run(
          hash,
          AF_DELEGATION_APPROVALS_RUN_STEP_MILLIS,
          AF_DELEGATION_APPROVALS_RUN_STEP_MIGRATION,
          new Date().toISOString(),
        );
    }
    return;
  }
  const existing = client
    .prepare("SELECT 1 AS hit FROM __drizzle_migrations WHERE hash = ? LIMIT 1")
    .get(hash);
  if (!existing) {
    client
      .prepare(`INSERT INTO __drizzle_migrations ("hash", "created_at") VALUES (?, ?)`)
      .run(hash, AF_DELEGATION_APPROVALS_RUN_STEP_MILLIS);
  }
}

/**
 * Open (or create) the SQLite database in WAL mode and apply pending migrations. Transcript
 * items the search index hasn't seen are indexed later, in the background (`SearchBackfill`).
 */
export function openDatabase(file: string, migrationsDir?: string): Database {
  const client = new DatabaseSync(file);
  client.exec("PRAGMA journal_mode = WAL;");
  client.exec("PRAGMA synchronous = NORMAL;");
  client.exec("PRAGMA foreign_keys = OFF;");
  client.exec("PRAGMA busy_timeout = 5000;");
  client.exec("PRAGMA cache_size = -2000;");
  client.exec("PRAGMA wal_autocheckpoint = 1000;");
  client.exec("PRAGMA journal_size_limit = 33554432;");
  client.exec("PRAGMA mmap_size = 0;");
  client.exec("PRAGMA temp_store = FILE;");
  const db = createDrizzle(client);
  const resolvedMigrationsDir = findMigrationsDir(migrationsDir);
  reconcilePreAppliedAfDelegationApprovalColumns(client, resolvedMigrationsDir);
  migrate(db, { migrationsFolder: resolvedMigrationsDir });
  const fkErrors = client.prepare("PRAGMA foreign_key_check;").all();
  if (fkErrors.length > 0) {
    client.close();
    throw new Error(
      `Foreign key check failed after migrations: ${JSON.stringify(fkErrors.slice(0, 5))}`,
    );
  }
  client.exec("PRAGMA foreign_keys = ON;");
  const store = new EventStore(db);
  migrateLegacyAfProjectBindings(db, store);
  backfillLegacyProjectRekeys(db, store);
  return {
    db,
    client,
    close: () => {
      if (client.isOpen) {
        if (file !== ":memory:") {
          try {
            client.exec("PRAGMA wal_checkpoint(TRUNCATE);");
          } catch (err) {
            const code =
              typeof err === "object" && err !== null && "code" in err
                ? String((err as { code?: unknown }).code)
                : "unknown";
            process.stderr.write(`db: wal_checkpoint error (${code})\n`);
          }
        }
        client.close();
      }
    },
  };
}

export { schema };
