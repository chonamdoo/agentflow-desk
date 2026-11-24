import { closeSync, existsSync, mkdirSync, openSync, readSync, rmSync, statSync } from "node:fs";
import { dirname } from "node:path";
import { DatabaseSync } from "node:sqlite";
import type {
  AfBoardKit,
  AfBoardRunRow,
  ProjectionCardRecord,
  ProjectionProjectRecord,
  ProjectionRunRecord,
} from "./projection-types";
import { isRecord } from "./projection-validate";

export const SCHEMA_STATEMENTS = [
  "CREATE TABLE projects (id TEXT PRIMARY KEY, path TEXT, kit_json TEXT);",
  "CREATE TABLE runs (project TEXT, run TEXT, origin TEXT, card_state TEXT, desired TEXT, row_json TEXT, PRIMARY KEY (project, run));",
  "CREATE TABLE cards (project TEXT, key TEXT, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, exec_args_json TEXT, PRIMARY KEY (project, key));",
  "CREATE TABLE meta (k TEXT PRIMARY KEY, v TEXT);",
] as const;

const EXPECTED_TABLES: Record<string, ReadonlyArray<{ name: string; type: string; pk: number }>> = {
  projects: [
    { name: "id", type: "TEXT", pk: 1 },
    { name: "path", type: "TEXT", pk: 0 },
    { name: "kit_json", type: "TEXT", pk: 0 },
  ],
  runs: [
    { name: "project", type: "TEXT", pk: 1 },
    { name: "run", type: "TEXT", pk: 2 },
    { name: "origin", type: "TEXT", pk: 0 },
    { name: "card_state", type: "TEXT", pk: 0 },
    { name: "desired", type: "TEXT", pk: 0 },
    { name: "row_json", type: "TEXT", pk: 0 },
  ],
  cards: [
    { name: "project", type: "TEXT", pk: 1 },
    { name: "key", type: "TEXT", pk: 2 },
    { name: "origin", type: "TEXT", pk: 0 },
    { name: "title", type: "TEXT", pk: 0 },
    { name: "provider", type: "TEXT", pk: 0 },
    { name: "host", type: "TEXT", pk: 0 },
    { name: "request_id", type: "TEXT", pk: 0 },
    { name: "run", type: "TEXT", pk: 0 },
    { name: "card_state", type: "TEXT", pk: 0 },
    { name: "exec_args_json", type: "TEXT", pk: 0 },
  ],
  meta: [
    { name: "k", type: "TEXT", pk: 1 },
    { name: "v", type: "TEXT", pk: 0 },
  ],
};

const SQLITE_HEADER = "SQLite format 3\0";
export const PROJECT_BOARD_PREFIX = "project_board:";
export const DISPLAY_PROJECT_LINK_PREFIX = "display_project_link:";
export const GITHUB_DISPLAY_PREFIX = "github_display:";
export const SNAPSHOT_VERIFIED_SQL =
  "json_type(CASE WHEN json_valid(v) THEN v END, '$.snapshot_verified') = 'true'";

export function isUnavailableFileError(err: unknown): boolean {
  return isRecord(err) && (err.code === "ENOENT" || err.code === "EACCES" || err.code === "EPERM");
}

function hasSqlitePrimaryCode(err: unknown, primaryCode: number): boolean {
  return (
    isRecord(err) &&
    err.code === "ERR_SQLITE_ERROR" &&
    typeof err.errcode === "number" &&
    (err.errcode & 0xff) === primaryCode
  );
}

export function isSqliteOpenError(err: unknown): boolean {
  const SQLITE_CANTOPEN = 14;
  return hasSqlitePrimaryCode(err, SQLITE_CANTOPEN);
}

export function isConstraintError(err: unknown): boolean {
  const SQLITE_CONSTRAINT = 19;
  return hasSqlitePrimaryCode(err, SQLITE_CONSTRAINT);
}

export function isCorruptionOrSchemaError(err: unknown): boolean {
  if (!isRecord(err)) return false;
  const code = typeof err.code === "string" ? err.code : "";
  const errstr = typeof err.errstr === "string" ? err.errstr : "";
  const message = typeof err.message === "string" ? err.message : "";
  const combined = `${code} ${errstr} ${message}`;
  return /SQLITE_CORRUPT|SQLITE_NOTADB|malformed|not a database|corrupt|no such table|no such column/i.test(
    combined,
  );
}

export function removeDbFiles(dbPath: string): void {
  if (dbPath === ":memory:") return;
  for (const suffix of ["", "-wal", "-shm", "-journal"]) {
    rmSync(`${dbPath}${suffix}`, { force: true });
  }
}

