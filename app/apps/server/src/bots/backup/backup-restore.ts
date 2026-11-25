import { createHash } from "node:crypto";
import { constants as fsConstants } from "node:fs";
import {
  chmod,
  lstat,
  mkdir,
  mkdtemp,
  open,
  readdir,
  realpath,
  rename,
  rm,
} from "node:fs/promises";
import { dirname, join, resolve, sep } from "node:path";
import { z } from "zod";
import { readExact, StreamingChunkDecryptReader } from "./backup-archive-io";
import {
  BOT_RUNTIME_STATE_FILENAME,
  DESK_SERVER_LOCK_FILENAME,
  EncryptedBackupHeaderSchema,
  InnerBackupManifestSchema,
  MAGIC_HEADER,
  type RestoreEncryptedBackupOptions,
  type RestoreEncryptedBackupResult,
  type RestoreSafetySnapshot,
  RestoreSafetySnapshotSchema,
  ROOT_SQLITE_FILENAMES,
  type SqliteRestoreSanitizationReport,
} from "./backup-constants-and-schemas";
import {
  deriveScryptKey,
  safeTextEqual,
  sha256Buf,
  sha256Hex,
  unwrapDataKey,
} from "./backup-crypto";
import {
  acquireExclusiveServerLock,
  assertServerNotRunning,
  ensureNoSymlinkAncestors,
  validateManifestPathsStrict,
  verifyOwnedServerLockProof,
} from "./backup-path-guards";
import { mergeSqliteSanitizationReports, readLiveHomeSafetyState } from "./backup-sqlite-helpers";
import { sanitizeAndVerifyRestoredDeskDb } from "./backup-sqlite-sanitize-p45";

function normalizeLivePolicyEpochs(
  raw: Readonly<Record<string, number>> | ReadonlyMap<string, number> | undefined,
): Map<string, number> {
  const map = new Map<string, number>();
  if (!raw) return map;
  if (raw instanceof Map) {
    for (const [botId, value] of raw.entries()) {
      if (typeof value !== "number" || !Number.isSafeInteger(value) || value < 0) {
        throw new RangeError(`Invalid livePolicyEpochs value for ${botId}`);
      }
      map.set(botId, value);
    }
    return map;
  }
  const record = raw as Readonly<Record<string, number>>;
  for (const [botId, value] of Object.entries(record)) {
    if (!Object.hasOwn(record, botId)) continue;
    if (typeof value !== "number" || !Number.isSafeInteger(value) || value < 0) {
      throw new RangeError(`Invalid livePolicyEpochs value for ${botId}`);
    }
    map.set(botId, value);
  }
  return map;
}

export function applyPostRestoreSafetyState(
  snapshot: RestoreSafetySnapshot,
  livePolicyEpochs: Readonly<Record<string, number>> | ReadonlyMap<string, number> = {},
): RestoreSafetySnapshot {
  const parsed = RestoreSafetySnapshotSchema.parse(snapshot);
  const liveMap = normalizeLivePolicyEpochs(livePolicyEpochs);
  return {
    bots: parsed.bots.map((bot) => {
      const liveEpoch = liveMap.get(bot.botId) ?? 0;
      return {
        ...bot,
        policyEpoch: Math.max(bot.policyEpoch, liveEpoch) + 1,
      };
    }),
    approvals: parsed.approvals.map((approval) => ({
      ...approval,
      status: approval.status === "pending" ? "void" : approval.status,
    })),
    tickets: parsed.tickets.map((ticket) => ({
      ...ticket,
      status: ticket.status === "pending" ? "void" : ticket.status,
    })),
    vaultUses: parsed.vaultUses.map((use) => ({
      ...use,
      status: use.status === "pending" || use.status === "claimed" ? "uncertain" : use.status,
    })),
    routines: parsed.routines.map((routine) => ({
      ...routine,
      status: "paused",
    })),
  };
}

