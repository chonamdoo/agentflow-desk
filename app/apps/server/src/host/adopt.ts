import { randomUUID } from "node:crypto";
import { existsSync, constants as fsConstants } from "node:fs";
import fsPromises, { chmod, mkdir, open, readFile, rename, rm, unlink } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import type { HostMode } from "@codeden/contracts";
import {
  BOT_RUNTIME_STATE_FILENAME,
  DESK_SERVER_LOCK_FILENAME,
  type RestoreSafetySnapshot,
  RestoreSafetySnapshotSchema,
  type SqliteRestoreSanitizationReport,
} from "../bots/backup/backup-constants-and-schemas";
import { acquireExclusiveServerLock } from "../bots/backup/backup-path-guards";
import { applyPostRestoreSafetyState } from "../bots/backup/backup-restore";
import {
  assertQuickCheckOk,
  createSqliteOnlineSnapshot,
  listSqliteTables,
  readSafetyStateFromDb,
} from "../bots/backup/backup-sqlite-helpers";
import { sanitizeAndVerifyRestoredDeskDb } from "../bots/backup/backup-sqlite-sanitize-p45";
import { RemoteAccessStore } from "../network/store";
import { ensureHome } from "../paths";
import { generateToken } from "../token";

export type HostAdoptErrorCode =
  | "server_lock_held"
  | "global_hold_not_drained"
  | "adopt_staging_failed"
  | "adopt_verification_failed";

export class HostAdoptError extends Error {
  constructor(
    readonly code: HostAdoptErrorCode,
    message: string,
    options?: ErrorOptions,
  ) {
    super(message, options);
    this.name = "HostAdoptError";
  }
}

export interface AdoptGlobalHoldInput {
  readonly mode?: string | null;
  readonly drained?: boolean | null;
}

export interface AdoptRestoredHostOptions {
  readonly homeDir: string;
  readonly globalHold: AdoptGlobalHoldInput | null | undefined;
  readonly modeFile?: string;
  readonly writeMode?: (mode: HostMode) => Promise<void> | void;
  readonly minPolicyEpochs?: Readonly<Record<string, number>> | ReadonlyMap<string, number>;
  readonly minEstopActive?: boolean;
  readonly minEstopEpoch?: number;
  readonly now?: () => number;
  readonly onBeforeStageCommit?: (stagedDbPath: string) => Promise<void> | void;
}

export interface QaAdoptSanitizationReport {
  readonly unknownAttempts: number;
  readonly clearedLeases: number;
  readonly voidedRequests: number;
  readonly revokedNodes: number;
}

export interface AdoptRestoredHostResult {
  readonly ok: true;
  readonly mode: "boot-hold";
  readonly dbPath: string;
  readonly sqliteSanitization?: SqliteRestoreSanitizationReport;
  readonly qaSanitization: QaAdoptSanitizationReport;
  readonly installTokenReissued: true;
  readonly runnerTokenReissued: true;
  readonly sessionsWiped: number;
}

function assertGlobalHoldDrained(hold: AdoptGlobalHoldInput | null | undefined): void {
  if (hold?.mode !== "pause" || hold.drained !== true) {
    throw new HostAdoptError(
      "global_hold_not_drained",
      `Refusing host adopt: global hold must be { mode: "pause", drained: true } (got mode=${String(hold?.mode ?? null)}, drained=${String(hold?.drained ?? null)})`,
    );
  }
}

function mergeEpochMaps(
  base: ReadonlyMap<string, number>,
  extra: Readonly<Record<string, number>> | ReadonlyMap<string, number> | undefined,
): Map<string, number> {
  const merged = new Map<string, number>(base);
  if (!extra) return merged;
  const entries = extra instanceof Map ? [...extra.entries()] : Object.entries(extra);
  for (const [botId, value] of entries) {
    if (typeof value !== "number" || !Number.isSafeInteger(value) || value < 0) {
      throw new RangeError(`Invalid minPolicyEpochs value for ${botId}`);
    }
    merged.set(botId, Math.max(merged.get(botId) ?? 0, value));
  }
  return merged;
}

async function fsyncFile(filePath: string): Promise<void> {
  const fh = await open(filePath, "r");
  try {
    await fh.sync();
  } finally {
    await fh.close();
  }
}

async function fsyncDirectory(dirPath: string): Promise<void> {
  const fh = await open(dirPath, fsConstants.O_RDONLY);
  try {
    await fh.sync();
  } catch (error) {
    const code = (error as NodeJS.ErrnoException)?.code;
    if (code !== "EINVAL" && code !== "EBADF" && code !== "EISDIR") {
      throw error;
    }
  } finally {
    await fh.close();
  }
}