export function hasValidSqliteHeader(dbPath: string): boolean {
  if (dbPath === ":memory:") return true;
  if (!existsSync(dbPath)) return false;
  const fd = openSync(dbPath, "r");
  try {
    const buffer = Buffer.alloc(16);
    const bytesRead = readSync(fd, buffer, 0, 16, 0);
    if (bytesRead < 16) return false;
    return buffer.toString("utf8", 0, 16) === SQLITE_HEADER;
  } finally {
    closeSync(fd);
  }
}

export function hasValidSchema(client: DatabaseSync): boolean {
  const existingTables = (
    client
      .prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
      )
      .all() as Array<{ name: string }>
  ).map((row) => row.name);

  const expectedNames = Object.keys(EXPECTED_TABLES).sort();
  if (existingTables.length !== expectedNames.length) return false;
  for (let i = 0; i < expectedNames.length; i += 1) {
    if (existingTables[i] !== expectedNames[i]) return false;
  }

  for (const tableName of expectedNames) {
    const expectedCols = EXPECTED_TABLES[tableName];
    if (!expectedCols) return false;
    const actualCols = client.prepare(`PRAGMA table_info("${tableName}")`).all() as Array<{
      name: string;
      type: string;
      pk: number;
    }>;
    if (actualCols.length !== expectedCols.length) return false;
    for (let i = 0; i < expectedCols.length; i += 1) {
      const actual = actualCols[i];
      const expected = expectedCols[i];
      if (!actual || !expected) return false;
      if (
        actual.name !== expected.name ||
        actual.type.toUpperCase() !== expected.type ||
        actual.pk !== expected.pk
      ) {
        return false;
      }
    }
  }

  const checkRow = client.prepare("PRAGMA quick_check(1)").get() as
    | Record<string, unknown>
    | undefined;
  if (!checkRow) return false;
  const firstValue = Object.values(checkRow)[0];
  return firstValue === "ok";
}

export function configureConnection(client: DatabaseSync): void {
  client.exec("PRAGMA journal_mode = WAL;");
  client.exec("PRAGMA synchronous = NORMAL;");
  client.exec("PRAGMA busy_timeout = 5000;");
  client.exec("PRAGMA cache_size = -1024;");
  client.exec("PRAGMA wal_autocheckpoint = 1000;");
  client.exec("PRAGMA journal_size_limit = 8388608;");
  client.exec("PRAGMA mmap_size = 0;");
  client.exec("PRAGMA temp_store = FILE;");
}

export function runInTransaction<T>(client: DatabaseSync, fn: () => T): T {
  client.exec("BEGIN IMMEDIATE;");
  try {
    const result = fn();
    client.exec("COMMIT;");
    return result;
  } catch (err) {
    try {
      if (client.isOpen) {
        client.exec("ROLLBACK;");
      }
    } catch {
      throw err;
    }
    throw err;
  }
}

export function readProjectsFromDb(client: DatabaseSync): ProjectionProjectRecord[] {
  const orderRaw = client.prepare("SELECT v FROM meta WHERE k = 'project_order_json'").get() as
    | { v: string }
    | undefined;
  const order = orderRaw?.v ? (JSON.parse(orderRaw.v) as string[]) : null;
  const rows = client
    .prepare("SELECT id, path, kit_json FROM projects ORDER BY rowid ASC")
    .all() as Array<{ id: string; path: string; kit_json: string | null }>;
  if (order && order.length > 0) {
    const orderMap = new Map(order.map((id, index) => [id, index]));
    rows.sort((a, b) => {
      const ai = orderMap.get(a.id) ?? Number.MAX_SAFE_INTEGER;
      const bi = orderMap.get(b.id) ?? Number.MAX_SAFE_INTEGER;
      return ai - bi;
    });
  }
  return rows.map((row) => ({
    id: row.id,
    path: row.path,
    kit: row.kit_json ? (JSON.parse(row.kit_json) as AfBoardKit | null) : null,
  }));
}

export function readRunsFromDb(client: DatabaseSync, projectId?: string): ProjectionRunRecord[] {
  const rows = (
    projectId !== undefined
      ? client
          .prepare(
            "SELECT project, run, origin, card_state, desired, row_json FROM runs WHERE project = ? ORDER BY project ASC, run ASC",
          )
          .all(projectId)
      : client
          .prepare(
            "SELECT project, run, origin, card_state, desired, row_json FROM runs ORDER BY project ASC, run ASC",
          )
          .all()
  ) as Array<{
    project: string;
    run: string;
    origin: string | null;
    card_state: string;
    desired: string;
    row_json: string;
  }>;
  return rows.map((row) => ({
    project: row.project,
    run: row.run,
    origin: row.origin,
    card_state: row.card_state,
    desired: row.desired,
    row: JSON.parse(row.row_json) as AfBoardRunRow,
  }));
}

