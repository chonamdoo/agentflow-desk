import { closeSync, existsSync, mkdirSync, openSync, readSync, rmSync, statSync } from "node:fs";
import { dirname, isAbsolute, join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { GitHubRepo } from "@codeden/contracts";
import { z } from "zod";

export interface AfBoardSelf {
  exe: string;
  sha256: string;
  version: string;
}

export interface AfBoardKit {
  version: string | null;
  digest: string | null;
  capabilities: string[];
  differs_from_machine: boolean | null;
}

export interface AfBoardLeaf {
  leaf: string;
  members: number;
  supervisor_alive: boolean;
}

export interface AfBoardCleanup {
  pending: unknown[];
  recovery: string[];
}

export interface AfBoardActionChoice {
  label: string;
  argv: string[];
}

export type AfBoardAction =
  | {
      op: "approve";
      label: string;
      argv: string[];
    }
  | {
      op: "spec_approve" | "spec_confirm";
      label: string;
      rev?: number;
      delta?: string;
      argv: string[];
    }
  | {
      op: "decide";
      decision: string;
      question: string;
      choices: AfBoardActionChoice[];
      input?: "text";
      argv?: string[];
    }
  | {
      op: string;
      argv?: string[];
      [key: string]: unknown;
    };

export interface AfBoardWaiting {
  kind: "none" | "human" | "provider_backoff" | "ci" | "controller";
  since: number;
  retry_at: number | null;
  retries: number;
  argv: string[] | null;
}

export interface AfBoardRunRow {
  run: string;
  desired: "live" | "paused" | "held" | "aborted" | "done" | "unknown";
  intent_pending: boolean;
  origin: string | null;
  request_id: string | null;
  attempt: { task: string; n: number } | null;
  waiting_on: string;
  scope: { frozen: boolean; leaves: AfBoardLeaf[] };
  cleanup: AfBoardCleanup;
  lock: { held: boolean; pid?: number; verb?: string; age_s?: number };
  card_state: string;
  host?: string | null;
  pause_request?: boolean;
  worktree?: string | null;
  actions?: AfBoardAction[];
  waiting?: AfBoardWaiting;
  [key: string]: unknown;
}

export interface AfBoardRequestRow {
  request_id: string;
  origin: string;
  run: string | null;
  title: string | null;
  provider: string | null;
  state: "queued" | "cancelled";
  cleanup: AfBoardCleanup;
  host?: string | null;
  start_args?: string[];
  exec_args?: string[];
  refused?: string | null;
  [key: string]: unknown;
}

export interface AfBoardCardRow {
  key: string;
  origin: string | null;
  title: string | null;
  provider: string | null;
  host: string | null;
  request_id: string | null;
  run: string | null;
  card_state: string;
}

export interface AfBoardPrRow {
  run: string;
  sha: string;
  url: string;
  merged: boolean;
  [key: string]: unknown;
}

export interface AfHoldState {
  gen: number;
  mode: "pause" | "cancel";
  scope?: "repo" | "global";
  drained?: boolean;
}

export interface AfBoardProjectBoard {
  schema?: string;
  runs: AfBoardRunRow[];
  requests?: AfBoardRequestRow[];
  prs?: AfBoardPrRow[];
  scope?: { grade: string; root: string | null; [key: string]: unknown } | null;
  self?: AfBoardSelf;
  control?: { hold: AfHoldState | null };
  project?: { id: string; path: string; registered: boolean; state_root: string };
  kit?: AfBoardKit;
  cards: AfBoardCardRow[];
  roles?: Array<{ role: string; members: number; supervisor_alive: boolean }>;
  capacity?: { max_live_runs: number; counted: number };
  [key: string]: unknown;
}

export interface AfBoardProjectEntry {
  id: string;
  path: string;
  kit?: AfBoardKit | null;
  board: AfBoardProjectBoard;
}

export interface AfBoardAllSnapshot {
  schema: "af-board/1";
  projects: AfBoardProjectEntry[];
  global?: {
    hold: AfHoldState | null;
    roles?: Array<{ role: string; project?: string; members: number; supervisor_alive: boolean }>;
    [key: string]: unknown;
  };
  state_root?: string;
  self?: AfBoardSelf;
}

export interface ProjectionProjectRecord {
  id: string;
  path: string;
  kit: AfBoardKit | null;
}

export interface ProjectionRunRecord {
  project: string;
  run: string;
  origin: string | null;
  card_state: string;
  desired: string;
  row: AfBoardRunRow;
}

export interface ProjectionCardRecord {
  project: string;
  key: string;
  origin: string | null;
  title: string | null;
  provider: string | null;
  host: string | null;
  request_id: string | null;
  run: string | null;
  card_state: string;
}

export interface ProjectionProjectBoardMeta {
  control: { hold: AfHoldState | null } | null;
  scope: AfBoardProjectBoard["scope"] | null;
  requests: AfBoardRequestRow[];
  prs: AfBoardPrRow[];
  roles: NonNullable<AfBoardProjectBoard["roles"]>;
  capacity: AfBoardProjectBoard["capacity"] | null;
  project: AfBoardProjectBoard["project"] | null;
}

export interface ProjectionSnapshotDump {
  projects: ProjectionProjectRecord[];
  runs: ProjectionRunRecord[];
  cards: ProjectionCardRecord[];
  meta: Record<string, string>;
}

export interface ProjectionDbStats {
  rebuildCount: number;
  rebuiltOnOpen: boolean;
}

export class SnapshotValidationError extends Error {
  readonly projectErrors: string[];
  readonly committedSnapshot: AfBoardAllSnapshot;

  constructor(projectErrors: string[], committedSnapshot: AfBoardAllSnapshot) {
    super(`Invalid snapshot project entries: ${projectErrors.join("; ")}`);
    this.name = "SnapshotValidationError";
    this.projectErrors = projectErrors;
    this.committedSnapshot = committedSnapshot;
  }
}

const SCHEMA_STATEMENTS = [
  "CREATE TABLE projects (id TEXT PRIMARY KEY, path TEXT, kit_json TEXT);",
  "CREATE TABLE runs (project TEXT, run TEXT, origin TEXT, card_state TEXT, desired TEXT, row_json TEXT, PRIMARY KEY (project, run));",
  "CREATE TABLE cards (project TEXT, key TEXT, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, PRIMARY KEY (project, key));",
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
  ],
  meta: [
    { name: "k", type: "TEXT", pk: 1 },
    { name: "v", type: "TEXT", pk: 0 },
  ],
};

