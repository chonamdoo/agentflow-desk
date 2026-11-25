import { createHash } from "node:crypto";
import { existsSync, constants as fsConstants } from "node:fs";
import { lstat, open, readdir, realpath } from "node:fs/promises";
import { join, sep } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { streamRegularFileNoFollow } from "./backup-archive-io";
import {
  AGENTFLOW_SQLITE_FILENAME,
  CODEDEN_SQLITE_FILENAME,
  DESK_SQLITE_FILENAME,
  type LiveSafetyStateSnapshot,
  MAX_ENCRYPTED_BACKUP_FILES,
  MAX_ENCRYPTED_BACKUP_PLAINTEXT_BYTES,
  ROOT_SQLITE_FILENAMES,
  SQLITE_HEADER_MAGIC,
  type SqliteRestoreSanitizationReport,
} from "./backup-constants-and-schemas";
import {
  assertServerNotRunning,
  compareAscii,
  isAllowedBackupDirectoryPrefix,
  isAllowedBackupPath,
  isForbiddenBackupSegment,
  isSafeEncryptedBackupRelPath,
  validateManifestPathsStrict,
} from "./backup-path-guards";

export interface IndexedSourceFile {
  relativePath: string;
  absPath: string;
  sizeBytes: number;
  sha256: string;
}

export async function isSqliteDatabaseFile(absPath: string): Promise<boolean> {
  const flags =
    fsConstants.O_RDONLY | (fsConstants.O_NOFOLLOW ?? 0) | (fsConstants.O_NONBLOCK ?? 0);
  const fh = await open(absPath, flags);
  try {
    const st = await fh.stat();
    if (!st.isFile() || st.size < SQLITE_HEADER_MAGIC.length) return false;
    const header = Buffer.alloc(SQLITE_HEADER_MAGIC.length);
    const { bytesRead } = await fh.read(header, 0, SQLITE_HEADER_MAGIC.length, 0);
    return bytesRead === SQLITE_HEADER_MAGIC.length && header.equals(SQLITE_HEADER_MAGIC);
  } finally {
    await fh.close();
  }
}