export async function restoreEncryptedBackup(
  options: RestoreEncryptedBackupOptions,
): Promise<RestoreEncryptedBackupResult> {
  const livePolicyEpochMap = normalizeLivePolicyEpochs(options.livePolicyEpochs);
  if (!options.passphrase && !options.keychainKey) {
    throw new Error("Either passphrase or keychainKey is required to restore backup");
  }
  const absTarget = resolve(options.targetDir);
  await mkdir(absTarget, { recursive: true, mode: 0o700 });
  const targetLstat = await lstat(absTarget);
  if (targetLstat.isSymbolicLink() || !targetLstat.isDirectory()) {
    throw new Error("Restore target must be a real directory");
  }
  const existingTargetEntries = await readdir(absTarget);
  const nonLockTargetEntries = existingTargetEntries.filter(
    (entry) =>
      Boolean(options.liveHomeDir) ||
      (entry !== DESK_SERVER_LOCK_FILENAME && entry !== `${DESK_SERVER_LOCK_FILENAME}.reclaim`),
  );
  if (nonLockTargetEntries.length > 0) {
    throw new Error("Refusing to restore into non-empty target directory");
  }
  const realTarget = await realpath(absTarget);

  const bundleFh = await open(options.bundleFilePath, "r");
  try {
    const bundleStat = await bundleFh.stat();
    if (bundleStat.size < MAGIC_HEADER.length + 4) {
      throw new Error("Invalid encrypted backup magic header");
    }
    const magic = await readExact(bundleFh, MAGIC_HEADER.length, 0);
    if (!magic.equals(MAGIC_HEADER)) {
      throw new Error("Invalid encrypted backup magic header");
    }
    const headerLenBuf = await readExact(bundleFh, 4, MAGIC_HEADER.length);
    const headerLen = headerLenBuf.readUInt32BE(0);
    const chunksStartOffset = MAGIC_HEADER.length + 4 + headerLen;
    if (headerLen === 0 || headerLen > 64 * 1024 || chunksStartOffset > bundleStat.size) {
      throw new Error("Invalid encrypted backup header length");
    }
    const headerBuf = await readExact(bundleFh, headerLen, MAGIC_HEADER.length + 4);
    const headerSha256Buf = sha256Buf(headerBuf);
    let headerJson: unknown;
    try {
      headerJson = JSON.parse(headerBuf.toString("utf8"));
    } catch {
      throw new Error("Encrypted backup header is not valid JSON");
    }
    const parsedHeader = EncryptedBackupHeaderSchema.safeParse(headerJson);
    if (!parsedHeader.success) {
      throw new Error(`Invalid encrypted backup header: ${z.prettifyError(parsedHeader.error)}`);
    }
    const header = parsedHeader.data;

    let dek: Buffer | null = null;
    let passphraseErr: unknown = null;
    if (options.passphrase) {
      const slot = header.wrappedKeys.find((w) => w.slot === "passphrase");
      if (slot) {
        const salt = Buffer.from(header.kdf.saltHex, "hex");
        const kek = await deriveScryptKey(options.passphrase, salt);
        try {
          dek = unwrapDataKey(kek, slot, header.bundleId);
        } catch (err) {
          passphraseErr = err;
        }
      }
    }
    if (!dek && options.keychainKey) {
      const slot = header.wrappedKeys.find((w) => w.slot === "keychain");
      if (slot) {
        try {
          dek = unwrapDataKey(options.keychainKey, slot, header.bundleId);
        } catch {
          throw new Error("Failed to unwrap backup key with keychain key");
        }
      }
    }
    if (!dek) {
      if (passphraseErr) {
        throw new Error("Failed to unwrap backup key with passphrase");
      }
      throw new Error("No matching wrapped key slot found for provided credentials");
    }

    const verifyReader = new StreamingChunkDecryptReader({
      fh: bundleFh,
      dek,
      header,
      headerSha256Buf,
      chunksStartOffset,
      fileSize: bundleStat.size,
    });
    const manifestLenBuf = await verifyReader.readExactBytes(4);
    const manifestLen = manifestLenBuf.readUInt32BE(0);
    if (manifestLen === 0 || manifestLen > 16 * 1024 * 1024) {
      throw new Error("Invalid inner backup manifest length");
    }
    const manifestBuf = await verifyReader.readExactBytes(manifestLen);
    if (!safeTextEqual(sha256Hex(manifestBuf), header.manifestSha256)) {
      throw new Error("Inner backup manifest SHA-256 does not match header");
    }
    let manifestJson: unknown;
    try {
      manifestJson = JSON.parse(manifestBuf.toString("utf8"));
    } catch {
      throw new Error("Inner backup manifest is not valid JSON");
    }
    const parsedManifest = InnerBackupManifestSchema.safeParse(manifestJson);
    if (!parsedManifest.success) {
      throw new Error(`Invalid inner backup manifest: ${z.prettifyError(parsedManifest.error)}`);
    }
    const manifest = parsedManifest.data;
    validateManifestPathsStrict(
      manifest.files.map((f) => f.relativePath),
      header.vaultIncluded,
    );

    let rawRuntimeState: RestoreSafetySnapshot | undefined;
    for (const entry of manifest.files) {
      const hasher = createHash("sha256");
      const stateParts: Buffer[] = [];
      const isStateFile = entry.relativePath === BOT_RUNTIME_STATE_FILENAME;
      if (isStateFile && entry.sizeBytes > 4 * 1024 * 1024) {
        throw new Error("Restored bot-runtime-state.json exceeds 4 MiB safety limit");
      }
      await verifyReader.pipeExactBytes(entry.sizeBytes, (slice) => {
        hasher.update(slice);
        if (isStateFile) stateParts.push(Buffer.from(slice));
      });
      if (!safeTextEqual(hasher.digest("hex"), entry.sha256)) {
        throw new Error(`File SHA-256 mismatch in backup for ${entry.relativePath}`);
      }
      if (isStateFile) {
        let stateJson: unknown;
        try {
          stateJson = JSON.parse(Buffer.concat(stateParts).toString("utf8"));
        } catch {
          throw new Error("Restored bot-runtime-state.json is not valid JSON");
        }
        rawRuntimeState = RestoreSafetySnapshotSchema.parse(stateJson);
      }
    }
    await verifyReader.verifyEof();

    const writeReader = new StreamingChunkDecryptReader({
      fh: bundleFh,
      dek,
      header,
      headerSha256Buf,
      chunksStartOffset,
      fileSize: bundleStat.size,
    });
    await writeReader.readExactBytes(4 + manifestLen);

    const stageDir = await mkdtemp(join(dirname(realTarget), ".af-restore-stage-"));
    await chmod(stageDir, 0o700).catch(() => undefined);
    const realStageDir = await realpath(stageDir);
    const liveHomeResolved = options.liveHomeDir ? resolve(options.liveHomeDir) : null;
    const lockBaseDir = liveHomeResolved ?? realTarget;
    const lockPath = join(lockBaseDir, DESK_SERVER_LOCK_FILENAME);
    let usingOwnedLiveLock = false;
    let releaseLock: () => Promise<void>;
    if (options.liveServerLock) {
      if (!liveHomeResolved || !verifyOwnedServerLockProof(options.liveServerLock, lockPath)) {
        throw new Error(
          `Failed to acquire exclusive server lock (invalid liveServerLock proof): ${lockPath}`,
        );
      }
      usingOwnedLiveLock = true;
      releaseLock = async () => undefined;
    } else {
      assertServerNotRunning(lockBaseDir);
      releaseLock = await acquireExclusiveServerLock(lockPath);
    }

    let sqliteSanitization: SqliteRestoreSanitizationReport | undefined;
    let verifiedRuntimeState: RestoreSafetySnapshot | undefined;
    const resolvedEpochMap = new Map<string, number>(livePolicyEpochMap);
    try {
      let mergedEstopActive = options.liveEstopActive === true;
      let mergedEstopEpoch =
        typeof options.liveEstopEpoch === "number" &&
        Number.isSafeInteger(options.liveEstopEpoch) &&
        options.liveEstopEpoch >= 0
          ? options.liveEstopEpoch
          : 0;
      if (options.liveSafetyStateReader) {
        const readerState = options.liveSafetyStateReader();
        if (readerState.estopActive) mergedEstopActive = true;
        mergedEstopEpoch = Math.max(mergedEstopEpoch, readerState.estopEpoch);
        for (const [botId, ep] of readerState.epochs.entries()) {
          resolvedEpochMap.set(botId, Math.max(resolvedEpochMap.get(botId) ?? 0, ep));
        }
      }
      if (liveHomeResolved) {
        const liveState = readLiveHomeSafetyState(liveHomeResolved, {
          skipServerRunningCheck: usingOwnedLiveLock,
        });
        if (liveState.estopActive) mergedEstopActive = true;
        mergedEstopEpoch = Math.max(mergedEstopEpoch, liveState.estopEpoch);
        for (const [botId, ep] of liveState.epochs.entries()) {
          resolvedEpochMap.set(botId, Math.max(resolvedEpochMap.get(botId) ?? 0, ep));
        }
      }
      if (rawRuntimeState) {
        verifiedRuntimeState = applyPostRestoreSafetyState(rawRuntimeState, resolvedEpochMap);
      }

      const stageCreatedDirs: string[] = [];
      const stagedRootDbPaths: string[] = [];
      for (const entry of manifest.files) {
        const relDir = dirname(entry.relativePath);
        await ensureNoSymlinkAncestors(realStageDir, relDir, stageCreatedDirs);
        const destPath = resolve(realStageDir, entry.relativePath);
        if (!destPath.startsWith(`${realStageDir}${sep}`)) {
          throw new Error(`Restore path escaped staging root: ${entry.relativePath}`);
        }
        const writeFlags =
          fsConstants.O_WRONLY |
          fsConstants.O_CREAT |
          fsConstants.O_EXCL |
          (fsConstants.O_NOFOLLOW ?? 0);
        const outFh = await open(destPath, writeFlags, 0o600);
        try {
          if (entry.relativePath === BOT_RUNTIME_STATE_FILENAME && verifiedRuntimeState) {
            await writeReader.pipeExactBytes(entry.sizeBytes, () => undefined);
            await outFh.writeFile(
              Buffer.from(`${JSON.stringify(verifiedRuntimeState, null, 2)}\n`, "utf8"),
            );
          } else {
            await writeReader.pipeExactBytes(entry.sizeBytes, async (slice) => {
              await outFh.writeFile(slice);
            });
          }
          await outFh.sync();
        } finally {
          await outFh.close();
        }
        if (ROOT_SQLITE_FILENAMES.has(entry.relativePath.toLowerCase())) {
          stagedRootDbPaths.push(destPath);
        }
      }
      await writeReader.verifyEof();

      for (const stagedDbPath of stagedRootDbPaths) {
        const dbReport = await sanitizeAndVerifyRestoredDeskDb(
          stagedDbPath,
          resolvedEpochMap,
          mergedEstopActive,
          mergedEstopEpoch,
        );
        sqliteSanitization = mergeSqliteSanitizationReports(sqliteSanitization, dbReport);
      }

      const recheckTarget = await readdir(realTarget);
      const nonLockRecheckEntries = recheckTarget.filter(
        (entry) =>
          Boolean(liveHomeResolved) ||
          (entry !== DESK_SERVER_LOCK_FILENAME && entry !== `${DESK_SERVER_LOCK_FILENAME}.reclaim`),
      );
      if (nonLockRecheckEntries.length > 0) {
        throw new Error("Refusing to restore into non-empty target directory");
      }
      if (usingOwnedLiveLock) {
        if (!verifyOwnedServerLockProof(options.liveServerLock, lockPath)) {
          throw new Error(
            `Failed to acquire exclusive server lock (invalid liveServerLock proof): ${lockPath}`,
          );
        }
      } else if (liveHomeResolved) {
        assertServerNotRunning(liveHomeResolved);
      } else {
        assertServerNotRunning(realTarget);
      }

      const topEntries = await readdir(realStageDir);
      const movedTargets: string[] = [];
      try {
        for (const name of topEntries) {
          const fromPath = join(realStageDir, name);
          const toPath = join(realTarget, name);
          await rename(fromPath, toPath);
          movedTargets.push(toPath);
        }
      } catch (moveError) {
        for (const moved of movedTargets.reverse()) {
          await rm(moved, { recursive: true, force: true }).catch(() => undefined);
        }
        throw moveError;
      }
    } finally {
      await releaseLock();
      await rm(stageDir, { recursive: true, force: true }).catch(() => undefined);
    }

    const finalSafetyState =
      verifiedRuntimeState ??
      (options.postRestoreState
        ? applyPostRestoreSafetyState(options.postRestoreState, resolvedEpochMap)
        : undefined);

    return {
      header,
      manifest,
      restoredFileCount: manifest.files.length,
      ...(finalSafetyState ? { postRestoreState: finalSafetyState } : {}),
      ...(sqliteSanitization ? { sqliteSanitization } : {}),
    };
  } finally {
    await bundleFh.close();
  }
}