async function atomicWriteFileDurable(
  targetPath: string,
  content: string | Buffer,
  mode = 0o600,
): Promise<void> {
  const dir = dirname(targetPath);
  await mkdir(dir, { recursive: true });
  const tmpPath = `${targetPath}.adopt-${process.pid}-${randomUUID()}.tmp`;
  const flags =
    fsConstants.O_WRONLY | fsConstants.O_CREAT | fsConstants.O_EXCL | (fsConstants.O_NOFOLLOW ?? 0);
  const fh = await open(tmpPath, flags, mode);
  try {
    await fh.writeFile(typeof content === "string" ? Buffer.from(content, "utf8") : content);
    await fh.sync();
  } catch (error) {
    await fh.close().catch(() => undefined);
    await unlink(tmpPath).catch(() => undefined);
    throw error;
  }
  await fh.close();
  await rename(tmpPath, targetPath);
  await fsyncDirectory(dir);
}

function readDbSafetySnapshot(dbPath: string): {
  readonly epochs: ReadonlyMap<string, number>;
  readonly estopActive: boolean;
  readonly estopEpoch: number;
} {
  const db = new DatabaseSync(dbPath, { readOnly: true });
  try {
    db.exec("PRAGMA busy_timeout = 5000;");
    return readSafetyStateFromDb(db);
  } finally {
    db.close();
  }
}

function sanitizeAndVerifyQaTables(
  stagedDbPath: string,
  nowIso: string,
): QaAdoptSanitizationReport {
  let unknownAttempts = 0;
  let clearedLeases = 0;
  let voidedRequests = 0;
  let revokedNodes = 0;

  const db = new DatabaseSync(stagedDbPath);
  try {
    db.exec("PRAGMA foreign_keys = ON;");
    db.exec("PRAGMA busy_timeout = 5000;");
    db.exec("PRAGMA journal_mode = DELETE;");
    const tables = listSqliteTables(db);
    let inTx = false;
    db.exec("BEGIN IMMEDIATE");
    inTx = true;
    try {
      if (tables.has("qa_requests")) {
        const draftVoided = db
          .prepare(
            `UPDATE qa_requests
             SET state = 'closed', approved_by = NULL, approved_at = NULL, updated_at = ?
             WHERE state = 'draft'`,
          )
          .run(nowIso);
        voidedRequests += Number(draftVoided.changes);

        if (tables.has("qa_attempts")) {
          const openApprovedVoided = db
            .prepare(
              `UPDATE qa_requests
               SET state = 'closed', updated_at = ?
               WHERE state = 'approved'
                 AND (
                   EXISTS (
                     SELECT 1 FROM qa_attempts
                     WHERE qa_attempts.request_id = qa_requests.request_id
                       AND qa_attempts.state IN ('queued', 'leased', 'running')
                   )
                   OR NOT EXISTS (
                     SELECT 1 FROM qa_attempts
                     WHERE qa_attempts.request_id = qa_requests.request_id
                   )
                 )`,
            )
            .run(nowIso);
          voidedRequests += Number(openApprovedVoided.changes);
        }
      }

      if (tables.has("qa_attempts")) {
        const attemptsUpdated = db
          .prepare(
            `UPDATE qa_attempts
             SET state = 'unknown',
                 verdict = 'unknown',
                 code = COALESCE(code, 'adopt_sanitized'),
                 lease_id = NULL,
                 leased_by_node_id = NULL,
                 lease_granted_at = NULL,
                 lease_expires_mono_ms = NULL,
                 updated_at = ?
             WHERE state IN ('queued', 'leased', 'running')`,
          )
          .run(nowIso);
        unknownAttempts = Number(attemptsUpdated.changes);

        const leasesCleared = db
          .prepare(
            `UPDATE qa_attempts
             SET lease_id = NULL,
                 leased_by_node_id = NULL,
                 lease_granted_at = NULL,
                 lease_expires_mono_ms = NULL,
                 updated_at = ?
             WHERE lease_id IS NOT NULL
                OR leased_by_node_id IS NOT NULL
                OR lease_granted_at IS NOT NULL
                OR lease_expires_mono_ms IS NOT NULL`,
          )
          .run(nowIso);
        clearedLeases = unknownAttempts + Number(leasesCleared.changes);
      }

      if (tables.has("qa_nodes")) {
        const nodesUpdated = db
          .prepare("UPDATE qa_nodes SET state = 'revoked', updated_at = ? WHERE state != 'revoked'")
          .run(nowIso);
        revokedNodes = Number(nodesUpdated.changes);
      }

      db.exec("COMMIT");
      inTx = false;
    } catch (error) {
      if (inTx) db.exec("ROLLBACK");
      throw error;
    }
  } finally {
    db.close();
  }

  const verifyDb = new DatabaseSync(stagedDbPath, { readOnly: true });
  try {
    verifyDb.exec("PRAGMA busy_timeout = 5000;");
    assertQuickCheckOk(verifyDb);
    const tables = listSqliteTables(verifyDb);
    if (tables.has("qa_attempts")) {
      const remainingUnfinished = (
        verifyDb
          .prepare(
            "SELECT COUNT(*) AS cnt FROM qa_attempts WHERE state IN ('queued', 'leased', 'running')",
          )
          .get() as { cnt: number }
      ).cnt;
      if (remainingUnfinished !== 0) {
        throw new HostAdoptError(
          "adopt_verification_failed",
          "QA adopt verification failed: unfinished qa_attempts remain",
        );
      }
      const remainingLeases = (
        verifyDb
          .prepare(
            `SELECT COUNT(*) AS cnt FROM qa_attempts
             WHERE lease_id IS NOT NULL
                OR leased_by_node_id IS NOT NULL
                OR lease_granted_at IS NOT NULL
                OR lease_expires_mono_ms IS NOT NULL`,
          )
          .get() as { cnt: number }
      ).cnt;
      if (remainingLeases !== 0) {
        throw new HostAdoptError(
          "adopt_verification_failed",
          "QA adopt verification failed: active qa_attempts leases remain",
        );
      }
    }
    if (tables.has("qa_requests")) {
      const remainingDrafts = (
        verifyDb.prepare("SELECT COUNT(*) AS cnt FROM qa_requests WHERE state = 'draft'").get() as {
          cnt: number;
        }
      ).cnt;
      if (remainingDrafts !== 0) {
        throw new HostAdoptError(
          "adopt_verification_failed",
          "QA adopt verification failed: draft qa_requests remain",
        );
      }
    }
    if (tables.has("qa_nodes")) {
      const remainingNodes = (
        verifyDb.prepare("SELECT COUNT(*) AS cnt FROM qa_nodes WHERE state != 'revoked'").get() as {
          cnt: number;
        }
      ).cnt;
      if (remainingNodes !== 0) {
        throw new HostAdoptError(
          "adopt_verification_failed",
          "QA adopt verification failed: active qa_nodes remain",
        );
      }
    }
  } finally {
    verifyDb.close();
  }

  return {
    unknownAttempts,
    clearedLeases,
    voidedRequests,
    revokedNodes,
  };
}