export type RawCardRow = {
  project: string;
  key: string;
  origin: string | null;
  title: string | null;
  provider: string | null;
  host: string | null;
  request_id: string | null;
  run: string | null;
  card_state: string;
  exec_args_json: string | null;
};

export function mapCardRow(row: RawCardRow): ProjectionCardRecord {
  const { exec_args_json, ...base } = row;
  return exec_args_json !== null
    ? { ...base, exec_args: JSON.parse(exec_args_json) as string[] }
    : base;
}

export function readCardsFromDb(client: DatabaseSync, projectId?: string): ProjectionCardRecord[] {
  const rows = (
    projectId !== undefined
      ? client
          .prepare(
            "SELECT project, key, origin, title, provider, host, request_id, run, card_state, exec_args_json FROM cards WHERE project = ? ORDER BY project ASC, key ASC",
          )
          .all(projectId)
      : client
          .prepare(
            "SELECT project, key, origin, title, provider, host, request_id, run, card_state, exec_args_json FROM cards ORDER BY project ASC, key ASC",
          )
          .all()
  ) as RawCardRow[];
  return rows.map(mapCardRow);
}

export function createFreshProjectionClient(dbPath: string): {
  client: DatabaseSync;
  openedIno: number | null;
} {
  removeDbFiles(dbPath);
  const client = new DatabaseSync(dbPath);
  configureConnection(client);
  runInTransaction(client, () => {
    for (const ddl of SCHEMA_STATEMENTS) {
      client.exec(ddl);
    }
  });
  return {
    client,
    openedIno: dbPath === ":memory:" ? null : statSync(dbPath).ino,
  };
}

export function openProjectionClient(dbPath: string): {
  client: DatabaseSync;
  openedIno: number | null;
  snapshotCoverage: Set<string>;
  rebuiltOnOpen: boolean;
  rebuildCountDelta: number;
} {
  if (dbPath !== ":memory:") {
    mkdirSync(dirname(dbPath), { recursive: true });
  }
  const existedBefore = dbPath !== ":memory:" && existsSync(dbPath);
  if (!existedBefore) {
    const fresh = createFreshProjectionClient(dbPath);
    return { ...fresh, snapshotCoverage: new Set(), rebuiltOnOpen: false, rebuildCountDelta: 0 };
  }

  let candidate: DatabaseSync | null = null;
  try {
    if (!hasValidSqliteHeader(dbPath)) {
      throw new Error("SQLITE_NOTADB: invalid file header");
    }
    candidate = new DatabaseSync(dbPath);
    configureConnection(candidate);
    if (!hasValidSchema(candidate)) {
      throw new Error("SQLITE_CORRUPT: schema mismatch");
    }
    const provenProjects = candidate
      .prepare(
        `SELECT projects.id FROM projects JOIN meta ON meta.k = ? || projects.id
         WHERE ${SNAPSHOT_VERIFIED_SQL}`,
      )
      .all(PROJECT_BOARD_PREFIX) as Array<{ id: string }>;
    return {
      client: candidate,
      openedIno: statSync(dbPath).ino,
      snapshotCoverage: new Set(provenProjects.map(({ id }) => id)),
      rebuiltOnOpen: false,
      rebuildCountDelta: 0,
    };
  } catch (err) {
    if (candidate?.isOpen) {
      candidate.close();
    }
    if (
      !isCorruptionOrSchemaError(err) &&
      !isUnavailableFileError(err) &&
      !isSqliteOpenError(err)
    ) {
      throw err;
    }
    const fresh = createFreshProjectionClient(dbPath);
    return { ...fresh, snapshotCoverage: new Set(), rebuiltOnOpen: true, rebuildCountDelta: 1 };
  }
}

export function isProjectionDiskTampered(dbPath: string, openedIno: number | null): boolean {
  if (dbPath === ":memory:") return false;
  try {
    if (!existsSync(dbPath)) return true;
    const stats = statSync(dbPath);
    if (stats.ino !== openedIno) return true;
    return !hasValidSqliteHeader(dbPath);
  } catch (err) {
    if (isUnavailableFileError(err)) return true;
    throw err;
  }
}
