import { existsSync, mkdirSync, statSync } from "node:fs";
import { dirname } from "node:path";
import { DatabaseSync } from "node:sqlite";
import {
  configureConnection,
  hasValidSchema,
  hasValidSqliteHeader,
  isConstraintError,
  isCorruptionOrSchemaError,
  isSqliteOpenError,
  isUnavailableFileError,
  PROJECT_BOARD_PREFIX,
  readCardsFromDb,
  readProjectsFromDb,
  readRunsFromDb,
  removeDbFiles,
  runInTransaction,
  SCHEMA_STATEMENTS,
  SNAPSHOT_VERIFIED_SQL,
} from "./projection-sqlite";
import {
  type AfBoardAllSnapshot,
  type AfBoardProjectEntry,
  type AfBoardRunRow,
  type ProjectionCardRecord,
  type ProjectionDbStats,
  type ProjectionProjectBoardMeta,
  type ProjectionProjectRecord,
  type ProjectionRunRecord,
  type ProjectionSnapshotDump,
  projectionDbPath,
  SnapshotValidationError,
} from "./projection-types";
import {
  isRecord,
  parseBoardSnapshot,
  validateProjectEntry,
  validatePrRows,
} from "./projection-validate";

export * from "./projection-types";
export { parseBoardSnapshot };

export class ProjectionDb {
  readonly dbPath: string;
  private client!: DatabaseSync;
  private openedIno: number | null = null;
  private rebuildCount = 0;
  private rebuiltOnOpen = false;
  private snapshotCoverage = new Set<string>();
  private registeredProjectIds: ReadonlySet<string> | null = null;
  private closed = false;
  private readonly changeListeners = new Set<() => void>();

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

  hasAuthoritativeProject(projectId: string): boolean {
    return (
      this.canReadProjectSnapshot(projectId) || this.registeredProjectIds?.has(projectId) === false
    );
  }

  canReadProjectSnapshot(projectId: string): boolean {
    return this.snapshotCoverage.has(projectId);
  }

  needsRebuildSnapshot(): boolean {
    return (
      this.rebuildCount > 0 &&
      this.snapshotCoverage.size === 0 &&
      this.registeredProjectIds === null
    );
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
    const duplicateIds = new Set<string>();
    const validEntries: AfBoardProjectEntry[] = [];
    const validationErrors: string[] = [];
    let registryComplete = true;

    for (let i = 0; i < snapshot.projects.length; i += 1) {
      const rawEntry: unknown = snapshot.projects[i];
      const entryId =
        isRecord(rawEntry) && typeof rawEntry.id === "string" && rawEntry.id.length > 0
          ? rawEntry.id
          : null;
      if (entryId !== null && activeIds.has(entryId)) {
        duplicateIds.add(entryId);
        validationErrors.push(`${entryId}: duplicate project id at index ${i}`);
        continue;
      }
      if (entryId === null) {
        registryComplete = false;
      } else {
        activeIds.add(entryId);
      }
      try {
        validEntries.push(validateProjectEntry(rawEntry, i));
      } catch (err) {
        const detail = err instanceof Error ? err.message : String(err);
        validationErrors.push(`${entryId ?? `index:${i}`}: ${detail}`);
      }
    }

    this.snapshotCoverage = new Set();
    this.registeredProjectIds = null;
    const { committedEntries, writeErrors, metadataError } = this.withRecovery(() => {
      const attemptCommitted: AfBoardProjectEntry[] = [];
      const attemptErrors: string[] = [];
      for (const entry of validEntries) {
        try {
          const snapshotVerified = !duplicateIds.has(entry.id);
          const committed = runInTransaction(this.client, () => {
            if (!snapshotVerified && this.hasStoredProjectVerification(entry.id)) return false;
            this.writeProjectInActiveTxn(entry, snapshotVerified);
            return true;
          });
          if (committed) attemptCommitted.push(entry);
        } catch (err) {
          if (!isConstraintError(err)) {
            throw err;
          }
          const detail = err instanceof Error ? err.message : String(err);
          attemptErrors.push(`${entry.id}: ${detail}`);
        }
      }

      let metadataError: unknown;
      try {
        runInTransaction(this.client, () => {
          if (registryComplete) this.pruneUnregisteredProjects(activeIds);

          const upsertMeta = this.client.prepare(
            "INSERT OR REPLACE INTO meta (k, v) VALUES (?, ?)",
          );
          upsertMeta.run("board_schema", snapshot.schema);
          upsertMeta.run("state_root", snapshot.state_root ?? "");
          upsertMeta.run("global_json", JSON.stringify(snapshot.global ?? null));
          upsertMeta.run("self_json", JSON.stringify(snapshot.self ?? null));
        });
      } catch (err) {
        if (!isConstraintError(err)) throw err;
        metadataError = err;
      }
      return { committedEntries: attemptCommitted, writeErrors: attemptErrors, metadataError };
    });

    const allErrors = [...validationErrors, ...writeErrors];
    this.snapshotCoverage = new Set(
      committedEntries.map(({ id }) => id).filter((id) => !duplicateIds.has(id)),
    );
    this.registeredProjectIds = registryComplete && metadataError === undefined ? activeIds : null;
    if (metadataError !== undefined && this.snapshotCoverage.size === 0) throw metadataError;
    this.notifyChange();

    if (allErrors.length > 0 || metadataError !== undefined) {
      const committedSnapshot: AfBoardAllSnapshot =
        metadataError === undefined
          ? { ...snapshot, projects: committedEntries }
          : { schema: snapshot.schema, projects: committedEntries };
      throw new SnapshotValidationError(allErrors, committedSnapshot, metadataError);
    }
  }

