import type { DatabaseSync } from "node:sqlite";
import { readActiveVitestFaults } from "./vitest-fault-harness";

export class BotSchemaBootstrapError extends Error {
  readonly code = "schema_not_migrated";
  readonly missingTables: readonly string[];

  constructor(missingTables: readonly string[]) {
    super(
      `Missing required Drizzle-migrated table(s): ${missingTables.join(", ")}. Raw DDL bootstrap is disabled outside VITEST; run Drizzle migrations via openDatabase().`,
    );
    this.name = "BotSchemaBootstrapError";
    this.missingTables = Object.freeze([...missingTables]);
  }
}

export function isVitestBootstrapAllowed(): boolean {
  return process.env.VITEST === "true" || process.env.VITEST === "1";
}

export function findMissingSqliteTables(
  db: DatabaseSync,
  requiredTables: readonly string[],
): string[] {
  if (requiredTables.length === 0) return [];
  const placeholders = requiredTables.map(() => "?").join(", ");
  const rows = db
    .prepare(`SELECT name FROM sqlite_master WHERE type = 'table' AND name IN (${placeholders})`)
    .all(...requiredTables) as Array<{ readonly name: string }>;
  const existing = new Set(rows.map((r) => r.name));
  return requiredTables.filter((name) => !existing.has(name));
}

export function bootstrapBotSchemaIfMissing(
  db: DatabaseSync,
  requiredTables: readonly string[],
  initTestSchema: (database: DatabaseSync) => void,
  options: { readonly skipSchemaInit?: boolean } = {},
): boolean {
  if (options.skipSchemaInit) {
    return false;
  }
  const missing = findMissingSqliteTables(db, requiredTables);
  if (missing.length === 0) {
    return false;
  }
  const faults = readActiveVitestFaults();
  if (!isVitestBootstrapAllowed() && faults?.disableDdlProductionGuard !== true) {
    throw new BotSchemaBootstrapError(missing);
  }
  initTestSchema(db);
  return true;
}
