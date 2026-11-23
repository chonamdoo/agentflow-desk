import type { DatabaseSync } from "node:sqlite";
import type { GitHubRepo } from "@codeden/contracts";
import {
  type PendingProjectGitEntry,
  projectGitNeedsRefresh,
  readProjectGitFromRaw,
  rememberProjectGitInDb,
  resolveProjectGitState,
} from "./projection-git";
import {
  createFreshProjectionClient,
  DISPLAY_PROJECT_LINK_PREFIX,
  GITHUB_DISPLAY_PREFIX,
  isConstraintError,
  isCorruptionOrSchemaError,
  isProjectionDiskTampered,
  openProjectionClient,
  PROJECT_BOARD_PREFIX,
  readCardsFromDb,
  readProjectsFromDb,
  readRunsFromDb,
  runInTransaction,
  SNAPSHOT_VERIFIED_SQL,
} from "./projection-sqlite";
import {
  pruneProjectsFromDb,
  readBoardMetaFromDb,
  readCardFromDb,
  readDumpFromDb,
  readRunFromDb,
  writeProjectToDb,
} from "./projection-store";
import {
  type AfBoardAllSnapshot,
  type AfBoardProjectEntry,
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
  hasCompleteWorktreeProjection,
  isRecord,
  isValidWorktreePath,
  parseBoardSnapshot,
  runRequiresWorktree,
  validateProjectEntry,
} from "./projection-validate";

export * from "./projection-types";
export {
  hasCompleteWorktreeProjection,
  isValidWorktreePath,
  parseBoardSnapshot,
  runRequiresWorktree,
};

export class ProjectionDb {
  readonly dbPath: string;
  private client!: DatabaseSync;
  private openedIno: number | null = null;
  private rebuildCount = 0;
  private rebuiltOnOpen = false;
  private snapshotCoverage = new Set<string>();
  private registeredProjectIds: ReadonlySet<string> | null = null;
  private readonly pendingProjectGit = new Map<string, PendingProjectGitEntry>();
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
    return { rebuildCount: this.rebuildCount, rebuiltOnOpen: this.rebuiltOnOpen };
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

  replaceProject(entry: AfBoardProjectEntry): void {
    validateProjectEntry(entry, 0);
    this.withRecovery(() => {
      runInTransaction(this.client, () => {
        writeProjectToDb(this.client, entry);
        this.client
          .prepare("INSERT OR IGNORE INTO meta (k, v) VALUES (?, ?)")
          .run("board_schema", "af-board/1");
      });
    });
    this.snapshotCoverage.add(entry.id);
    this.notifyChange();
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

    const wasInitialized = this.isInitialized();
    const completeWorktrees = hasCompleteWorktreeProjection(snapshot);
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
            writeProjectToDb(this.client, entry, snapshotVerified);
            return true;
          });
          if (committed) attemptCommitted.push(entry);
        } catch (err) {
          if (!isConstraintError(err)) throw err;
          attemptErrors.push(`${entry.id}: ${err instanceof Error ? err.message : String(err)}`);
        }
      }

      let metaErr: unknown;
      try {
        runInTransaction(this.client, () => {
          if (registryComplete) {
            pruneProjectsFromDb(this.client, activeIds, (id) => this.pendingProjectGit.delete(id));
          }
          const upsertMeta = this.client.prepare(
            "INSERT OR REPLACE INTO meta (k, v) VALUES (?, ?)",
          );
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
      } catch (err) {
        if (!isConstraintError(err)) throw err;
        metaErr = err;
      }
      return {
        committedEntries: attemptCommitted,
        writeErrors: attemptErrors,
        metadataError: metaErr,
      };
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
    return this.withRecovery(() => readProjectsFromDb(this.client));
  }

  getRuns(projectId?: string): ProjectionRunRecord[] {
    return this.withRecovery(() => readRunsFromDb(this.client, projectId));
  }

  getRun(projectId: string, runId: string): ProjectionRunRecord | null {
    return this.withRecovery(() => readRunFromDb(this.client, projectId, runId));
  }

  getCards(projectId?: string): ProjectionCardRecord[] {
    return this.withRecovery(() => readCardsFromDb(this.client, projectId));
  }

  getCard(projectId: string, key: string): ProjectionCardRecord | null {
    return this.withRecovery(() => readCardFromDb(this.client, projectId, key));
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
    this.withRecovery(() =>
      rememberProjectGitInDb(this.client, this.pendingProjectGit, project, canonical, display),
    );
  }

  getProjectGit(id: string, path: string) {
    const cached = readProjectGitFromRaw(this.getMeta(`${GITHUB_DISPLAY_PREFIX}${id}`), path);
    return resolveProjectGitState(cached, this.pendingProjectGit.get(id), path);
  }

  needsProjectGitRefresh(id: string, path: string): boolean {
    const cached = readProjectGitFromRaw(this.getMeta(`${GITHUB_DISPLAY_PREFIX}${id}`), path);
    return projectGitNeedsRefresh(cached, this.pendingProjectGit.get(id), path);
  }

  getBoardMeta(projectId: string): ProjectionProjectBoardMeta | null {
    return this.withRecovery(() => readBoardMetaFromDb(this.client, projectId));
  }

  dumpSnapshot(): ProjectionSnapshotDump {
    return this.withRecovery(() => readDumpFromDb(this.client));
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

  private openOrRebuild(): void {
    const opened = openProjectionClient(this.dbPath);
    this.client = opened.client;
    this.openedIno = opened.openedIno;
    this.snapshotCoverage = opened.snapshotCoverage;
    this.rebuiltOnOpen = opened.rebuiltOnOpen;
    this.rebuildCount += opened.rebuildCountDelta;
  }

  private rebuildFresh(): void {
    this.snapshotCoverage = new Set();
    this.registeredProjectIds = null;
    this.pendingProjectGit.clear();
    if (this.client?.isOpen) {
      this.client.close();
    }
    const fresh = createFreshProjectionClient(this.dbPath);
    this.client = fresh.client;
    this.openedIno = fresh.openedIno;
    this.rebuildCount += 1;
  }

  private withRecovery<T>(operation: () => T): T {
    if (this.closed) {
      throw new Error("ProjectionDb is closed");
    }
    if (isProjectionDiskTampered(this.dbPath, this.openedIno)) {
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