async function reissueRunnerLockToken(runnerLockPath: string, nowIso: string): Promise<void> {
  const freshToken = generateToken();
  const freshRunnerId = randomUUID();
  let existingRecord: Record<string, unknown> | null = null;
  if (existsSync(runnerLockPath)) {
    try {
      const parsed = JSON.parse(await readFile(runnerLockPath, "utf8")) as unknown;
      if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
        existingRecord = parsed as Record<string, unknown>;
      }
    } catch {
      existingRecord = null;
    }
  }
  const nextPayload = existingRecord
    ? {
        ...existingRecord,
        token: freshToken,
        runnerId: freshRunnerId,
        startedAt: nowIso,
      }
    : {
        token: freshToken,
        runnerId: freshRunnerId,
        startedAt: nowIso,
      };
  await atomicWriteFileDurable(runnerLockPath, `${JSON.stringify(nextPayload, null, 2)}\n`, 0o600);
}

export async function adoptRestoredHost(
  opts: AdoptRestoredHostOptions,
): Promise<AdoptRestoredHostResult> {
  assertGlobalHoldDrained(opts.globalHold);

  const absHome = resolve(opts.homeDir);
  const paths = ensureHome(absHome);
  const lockPath = join(absHome, DESK_SERVER_LOCK_FILENAME);

  let releaseLock: () => Promise<void>;
  try {
    releaseLock = await acquireExclusiveServerLock(lockPath);
  } catch (error) {
    throw new HostAdoptError(
      "server_lock_held",
      error instanceof Error ? error.message : String(error),
      { cause: error },
    );
  }

  const nowMs = opts.now ? opts.now() : Date.now();
  const nowIso = new Date(nowMs).toISOString();

  let stageDir: string | undefined;
  let sqliteSanitization: SqliteRestoreSanitizationReport | undefined;
  let qaSanitization: QaAdoptSanitizationReport = {
    unknownAttempts: 0,
    clearedLeases: 0,
    voidedRequests: 0,
    revokedNodes: 0,
  };

  try {
    stageDir = await fsPromises.mkdtemp(join(absHome, ".af-adopt-stage-"));
    await chmod(stageDir, 0o700).catch(() => undefined);

    const dbExists = existsSync(paths.db);
    const runtimeStatePath = join(absHome, BOT_RUNTIME_STATE_FILENAME);
    const runtimeStateExists = existsSync(runtimeStatePath);

    const preState = dbExists
      ? readDbSafetySnapshot(paths.db)
      : { epochs: new Map<string, number>(), estopActive: false, estopEpoch: 0 };

    const mergedEpochs = mergeEpochMaps(preState.epochs, opts.minPolicyEpochs);
    const mergedEstopActive = preState.estopActive || opts.minEstopActive === true;
    const minEstopEpoch =
      typeof opts.minEstopEpoch === "number" &&
      Number.isSafeInteger(opts.minEstopEpoch) &&
      opts.minEstopEpoch >= 0
        ? opts.minEstopEpoch
        : 0;
    const mergedEstopEpoch = Math.max(preState.estopEpoch, minEstopEpoch);

    const botSafetySnapshot: RestoreSafetySnapshot = {
      bots: [...mergedEpochs.entries()].map(([botId, policyEpoch]) => ({ botId, policyEpoch })),
      approvals: [],
      tickets: [],
      vaultUses: [],
      routines: [],
    };
    applyPostRestoreSafetyState(botSafetySnapshot, mergedEpochs);

    let stagedRuntimeStatePath: string | undefined;
    if (runtimeStateExists) {
      const rawRuntime = JSON.parse(await readFile(runtimeStatePath, "utf8")) as unknown;
      const sanitizedRuntime = applyPostRestoreSafetyState(
        RestoreSafetySnapshotSchema.parse(rawRuntime),
        mergedEpochs,
      );
      stagedRuntimeStatePath = join(stageDir, BOT_RUNTIME_STATE_FILENAME);
      await atomicWriteFileDurable(
        stagedRuntimeStatePath,
        `${JSON.stringify(sanitizedRuntime, null, 2)}\n`,
        0o600,
      );
    }

    let stagedDbPath: string | undefined;
    if (dbExists) {
      stagedDbPath = join(stageDir, "agentflow.db");
      createSqliteOnlineSnapshot(paths.db, stagedDbPath);
      sqliteSanitization = await sanitizeAndVerifyRestoredDeskDb(
        stagedDbPath,
        mergedEpochs,
        mergedEstopActive,
        mergedEstopEpoch,
      );
      qaSanitization = sanitizeAndVerifyQaTables(stagedDbPath, nowIso);
      await fsyncFile(stagedDbPath);
    }

    await opts.onBeforeStageCommit?.(stagedDbPath ?? stageDir);

    if (stagedDbPath) {
      await rename(stagedDbPath, paths.db);
      await unlink(`${paths.db}-wal`).catch(() => undefined);
      await unlink(`${paths.db}-shm`).catch(() => undefined);
      await unlink(`${paths.db}-journal`).catch(() => undefined);
      await fsyncDirectory(absHome);
    }

    if (stagedRuntimeStatePath) {
      await rename(stagedRuntimeStatePath, runtimeStatePath);
      await fsyncDirectory(absHome);
    }

    const freshInstallToken = generateToken();
    await atomicWriteFileDurable(paths.token, `${freshInstallToken}\n`, 0o600);
    await reissueRunnerLockToken(paths.runnerLock, nowIso);

    const remoteStore = new RemoteAccessStore(paths.remoteAccess, () => nowMs);
    const sessionsWiped = remoteStore.liveSessions().length;
    remoteStore.revokeAll();
    await unlink(paths.serverLock).catch(() => undefined);

    if (opts.writeMode) {
      await opts.writeMode("boot-hold");
    } else if (opts.modeFile) {
      await atomicWriteFileDurable(opts.modeFile, "boot-hold\n", 0o644);
    }

    return {
      ok: true,
      mode: "boot-hold",
      dbPath: paths.db,
      ...(sqliteSanitization ? { sqliteSanitization } : {}),
      qaSanitization,
      installTokenReissued: true,
      runnerTokenReissued: true,
      sessionsWiped,
    };
  } finally {
    if (stageDir) {
      await rm(stageDir, { recursive: true, force: true }).catch(() => undefined);
    }
    await releaseLock();
  }
}