const SQLITE_HEADER = "SQLite format 3\0";

export function projectionDbPath(home: string): string {
  return join(home, "projection.db");
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isNullableString(value: unknown): boolean {
  return value === undefined || value === null || typeof value === "string";
}

export function isValidWorktreePath(value: unknown): value is string {
  return (
    typeof value === "string" && value.length > 0 && isAbsolute(value) && !value.includes("\0")
  );
}

export function runRequiresWorktree(run: { readonly card_state: string }): boolean {
  return run.card_state === "WORKING";
}

export function hasCompleteWorktreeProjection(snapshot: AfBoardAllSnapshot): boolean {
  if (!Array.isArray(snapshot.projects)) return false;
  for (const entry of snapshot.projects) {
    if (!isRecord(entry) || !isRecord(entry.board) || !Array.isArray(entry.board.runs)) {
      return false;
    }
    for (const run of entry.board.runs) {
      if (!isRecord(run) || typeof run.card_state !== "string") return false;
      if (run.worktree != null) {
        if (!isValidWorktreePath(run.worktree)) return false;
      } else if (runRequiresWorktree(run as { card_state: string })) {
        return false;
      }
    }
  }
  return true;
}

function validateRunActions(actions: unknown, projectId: string, runIndex: number): void {
  if (actions === undefined || actions === null) return;
  if (!Array.isArray(actions)) {
    throw new Error(`Invalid snapshot run actions at index ${runIndex} for ${projectId}`);
  }
  for (let k = 0; k < actions.length; k += 1) {
    const action = actions[k];
    if (!isRecord(action) || typeof action.op !== "string") {
      throw new Error(`Invalid snapshot run action at ${runIndex}.${k} for ${projectId}`);
    }
    if (action.argv !== undefined) {
      if (!Array.isArray(action.argv) || action.argv.some((arg) => typeof arg !== "string")) {
        throw new Error(`Invalid snapshot run action argv at ${runIndex}.${k} for ${projectId}`);
      }
    }
    if (action.choices !== undefined) {
      if (!Array.isArray(action.choices)) {
        throw new Error(`Invalid snapshot run action choices at ${runIndex}.${k} for ${projectId}`);
      }
      for (const choice of action.choices) {
        if (
          !isRecord(choice) ||
          typeof choice.label !== "string" ||
          !Array.isArray(choice.argv) ||
          choice.argv.some((arg) => typeof arg !== "string")
        ) {
          throw new Error(`Invalid snapshot run choice at ${runIndex}.${k} for ${projectId}`);
        }
      }
    }
  }
}

function validateProjectEntry(entry: unknown, index: number): AfBoardProjectEntry {
  if (!isRecord(entry)) {
    throw new Error(`Invalid snapshot project at index ${index}`);
  }
  if (typeof entry.id !== "string" || entry.id.length === 0) {
    throw new Error(`Invalid snapshot project id at index ${index}`);
  }
  if (typeof entry.path !== "string") {
    throw new Error(`Invalid snapshot project path for ${entry.id}`);
  }
  if (!isRecord(entry.board)) {
    throw new Error(`Invalid snapshot board object for ${entry.id}`);
  }
  if (!Array.isArray(entry.board.runs)) {
    throw new Error(`Invalid snapshot board.runs for ${entry.id}`);
  }
  const seenRunIds = new Set<string>();
  for (let j = 0; j < entry.board.runs.length; j += 1) {
    const runItem = entry.board.runs[j];
    if (
      !isRecord(runItem) ||
      typeof runItem.run !== "string" ||
      runItem.run.length === 0 ||
      typeof runItem.desired !== "string" ||
      typeof runItem.card_state !== "string" ||
      !isNullableString(runItem.origin)
    ) {
      throw new Error(`Invalid snapshot run row at index ${j} for ${entry.id}`);
    }
    if (seenRunIds.has(runItem.run)) {
      throw new Error(`Duplicate run id ${runItem.run} at index ${j} for ${entry.id}`);
    }
    if (runItem.worktree != null) {
      if (!isValidWorktreePath(runItem.worktree)) {
        throw new Error(`Invalid worktree for run ${runItem.run} in ${entry.id}`);
      }
    } else if (runRequiresWorktree(runItem as { card_state: string })) {
      throw new Error(`Missing worktree for WORKING run ${runItem.run} in ${entry.id}`);
    }
    seenRunIds.add(runItem.run);
    validateRunActions(runItem.actions, entry.id, j);
  }
  if (!Array.isArray(entry.board.cards)) {
    throw new Error(`Invalid snapshot board.cards for ${entry.id}`);
  }
  const seenCardKeys = new Set<string>();
  for (let j = 0; j < entry.board.cards.length; j += 1) {
    const cardItem = entry.board.cards[j];
    if (
      !isRecord(cardItem) ||
      typeof cardItem.key !== "string" ||
      cardItem.key.length === 0 ||
      typeof cardItem.card_state !== "string" ||
      !isNullableString(cardItem.origin) ||
      !isNullableString(cardItem.title) ||
      !isNullableString(cardItem.provider) ||
      !isNullableString(cardItem.host) ||
      !isNullableString(cardItem.request_id) ||
      !isNullableString(cardItem.run)
    ) {
      throw new Error(`Invalid snapshot card row at index ${j} for ${entry.id}`);
    }
    if (seenCardKeys.has(cardItem.key)) {
      throw new Error(`Duplicate card key ${cardItem.key} at index ${j} for ${entry.id}`);
    }
    seenCardKeys.add(cardItem.key);
  }
  return entry as unknown as AfBoardProjectEntry;
}

export function parseBoardSnapshot(raw: string): AfBoardAllSnapshot {
  const parsed: unknown = JSON.parse(raw.trim());
  if (!isRecord(parsed)) {
    throw new Error("Board snapshot must be a JSON object");
  }
  if (parsed.schema !== "af-board/1") {
    throw new Error(`Unsupported board snapshot schema: ${String(parsed.schema)}`);
  }
  if (!Array.isArray(parsed.projects)) {
    throw new Error("Board snapshot projects must be an array");
  }
  return parsed as unknown as AfBoardAllSnapshot;
}

function isEnoentError(err: unknown): boolean {
  return isRecord(err) && err.code === "ENOENT";
}

function isConstraintError(err: unknown): boolean {
  if (!isRecord(err)) return false;
  const code = typeof err.code === "string" ? err.code : "";
  const errstr = typeof err.errstr === "string" ? err.errstr : "";
  const message = typeof err.message === "string" ? err.message : "";
  const combined = `${code} ${errstr} ${message}`;
  return /SQLITE_CONSTRAINT|UNIQUE constraint failed|PRIMARY KEY constraint failed/i.test(combined);
}

function isCorruptionOrSchemaError(err: unknown): boolean {
  if (!isRecord(err)) return false;
  const code = typeof err.code === "string" ? err.code : "";
  const errstr = typeof err.errstr === "string" ? err.errstr : "";
  const message = typeof err.message === "string" ? err.message : "";
  const combined = `${code} ${errstr} ${message}`;
  return /SQLITE_CORRUPT|SQLITE_NOTADB|malformed|not a database|corrupt|no such table|no such column/i.test(
    combined,
  );
}

function removeDbFiles(dbPath: string): void {
  if (dbPath === ":memory:") return;
  for (const suffix of ["", "-wal", "-shm", "-journal"]) {
    rmSync(`${dbPath}${suffix}`, { force: true });
  }
}

function hasValidSqliteHeader(dbPath: string): boolean {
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

function hasValidSchema(client: DatabaseSync): boolean {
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

function configureConnection(client: DatabaseSync): void {
  client.exec("PRAGMA journal_mode = WAL;");
  client.exec("PRAGMA synchronous = NORMAL;");
  client.exec("PRAGMA busy_timeout = 5000;");
}

function runInTransaction(client: DatabaseSync, fn: () => void): void {
  client.exec("BEGIN IMMEDIATE;");
  try {
    fn();
    client.exec("COMMIT;");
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

const DISPLAY_PROJECT_LINK_PREFIX = "display_project_link:";
const PROJECT_GIT_RETRY_MS = 60_000;
const ProjectGitCache = z.object({
  path: z.string(),
  github: GitHubRepo.nullable(),
  defaultBranch: z.string().nullable().optional(),
  retryAfter: z.number().nullable(),
});

function isProjectGitFresh(cache: z.infer<typeof ProjectGitCache> | undefined): boolean {
  return (
    cache?.defaultBranch !== undefined &&
    (cache.retryAfter === null || Date.now() < cache.retryAfter)
  );
}

export class ProjectionDb {
  readonly dbPath: string;
  private client!: DatabaseSync;
  private openedIno: number | null = null;
  private rebuildCount = 0;
  private rebuiltOnOpen = false;
  private readonly pendingProjectGit = new Map<
    string,
    { path: string; github?: GitHubRepo | null; defaultBranch?: string | null; retryAfter: number }
  >();
  private closed = false;

  constructor(dbPath: string) {
    this.dbPath = dbPath;
    this.openOrRebuild();
  }

  static forHome(home: string): ProjectionDb {
    return new ProjectionDb(projectionDbPath(home));
  }

  getStats(): ProjectionDbStats {
    return {
      rebuildCount: this.rebuildCount,
      rebuiltOnOpen: this.rebuiltOnOpen,
    };
  }

  replaceProject(entry: AfBoardProjectEntry): void {
    validateProjectEntry(entry, 0);
    this.withRecovery(() => {
      runInTransaction(this.client, () => {
        this.writeProjectInActiveTxn(entry);
        this.client
          .prepare("INSERT OR IGNORE INTO meta (k, v) VALUES (?, ?)")
          .run("board_schema", "af-board/1");
      });
    });
  }

  applySnapshot(snapshot: AfBoardAllSnapshot): void {
    if (
      !isRecord(snapshot) ||
      snapshot.schema !== "af-board/1" ||
      !Array.isArray(snapshot.projects)
    ) {
      throw new Error("Invalid af-board/1 snapshot");
    }

    const activeIds = new Set<string>();
    const validEntries: AfBoardProjectEntry[] = [];
    const validationErrors: string[] = [];

    for (let i = 0; i < snapshot.projects.length; i += 1) {
      const rawEntry: unknown = snapshot.projects[i];
      const entryId =
        isRecord(rawEntry) && typeof rawEntry.id === "string" && rawEntry.id.length > 0
          ? rawEntry.id
          : null;
      if (entryId !== null && activeIds.has(entryId)) {
        validationErrors.push(`${entryId}: duplicate project id at index ${i}`);
        continue;
      }
      if (entryId !== null) {
        activeIds.add(entryId);
      }
      try {
        validEntries.push(validateProjectEntry(rawEntry, i));
      } catch (err) {
        const detail = err instanceof Error ? err.message : String(err);
        validationErrors.push(`${entryId ?? `index:${i}`}: ${detail}`);
      }
    }

    const wasInitialized = this.isInitialized();
    const completeWorktrees = hasCompleteWorktreeProjection(snapshot);

    const { committedEntries, writeErrors } = this.withRecovery(() => {
      const attemptCommitted: AfBoardProjectEntry[] = [];
      const attemptErrors: string[] = [];
      for (const entry of validEntries) {
        try {
          runInTransaction(this.client, () => {
            this.writeProjectInActiveTxn(entry);
          });
          attemptCommitted.push(entry);
        } catch (err) {
          if (!isConstraintError(err)) {
            throw err;
          }
          const detail = err instanceof Error ? err.message : String(err);
          attemptErrors.push(`${entry.id}: ${detail}`);
        }
      }

      runInTransaction(this.client, () => {
        const existingProjects = this.client.prepare("SELECT id FROM projects").all() as Array<{
          id: string;
        }>;
        for (const row of existingProjects) {
          if (!activeIds.has(row.id)) {
            this.client.prepare("DELETE FROM runs WHERE project = ?").run(row.id);
            this.client.prepare("DELETE FROM cards WHERE project = ?").run(row.id);
            this.client.prepare("DELETE FROM projects WHERE id = ?").run(row.id);
            this.client.prepare("DELETE FROM meta WHERE k = ?").run(`project_board:${row.id}`);
            this.client.prepare("DELETE FROM meta WHERE k = ?").run(`github_display:${row.id}`);
            this.pendingProjectGit.delete(row.id);
          }
        }

        const upsertMeta = this.client.prepare("INSERT OR REPLACE INTO meta (k, v) VALUES (?, ?)");
        if (
          wasInitialized ||
          (completeWorktrees && validationErrors.length === 0 && attemptErrors.length === 0)
        ) {
          upsertMeta.run("board_schema", snapshot.schema);
        }
        upsertMeta.run("state_root", snapshot.state_root ?? "");
        upsertMeta.run("global_json", JSON.stringify(snapshot.global ?? null));
        upsertMeta.run("self_json", JSON.stringify(snapshot.self ?? null));
        const snapshotOrder = snapshot.projects
          .map((p) => (isRecord(p) && typeof p.id === "string" ? p.id : null))
          .filter((id): id is string => Boolean(id));
        upsertMeta.run("project_order_json", JSON.stringify(snapshotOrder));
      });
      return { committedEntries: attemptCommitted, writeErrors: attemptErrors };
    });

    const allErrors = [...validationErrors, ...writeErrors];
    if (allErrors.length > 0) {
      const committedSnapshot: AfBoardAllSnapshot = {
        ...snapshot,
        projects: committedEntries,
      };
      throw new SnapshotValidationError(allErrors, committedSnapshot);
    }
  }

  isInitialized(): boolean {
    return this.getMeta("board_schema") !== null;
  }

  getLegacyProjectDisplayLinks(): ReadonlyMap<string, string> {
    return this.withRecovery(() => {
      const rows = this.client
        .prepare("SELECT k, v FROM meta WHERE k GLOB ?")
        .all(`${DISPLAY_PROJECT_LINK_PREFIX}*`) as Array<{ k: string; v: string }>;
      return new Map(rows.map(({ k, v }) => [k.slice(DISPLAY_PROJECT_LINK_PREFIX.length), v]));
    });
  }

  getProjects(): ProjectionProjectRecord[] {
    return this.withRecovery(() => this.readProjects(this.client));
  }

  getRuns(projectId?: string): ProjectionRunRecord[] {
    return this.withRecovery(() => this.readRuns(this.client, projectId));
  }

  getRun(projectId: string, runId: string): ProjectionRunRecord | null {
    return this.withRecovery(() => {
      const row = this.client
        .prepare(
          "SELECT project, run, origin, card_state, desired, row_json FROM runs WHERE project = ? AND run = ?",
        )
        .get(projectId, runId) as
        | {
            project: string;
            run: string;
            origin: string | null;
            card_state: string;
            desired: string;
            row_json: string;
          }
        | undefined;
      if (!row) return null;
      return {
        project: row.project,
        run: row.run,
        origin: row.origin,
        card_state: row.card_state,
        desired: row.desired,
        row: JSON.parse(row.row_json) as AfBoardRunRow,
      };
    });
  }

  getCards(projectId?: string): ProjectionCardRecord[] {
    return this.withRecovery(() => this.readCards(this.client, projectId));
  }

  getCard(projectId: string, key: string): ProjectionCardRecord | null {
    return this.withRecovery(() => {
      const row = this.client
        .prepare(
          "SELECT project, key, origin, title, provider, host, request_id, run, card_state FROM cards WHERE project = ? AND key = ?",
        )
        .get(projectId, key) as unknown as ProjectionCardRecord | undefined;
      return row ?? null;
    });
  }

  getMeta(key: string): string | null {
    return this.withRecovery(() => {
      const row = this.client.prepare("SELECT v FROM meta WHERE k = ?").get(key) as
        | { v: string }
        | undefined;
      return row ? row.v : null;
    });
  }

  rememberProjectGit(
    project: ProjectionProjectRecord,
    canonical: string,
    display:
      | { github?: GitHubRepo | null; defaultBranch?: string | null; retry: boolean }
      | undefined,
  ): void {
    const retryAfter = Date.now() + PROJECT_GIT_RETRY_MS;
    this.withRecovery(() => {
      if (display?.github === undefined || display.defaultBranch === undefined) {
        const current = this.client
          .prepare("SELECT path FROM projects WHERE id = ? AND path = ?")
          .get(project.id, project.path);
        if (current) {
          const previous = this.pendingProjectGit.get(project.id);
          const pending = previous?.path === canonical ? previous : undefined;
          this.pendingProjectGit.set(project.id, {
            path: canonical,
            github: display?.github === undefined ? pending?.github : display.github,
            defaultBranch:
              display?.defaultBranch === undefined ? pending?.defaultBranch : display.defaultBranch,
            retryAfter,
          });
        }
        return;
      }
      const saved = this.client
        .prepare(
          `INSERT INTO meta (k, v) SELECT ?, ? FROM projects WHERE id = ? AND path = ?
           ON CONFLICT(k) DO UPDATE SET v = excluded.v`,
        )
        .run(
          `github_display:${project.id}`,
          JSON.stringify({
            path: canonical,
            github: display.github,
            defaultBranch: display.defaultBranch,
            retryAfter: display.retry ? retryAfter : null,
          }),
          project.id,
          project.path,
        );
      if (saved.changes) this.pendingProjectGit.delete(project.id);
    });
  }

  private readProjectGit(id: string, path: string) {
    const raw = this.getMeta(`github_display:${id}`);
    if (!raw) return undefined;
    try {
      const saved = ProjectGitCache.safeParse(JSON.parse(raw));
      return saved.success && saved.data.path === path ? saved.data : undefined;
    } catch {
      return undefined;
    }
  }

  getProjectGit(id: string, path: string) {
    const cached = this.readProjectGit(id, path);
    const defaultBranch =
      cached?.defaultBranch === undefined ? cached?.github?.defaultBranch : cached.defaultBranch;
    if (defaultBranch !== undefined) {
      return { github: cached?.github, defaultBranch, ready: isProjectGitFresh(cached) };
    }
    const pending = this.pendingProjectGit.get(id);
    return pending?.path === path
      ? { github: pending.github, defaultBranch: pending.defaultBranch, ready: false }
      : undefined;
  }

  needsProjectGitRefresh(id: string, path: string): boolean {
    const pending = this.pendingProjectGit.get(id);
    if (pending?.path === path) return Date.now() >= pending.retryAfter;
    return !isProjectGitFresh(this.readProjectGit(id, path));
  }

  getBoardMeta(projectId: string): ProjectionProjectBoardMeta | null {
    return this.withRecovery(() => {
      const row = this.client
        .prepare("SELECT v FROM meta WHERE k = ?")
        .get(`project_board:${projectId}`) as { v: string } | undefined;
      if (!row) return null;
      return JSON.parse(row.v) as ProjectionProjectBoardMeta;
    });
  }

  dumpSnapshot(): ProjectionSnapshotDump {
    return this.withRecovery(() => {
      this.client.exec("BEGIN;");
      try {
        const projects = this.readProjects(this.client);
        const runs = this.readRuns(this.client);
        const cards = this.readCards(this.client);
        const metaRows = this.client
          .prepare("SELECT k, v FROM meta WHERE k NOT GLOB ? ORDER BY k ASC")
          .all(`${DISPLAY_PROJECT_LINK_PREFIX}*`) as Array<{
          k: string;
          v: string;
        }>;
        const meta: Record<string, string> = {};
        for (const row of metaRows) {
          meta[row.k] = row.v;
        }
        this.client.exec("COMMIT;");
        return { projects, runs, cards, meta };
      } catch (err) {
        try {
          if (this.client.isOpen) {
            this.client.exec("ROLLBACK;");
          }
        } catch {
          throw err;
        }
        throw err;
      }
    });
  }

  close(): void {
    this.closed = true;
    if (this.client?.isOpen) {
      this.client.close();
    }
  }

  private readProjects(client: DatabaseSync): ProjectionProjectRecord[] {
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

  private readRuns(client: DatabaseSync, projectId?: string): ProjectionRunRecord[] {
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

  private readCards(client: DatabaseSync, projectId?: string): ProjectionCardRecord[] {
    return (projectId !== undefined
      ? client
          .prepare(
            "SELECT project, key, origin, title, provider, host, request_id, run, card_state FROM cards WHERE project = ? ORDER BY project ASC, key ASC",
          )
          .all(projectId)
      : client
          .prepare(
            "SELECT project, key, origin, title, provider, host, request_id, run, card_state FROM cards ORDER BY project ASC, key ASC",
          )
          .all()) as unknown as ProjectionCardRecord[];
  }

  private writeProjectInActiveTxn(entry: AfBoardProjectEntry): void {
    this.client
      .prepare("INSERT OR REPLACE INTO projects (id, path, kit_json) VALUES (?, ?, ?)")
      .run(entry.id, entry.path, JSON.stringify(entry.kit ?? entry.board.kit ?? null));

    this.client.prepare("DELETE FROM runs WHERE project = ?").run(entry.id);
    const insertRun = this.client.prepare(
      "INSERT INTO runs (project, run, origin, card_state, desired, row_json) VALUES (?, ?, ?, ?, ?, ?)",
    );
    for (const runRow of entry.board.runs) {
      insertRun.run(
        entry.id,
        runRow.run,
        runRow.origin ?? null,
        runRow.card_state,
        runRow.desired,
        JSON.stringify(runRow),
      );
    }

    this.client.prepare("DELETE FROM cards WHERE project = ?").run(entry.id);
    const insertCard = this.client.prepare(
      "INSERT INTO cards (project, key, origin, title, provider, host, request_id, run, card_state) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    );
    for (const cardRow of entry.board.cards) {
      insertCard.run(
        entry.id,
        cardRow.key,
        cardRow.origin ?? null,
        cardRow.title ?? null,
        cardRow.provider ?? null,
        cardRow.host ?? null,
        cardRow.request_id ?? null,
        cardRow.run ?? null,
        cardRow.card_state,
      );
    }

    const boardMeta: ProjectionProjectBoardMeta = {
      control: entry.board.control ?? null,
      scope: entry.board.scope ?? null,
      requests: entry.board.requests ?? [],
      prs: entry.board.prs ?? [],
      roles: entry.board.roles ?? [],
      capacity: entry.board.capacity ?? null,
      project: entry.board.project ?? null,
    };
    this.client
      .prepare("INSERT OR REPLACE INTO meta (k, v) VALUES (?, ?)")
      .run(`project_board:${entry.id}`, JSON.stringify(boardMeta));
  }

  private openOrRebuild(): void {
    if (this.dbPath !== ":memory:") {
      mkdirSync(dirname(this.dbPath), { recursive: true });
    }

    const existedBefore = this.dbPath !== ":memory:" && existsSync(this.dbPath);
    if (!existedBefore) {
      this.createFreshDatabase();
      return;
    }

    let candidate: DatabaseSync | null = null;
    try {
      if (!hasValidSqliteHeader(this.dbPath)) {
        throw new Error("SQLITE_NOTADB: invalid file header");
      }
      candidate = new DatabaseSync(this.dbPath);
      configureConnection(candidate);
      if (!hasValidSchema(candidate)) {
        throw new Error("SQLITE_CORRUPT: schema mismatch");
      }
      this.client = candidate;
      this.openedIno = statSync(this.dbPath).ino;
    } catch (err) {
      if (candidate?.isOpen) {
        candidate.close();
      }
      if (!isCorruptionOrSchemaError(err) && !isEnoentError(err)) {
        throw err;
      }
      this.rebuildFresh();
      this.rebuiltOnOpen = true;
    }
  }

  private createFreshDatabase(): void {
    removeDbFiles(this.dbPath);
    const client = new DatabaseSync(this.dbPath);
    configureConnection(client);
    runInTransaction(client, () => {
      for (const ddl of SCHEMA_STATEMENTS) {
        client.exec(ddl);
      }
    });
    this.client = client;
    this.openedIno = this.dbPath === ":memory:" ? null : statSync(this.dbPath).ino;
  }

  private rebuildFresh(): void {
    if (this.client?.isOpen) {
      this.client.close();
    }
    this.createFreshDatabase();
    this.rebuildCount += 1;
  }

  private isDiskTampered(): boolean {
    if (this.dbPath === ":memory:") return false;
    try {
      if (!existsSync(this.dbPath)) return true;
      const stats = statSync(this.dbPath);
      if (stats.ino !== this.openedIno) return true;
      return !hasValidSqliteHeader(this.dbPath);
    } catch (err) {
      if (isEnoentError(err)) return true;
      throw err;
    }
  }

  private withRecovery<T>(operation: () => T): T {
    if (this.closed) {
      throw new Error("ProjectionDb is closed");
    }
    if (this.isDiskTampered()) {
      this.rebuildFresh();
    }
    try {
      return operation();
    } catch (err) {
      if (!isCorruptionOrSchemaError(err)) {
        throw err;
      }
      this.rebuildFresh();
      return operation();
    }
  }
}