  getProjects(): ProjectionProjectRecord[] {
    return this.withRecovery(() => readProjectsFromDb(this.client));
  }

  getRuns(projectId?: string): ProjectionRunRecord[] {
    return this.withRecovery(() => readRunsFromDb(this.client, projectId));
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
    return this.withRecovery(() => readCardsFromDb(this.client, projectId));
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

  getBoardMeta(projectId: string): ProjectionProjectBoardMeta | null {
    return this.withRecovery(() => {
      const row = this.client
        .prepare("SELECT v FROM meta WHERE k = ?")
        .get(`${PROJECT_BOARD_PREFIX}${projectId}`) as { v: string } | undefined;
      if (!row) return null;
      const { snapshot_verified: _snapshotVerified, ...meta } = JSON.parse(
        row.v,
      ) as ProjectionProjectBoardMeta & { snapshot_verified?: true };
      validatePrRows(meta.prs, projectId);
      return meta;
    });
  }

  dumpSnapshot(): ProjectionSnapshotDump {
    return this.withRecovery(() => {
      this.client.exec("BEGIN;");
      try {
        const projects = readProjectsFromDb(this.client);
        const runs = readRunsFromDb(this.client);
        const cards = readCardsFromDb(this.client);
        const metaRows = this.client
          .prepare("SELECT k, v FROM meta ORDER BY k ASC")
          .all() as Array<{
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

  onChange(listener: () => void): () => void {
    this.changeListeners.add(listener);
    return () => {
      this.changeListeners.delete(listener);
    };
  }

  close(): void {
    this.closed = true;
    this.changeListeners.clear();
    if (this.client?.isOpen) {
      this.client.close();
    }
  }

  private notifyChange(): void {
    for (const listener of [...this.changeListeners]) {
      listener();
    }
  }

  private hasStoredProjectVerification(projectId: string): boolean {
    return (
      this.client
        .prepare(`SELECT 1 FROM meta WHERE k = ? AND ${SNAPSHOT_VERIFIED_SQL}`)
        .get(`${PROJECT_BOARD_PREFIX}${projectId}`) !== undefined
    );
  }

  private pruneUnregisteredProjects(activeIds: ReadonlySet<string>): void {
    const existingProjects = this.client.prepare("SELECT id FROM projects").all() as Array<{
      id: string;
    }>;
    for (const { id } of existingProjects) {
      if (activeIds.has(id)) continue;
      this.client.prepare("DELETE FROM runs WHERE project = ?").run(id);
      this.client.prepare("DELETE FROM cards WHERE project = ?").run(id);
      this.client.prepare("DELETE FROM projects WHERE id = ?").run(id);
      this.client.prepare("DELETE FROM meta WHERE k = ?").run(`${PROJECT_BOARD_PREFIX}${id}`);
    }
  }

  private writeProjectInActiveTxn(entry: AfBoardProjectEntry, snapshotVerified = false): void {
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
      .run(
        `${PROJECT_BOARD_PREFIX}${entry.id}`,
        JSON.stringify({ ...boardMeta, snapshot_verified: snapshotVerified || undefined }),
      );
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
      const provenProjects = candidate
        .prepare(
          `SELECT projects.id FROM projects JOIN meta ON meta.k = ? || projects.id
          WHERE ${SNAPSHOT_VERIFIED_SQL}`,
        )
        .all(PROJECT_BOARD_PREFIX) as Array<{ id: string }>;
      this.snapshotCoverage = new Set(provenProjects.map(({ id }) => id));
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
    this.snapshotCoverage = new Set();
    this.registeredProjectIds = null;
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
      if (isUnavailableFileError(err)) return true;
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