export function createSqliteOnlineSnapshot(sourceDbPath: string, snapshotPath: string): void {
  const db = new DatabaseSync(sourceDbPath, { readOnly: true });
  try {
    db.exec("PRAGMA busy_timeout = 5000;");
    const escapedTarget = snapshotPath.replace(/'/g, "''");
    db.exec(`VACUUM INTO '${escapedTarget}';`);
  } finally {
    db.close();
  }
}

export async function hashFileStreaming(
  absPath: string,
): Promise<{ sizeBytes: number; sha256: string }> {
  const hasher = createHash("sha256");
  let sizeBytes = 0;
  await streamRegularFileNoFollow(absPath, (slice) => {
    sizeBytes += slice.length;
    hasher.update(slice);
  });
  return { sizeBytes, sha256: hasher.digest("hex") };
}

export async function indexSourceFilesStreaming(
  rootDir: string,
  includeVault: boolean,
  snapshotDir: string,
): Promise<{ files: IndexedSourceFile[]; excludedPaths: string[] }> {
  const realRoot = await realpath(rootDir);
  const collected: IndexedSourceFile[] = [];
  const excludedPaths: string[] = [];
  let totalPlaintext = 0;
  let snapCounter = 0;

  const walk = async (relPrefix: string, absDir: string): Promise<void> => {
    const entries = await readdir(absDir);
    entries.sort(compareAscii);
    for (const name of entries) {
      const rel = relPrefix ? `${relPrefix}/${name}` : name;
      const lower = name.toLowerCase();
      if (isForbiddenBackupSegment(name)) {
        excludedPaths.push(rel);
        continue;
      }
      if (!includeVault && relPrefix === "" && lower === "vault") {
        excludedPaths.push(rel);
        continue;
      }
      if (!isSafeEncryptedBackupRelPath(rel)) {
        throw new Error(`Unsafe relative path in backup source: ${rel}`);
      }
      const abs = join(absDir, name);
      const st = await lstat(abs);
      if (st.isSymbolicLink()) {
        if (
          isAllowedBackupPath(rel, includeVault) ||
          isAllowedBackupDirectoryPrefix(rel, includeVault)
        ) {
          throw new Error(`Refusing to follow symbolic link during backup: ${rel}`);
        }
        excludedPaths.push(rel);
        continue;
      }
      if (st.isDirectory()) {
        if (!isAllowedBackupDirectoryPrefix(rel, includeVault)) {
          excludedPaths.push(rel);
          continue;
        }
        await walk(rel, abs);
      } else if (st.isFile()) {
        if (!isAllowedBackupPath(rel, includeVault)) {
          excludedPaths.push(rel);
          continue;
        }
        if (collected.length >= MAX_ENCRYPTED_BACKUP_FILES) {
          throw new Error(`Backup source exceeds ${MAX_ENCRYPTED_BACKUP_FILES} files`);
        }
        const resolved = await realpath(abs);
        if (!resolved.startsWith(`${realRoot}${sep}`)) {
          throw new Error(`File escaped backup source root: ${rel}`);
        }
        let readPath = abs;
        const isRootSqliteDb = ROOT_SQLITE_FILENAMES.has(rel.toLowerCase());
        const hasSqliteMagic = await isSqliteDatabaseFile(abs);
        if (isRootSqliteDb && !hasSqliteMagic) {
          throw new Error(`Backup source ${rel} is not a valid SQLite database`);
        }
        if (hasSqliteMagic) {
          snapCounter += 1;
          const snapPath = join(snapshotDir, `snap-${snapCounter}.sqlite`);
          createSqliteOnlineSnapshot(abs, snapPath);
          readPath = snapPath;
        }
        const { sizeBytes, sha256 } = await hashFileStreaming(readPath);
        totalPlaintext += sizeBytes;
        if (totalPlaintext > MAX_ENCRYPTED_BACKUP_PLAINTEXT_BYTES) {
          throw new Error(`Backup plaintext exceeds ${MAX_ENCRYPTED_BACKUP_PLAINTEXT_BYTES} bytes`);
        }
        collected.push({ relativePath: rel, absPath: readPath, sizeBytes, sha256 });
      }
    }
  };

  await walk("", realRoot);
  collected.sort((a, b) => compareAscii(a.relativePath, b.relativePath));
  excludedPaths.sort(compareAscii);
  validateManifestPathsStrict(
    collected.map((c) => c.relativePath),
    includeVault,
  );
  return { files: collected, excludedPaths };
}

export function listSqliteTables(db: DatabaseSync): Set<string> {
  const rows = db.prepare("SELECT name FROM sqlite_master WHERE type = 'table'").all() as Array<{
    name: string;
  }>;
  return new Set(rows.map((row) => row.name));
}

export function listSqliteColumns(db: DatabaseSync, tableName: string): Set<string> {
  const rows = db.prepare(`PRAGMA table_info("${tableName}")`).all() as Array<{ name: string }>;
  return new Set(rows.map((row) => row.name));
}

export function requireSqliteColumns(
  db: DatabaseSync,
  tableName: string,
  requiredCols: readonly string[],
): Set<string> {
  const cols = listSqliteColumns(db, tableName);
  for (const col of requiredCols) {
    if (!cols.has(col)) {
      throw new Error(
        `Post-restore sanitization failed closed: table ${tableName} missing required column ${col}`,
      );
    }
  }
  return cols;
}

export function assertQuickCheckOk(db: DatabaseSync): void {
  const rows = db.prepare("PRAGMA quick_check").all() as Array<Record<string, unknown>>;
  if (rows.length !== 1 || Object.values(rows[0] ?? {})[0] !== "ok") {
    throw new Error("Restored desk.db failed SQLite PRAGMA quick_check");
  }
}

export function restoreSaturationDayKeys(nowMs: number): readonly string[] {
  const dayMs = 86_400_000;
  return [
    new Date(nowMs - dayMs).toISOString().slice(0, 10),
    new Date(nowMs).toISOString().slice(0, 10),
    new Date(nowMs + dayMs).toISOString().slice(0, 10),
  ];
}

export function readSafetyStateFromDb(db: DatabaseSync): LiveSafetyStateSnapshot {
  const epochs = new Map<string, number>();
  let estopActive = false;
  let estopEpoch = 0;
  const tables = listSqliteTables(db);
  if (tables.has("bots")) {
    const rows = db.prepare("SELECT bot_id, policy_epoch FROM bots").all() as Array<{
      bot_id: string;
      policy_epoch: number;
    }>;
    for (const row of rows) {
      const val = Number(row.policy_epoch);
      if (Number.isSafeInteger(val) && val >= 0) {
        epochs.set(row.bot_id, Math.max(epochs.get(row.bot_id) ?? 0, val));
      }
    }
  }
  if (tables.has("desk_flags")) {
    const flag = db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
      | { value?: string }
      | undefined;
    if (flag?.value === "1") {
      estopActive = true;
    }
    const epochRow = db.prepare("SELECT value FROM desk_flags WHERE key = 'estop_epoch'").get() as
      | { value?: string }
      | undefined;
    const parsedEpoch = epochRow?.value !== undefined ? Number(epochRow.value) : 0;
    if (Number.isSafeInteger(parsedEpoch) && parsedEpoch >= 0) {
      estopEpoch = Math.max(estopEpoch, parsedEpoch);
    }
  }
  return { epochs, estopActive, estopEpoch };
}

export function readLiveHomeSafetyState(
  liveHomeDir: string,
  opts: { readonly skipServerRunningCheck?: boolean } = {},
): LiveSafetyStateSnapshot {
  if (!opts.skipServerRunningCheck) {
    assertServerNotRunning(liveHomeDir);
  }
  const epochs = new Map<string, number>();
  let estopActive = false;
  let estopEpoch = 0;
  for (const filename of [
    AGENTFLOW_SQLITE_FILENAME,
    CODEDEN_SQLITE_FILENAME,
    DESK_SQLITE_FILENAME,
  ] as const) {
    const dbPath = join(liveHomeDir, filename);
    if (!existsSync(dbPath)) {
      continue;
    }
    let db: DatabaseSync | null = null;
    try {
      db = new DatabaseSync(dbPath);
      db.exec("PRAGMA busy_timeout = 5000;");
      db.exec("PRAGMA wal_checkpoint(TRUNCATE);");
    } catch {
      if (db) {
        db.close();
        db = null;
      }
      try {
        db = new DatabaseSync(dbPath, { readOnly: true });
      } catch {
        continue;
      }
    }
    try {
      db.exec("PRAGMA busy_timeout = 5000;");
      const snapshot = readSafetyStateFromDb(db);
      for (const [botId, val] of snapshot.epochs.entries()) {
        epochs.set(botId, Math.max(epochs.get(botId) ?? 0, val));
      }
      if (snapshot.estopActive) {
        estopActive = true;
      }
      estopEpoch = Math.max(estopEpoch, snapshot.estopEpoch);
    } finally {
      db.close();
    }
  }
  return { epochs, estopActive, estopEpoch };
}

export function mergeSqliteSanitizationReports(
  base: SqliteRestoreSanitizationReport | undefined,
  next: SqliteRestoreSanitizationReport,
): SqliteRestoreSanitizationReport {
  if (!base) return next;
  return {
    sanitizedDeskDb: true,
    bumpedBotEpochs: { ...base.bumpedBotEpochs, ...next.bumpedBotEpochs },
    bumpedRoomEpochs: { ...base.bumpedRoomEpochs, ...next.bumpedRoomEpochs },
    voidedApprovals: base.voidedApprovals + next.voidedApprovals,
    voidedTickets: base.voidedTickets + next.voidedTickets,
    uncertainVaultUses: base.uncertainVaultUses + next.uncertainVaultUses,
    pausedRoutines: base.pausedRoutines + next.pausedRoutines,
    estoppedRuns: base.estoppedRuns + next.estoppedRuns,
    uncertainRunSteps: base.uncertainRunSteps + next.uncertainRunSteps,
    cancelledDelegations: base.cancelledDelegations + next.cancelledDelegations,
    estoppedRooms: base.estoppedRooms + next.estoppedRooms,
    haltedRoomChains: base.haltedRoomChains + next.haltedRoomChains,
    saturatedGuardLedgers: base.saturatedGuardLedgers + next.saturatedGuardLedgers,
  };
}
