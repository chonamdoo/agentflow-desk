import { createHash, randomUUID } from "node:crypto";
import {
  closeSync,
  existsSync,
  constants as fsConstants,
  fsyncSync,
  lstatSync,
  mkdirSync,
  openSync,
  readdirSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmSync,
  statfsSync,
  statSync,
  writeSync,
} from "node:fs";
import { join, posix, resolve, sep } from "node:path";
import type { QaPlatform, QaTestResult, QaVerdict } from "@codeden/contracts";
import { and, eq, sql } from "drizzle-orm";
import type { Db } from "../db/client";
import { qaArtifacts, qaAttempts } from "../db/schema-qa";
import {
  badRequest,
  conflict,
  insufficientStorage,
  notFound,
  payloadTooLarge,
} from "../services/errors";

const SAFE_SEGMENT_RE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/;
const SHA256_HEX_RE = /^[0-9a-f]{64}$/;
const TEMP_FILE_PREFIX = ".tmp-";

export const QA_ARTIFACT_DEFAULT_LIMITS = {
  maxFileBytes: 20 * 1024 * 1024,
  maxJobBytes: 200 * 1024 * 1024,
  maxTotalBytes: 5 * 1024 * 1024 * 1024,
  minFreeBytes: 2 * 1024 * 1024 * 1024,
  orphanMaxAgeMs: 60 * 60 * 1000,
} as const;

export interface QaArtifactLimits {
  readonly maxFileBytes: number;
  readonly maxJobBytes: number;
  readonly maxTotalBytes: number;
  readonly minFreeBytes: number;
  readonly orphanMaxAgeMs: number;
}

export type QaArtifactLifecycleStep =
  | "temp_write_and_fsync"
  | "verify_digest"
  | "atomic_rename"
  | "dir_fsync"
  | "db_insert";

export interface QaArtifactFsOps {
  readonly writeTempAndSync: (tempPath: string, bytes: Uint8Array) => void;
  readonly verifyFile: (filePath: string) => { readonly sha256: string; readonly bytes: number };
  readonly renameAtomic: (fromPath: string, toPath: string) => void;
  readonly syncDir: (dirPath: string) => void;
  readonly unlinkQuiet: (filePath: string) => void;
}

export interface QaArtifactStoreOptions {
  readonly db: Db;
  readonly artifactRootDir: string;
  readonly limits?: Partial<QaArtifactLimits>;
  readonly getFreeBytes?: (dirPath: string) => number;
  readonly now?: () => number;
  readonly fsOps?: Partial<QaArtifactFsOps>;
  readonly onLifecycleStep?: (step: QaArtifactLifecycleStep) => void;
}

export interface QaStoredArtifactRecord {
  readonly requestId: string;
  readonly platform: QaPlatform;
  readonly attempt: number;
  readonly artifactId: string;
  readonly kind: string;
  readonly relativePath: string;
  readonly sha256: string;
  readonly bytes: number;
  readonly createdAt: string;
}

export interface StoreQaArtifactInput {
  readonly requestId: string;
  readonly platform: QaPlatform;
  readonly attempt: number;
  readonly artifactId: string;
  readonly kind: string;
  readonly bytes: Uint8Array;
  readonly expectedSha256?: string;
  readonly expectedBytes?: number;
}

export interface StoreQaArtifactResult {
  readonly status: 200;
  readonly deduplicated: boolean;
  readonly artifact: QaStoredArtifactRecord;
}

export interface QaArtifactCleanupReport {
  readonly removedTempFiles: readonly string[];
  readonly removedOrphanFiles: readonly string[];
  readonly keptRecentOrphans: readonly string[];
}

export interface CommitQaAttemptResultInput {
  readonly requestId: string;
  readonly platform: QaPlatform;
  readonly attempt: number;
  readonly verdict: QaVerdict;
  readonly code: string | null;
  readonly builtCommitSha: string | null;
  readonly artifactSha256: string | null;
  readonly installedSha256: string | null;
  readonly appQaRunId: string | null;
  readonly deviceId: string | null;
  readonly deviceName: string | null;
  readonly osVersion: string | null;
  readonly requiredTestIds: readonly string[];
  readonly tests: readonly QaTestResult[];
  readonly summaryJson: string | null;
  readonly resultSha256: string;
  readonly failedStep: string | null;
  readonly artifactIds: readonly string[];
}

function defaultGetFreeBytes(dirPath: string): number {
  const stats = statfsSync(dirPath);
  return stats.bavail * stats.bsize;
}

function defaultWriteTempAndSync(tempPath: string, bytes: Uint8Array): void {
  const fd = openSync(
    tempPath,
    fsConstants.O_WRONLY | fsConstants.O_CREAT | fsConstants.O_EXCL,
    0o600,
  );
  try {
    let offset = 0;
    while (offset < bytes.byteLength) {
      const written = writeSync(fd, bytes, offset, bytes.byteLength - offset);
      if (written <= 0) {
        throw new Error("Short write while persisting QA artifact temp file");
      }
      offset += written;
    }
    fsyncSync(fd);
  } finally {
    closeSync(fd);
  }
}

function defaultVerifyFile(filePath: string): { readonly sha256: string; readonly bytes: number } {
  const stats = statSync(filePath);
  if (!stats.isFile()) {
    throw badRequest("Artifact temp target is not a regular file");
  }
  const content = readFileSync(filePath);
  if (content.byteLength !== stats.size) {
    throw badRequest("Artifact size changed during verification", "size_mismatch");
  }
  return {
    sha256: createHash("sha256").update(content).digest("hex"),
    bytes: content.byteLength,
  };
}

function defaultSyncDir(dirPath: string): void {
  let fd: number | undefined;
  try {
    fd = openSync(dirPath, fsConstants.O_RDONLY);
    fsyncSync(fd);
  } catch (error) {
    const code = readErrorCode(error);
    if (code !== "EINVAL" && code !== "EISDIR" && code !== "EPERM" && code !== "EBADF") {
      throw error;
    }
  } finally {
    if (fd !== undefined) {
      closeSync(fd);
    }
  }
}

function defaultUnlinkQuiet(filePath: string): void {
  try {
    rmSync(filePath, { force: true });
  } catch {
    return;
  }
}

const DEFAULT_FS_OPS: QaArtifactFsOps = {
  writeTempAndSync: defaultWriteTempAndSync,
  verifyFile: defaultVerifyFile,
  renameAtomic: (fromPath, toPath) => renameSync(fromPath, toPath),
  syncDir: defaultSyncDir,
  unlinkQuiet: defaultUnlinkQuiet,
};

function readErrorCode(error: unknown): string | undefined {
  if (typeof error !== "object" || error === null) return undefined;
  if ("code" in error && typeof (error as { code?: unknown }).code === "string") {
    return (error as { code: string }).code;
  }
  if ("cause" in error) {
    return readErrorCode((error as { cause?: unknown }).cause);
  }
  return undefined;
}

function readErrorNumberCode(error: unknown): number | undefined {
  if (typeof error !== "object" || error === null) return undefined;
  if ("errcode" in error && typeof (error as { errcode?: unknown }).errcode === "number") {
    return (error as { errcode: number }).errcode;
  }
  if ("cause" in error) {
    return readErrorNumberCode((error as { cause?: unknown }).cause);
  }
  return undefined;
}

function readFullErrorMessage(error: unknown): string {
  if (error instanceof Error) {
    const causeMsg = error.cause !== undefined ? ` ${readFullErrorMessage(error.cause)}` : "";
    return `${error.message}${causeMsg}`;
  }
  return String(error);
}

function isEnospcError(error: unknown): boolean {
  const code = readErrorCode(error);
  if (code === "ENOSPC" || code === "SQLITE_FULL") return true;
  if (readErrorNumberCode(error) === 13) return true;
  const msg = readFullErrorMessage(error);
  return /\bENOSPC\b|no space left on device|database or disk is full|SQLITE_FULL/i.test(msg);
}

function isUniqueConstraintError(error: unknown): boolean {
  const code = readErrorCode(error);
  if (code === "SQLITE_CONSTRAINT_PRIMARYKEY" || code === "SQLITE_CONSTRAINT_UNIQUE") return true;
  return /UNIQUE constraint failed|PRIMARY KEY constraint failed/i.test(
    readFullErrorMessage(error),
  );
}

function assertSafeSegment(value: string, label: string): void {
  if (!SAFE_SEGMENT_RE.test(value) || value.includes("..")) {
    throw badRequest(`Invalid ${label}`);
  }
}

function assertValidAttempt(attempt: number): void {
  if (!Number.isSafeInteger(attempt) || attempt < 1) {
    throw badRequest("Invalid attempt number");
  }
}

function assertValidPlatform(platform: QaPlatform): void {
  if (platform !== "android" && platform !== "ios") {
    throw badRequest("Invalid QA platform");
  }
}

function computeSha256(bytes: Uint8Array): string {
  return createHash("sha256").update(bytes).digest("hex");
}

function artifactRelativePath(
  requestId: string,
  platform: QaPlatform,
  attempt: number,
  artifactId: string,
): string {
  return posix.join("requests", requestId, platform, String(attempt), artifactId);
}

function isInsideRoot(canonicalRoot: string, candidate: string): boolean {
  return candidate === canonicalRoot || candidate.startsWith(`${canonicalRoot}${sep}`);
}

export class QaArtifactStore {
  private readonly db: Db;
  private readonly artifactRootDir: string;
  private readonly limits: QaArtifactLimits;
  private readonly getFreeBytes: (dirPath: string) => number;
  private readonly now: () => number;
  private readonly fsOps: QaArtifactFsOps;
  private readonly onLifecycleStep?: (step: QaArtifactLifecycleStep) => void;

  constructor(options: QaArtifactStoreOptions) {
    this.db = options.db;
    this.artifactRootDir = resolve(options.artifactRootDir);
    this.limits = {
      ...QA_ARTIFACT_DEFAULT_LIMITS,
      ...options.limits,
    };
    this.getFreeBytes = options.getFreeBytes ?? defaultGetFreeBytes;
    this.now = options.now ?? (() => Date.now());
    this.fsOps = {
      ...DEFAULT_FS_OPS,
      ...options.fsOps,
    };
    this.onLifecycleStep = options.onLifecycleStep;
  }

  /**
   * Persists an artifact using §8.7 durability order:
   * temp write in same dir -> fsync -> verify sha256/bytes -> atomic rename -> dir fsync -> DB insert.
   */
  storeArtifact(input: StoreQaArtifactInput): StoreQaArtifactResult {
    assertSafeSegment(input.requestId, "requestId");
    assertValidPlatform(input.platform);
    assertValidAttempt(input.attempt);
    assertSafeSegment(input.artifactId, "artifactId");
    const kind = input.kind.trim();
    if (kind.length === 0 || kind.length > 64) {
      throw badRequest("Invalid artifact kind");
    }
    if (input.expectedSha256 !== undefined && !SHA256_HEX_RE.test(input.expectedSha256)) {
      throw badRequest("Invalid expectedSha256");
    }

    const inputBytes = input.bytes.byteLength;
    if (input.expectedBytes !== undefined && input.expectedBytes !== inputBytes) {
      throw badRequest(
        `Artifact size mismatch (expected ${input.expectedBytes}, received ${inputBytes})`,
        "size_mismatch",
      );
    }

    const inputSha256 = computeSha256(input.bytes);
    if (input.expectedSha256 !== undefined && input.expectedSha256 !== inputSha256) {
      throw badRequest("Artifact SHA-256 mismatch", "sha256_mismatch");
    }

    const existing = this.getArtifactRow(
      input.requestId,
      input.platform,
      input.attempt,
      input.artifactId,
    );
    if (existing) {
      if (existing.sha256 === inputSha256 && existing.bytes === inputBytes) {
        return { status: 200, deduplicated: true, artifact: existing };
      }
      throw conflict(
        `Artifact ${input.artifactId} already exists with different content`,
        "artifact_conflict",
      );
    }

    this.assertAttemptExists(input.requestId, input.platform, input.attempt);
    this.enforceStorageLimits(input.requestId, input.platform, input.attempt, inputBytes);

    const relPath = artifactRelativePath(
      input.requestId,
      input.platform,
      input.attempt,
      input.artifactId,
    );
    const { targetDir, finalPath } = this.prepareConfinedTargetDir(
      input.requestId,
      input.platform,
      input.attempt,
      input.artifactId,
    );
    const tempPath = join(targetDir, `${TEMP_FILE_PREFIX}${input.artifactId}-${randomUUID()}`);

    try {
      this.onLifecycleStep?.("temp_write_and_fsync");
      this.fsOps.writeTempAndSync(tempPath, input.bytes);

      this.onLifecycleStep?.("verify_digest");
      const verified = this.fsOps.verifyFile(tempPath);
      if (verified.bytes !== inputBytes || verified.sha256 !== inputSha256) {
        throw badRequest("Persisted artifact failed post-fsync verification", "sha256_mismatch");
      }

      this.onLifecycleStep?.("atomic_rename");
      this.fsOps.renameAtomic(tempPath, finalPath);

      this.onLifecycleStep?.("dir_fsync");
      this.fsOps.syncDir(targetDir);
    } catch (error) {
      this.fsOps.unlinkQuiet(tempPath);
      if (isEnospcError(error)) {
        throw insufficientStorage("Insufficient disk space while storing QA artifact");
      }
      throw error;
    }

    const createdAt = new Date(this.now()).toISOString();
    const record: QaStoredArtifactRecord = {
      requestId: input.requestId,
      platform: input.platform,
      attempt: input.attempt,
      artifactId: input.artifactId,
      kind,
      relativePath: relPath,
      sha256: inputSha256,
      bytes: inputBytes,
      createdAt,
    };

    try {
      this.onLifecycleStep?.("db_insert");
      this.db.insert(qaArtifacts).values(record).run();
    } catch (error) {
      if (isUniqueConstraintError(error)) {
        const raced = this.getArtifactRow(
          input.requestId,
          input.platform,
          input.attempt,
          input.artifactId,
        );
        if (raced && raced.sha256 === inputSha256 && raced.bytes === inputBytes) {
          return { status: 200, deduplicated: true, artifact: raced };
        }
        throw conflict(
          `Artifact ${input.artifactId} already exists with different content`,
          "artifact_conflict",
        );
      }
      this.fsOps.unlinkQuiet(finalPath);
      if (isEnospcError(error)) {
        throw insufficientStorage("Insufficient storage while recording QA artifact metadata");
      }
      throw error;
    }

    return { status: 200, deduplicated: false, artifact: record };
  }

  readArtifact(
    requestId: string,
    platform: QaPlatform,
    attempt: number,
    artifactId: string,
  ): { readonly artifact: QaStoredArtifactRecord; readonly bytes: Buffer } {
    assertSafeSegment(requestId, "requestId");
    assertValidPlatform(platform);
    assertValidAttempt(attempt);
    assertSafeSegment(artifactId, "artifactId");

    const row = this.getArtifactRow(requestId, platform, attempt, artifactId);
    if (!row) {
      throw notFound(`QA artifact not found: ${artifactId}`);
    }
    const bytes = this.readVerifiedFileBytes(row);
    return { artifact: row, bytes };
  }

  verifyArtifactsForReport(
    requestId: string,
    platform: QaPlatform,
    attempt: number,
    artifactIds: readonly string[],
  ): readonly QaStoredArtifactRecord[] {
    assertSafeSegment(requestId, "requestId");
    assertValidPlatform(platform);
    assertValidAttempt(attempt);

    const verified: QaStoredArtifactRecord[] = [];
    const seen = new Set<string>();
    for (const artifactId of artifactIds) {
      if (seen.has(artifactId)) continue;
      seen.add(artifactId);
      assertSafeSegment(artifactId, "artifactId");

      const row = this.getArtifactRow(requestId, platform, attempt, artifactId);
      if (!row) {
        throw conflict(`Referenced artifact missing from DB: ${artifactId}`, "evidence_missing");
      }
      try {
        this.readVerifiedFileBytes(row);
      } catch (error) {
        const detail = error instanceof Error ? error.message : String(error);
        throw conflict(`Referenced artifact verification failed: ${detail}`, "evidence_missing");
      }
      verified.push(row);
    }
    return verified;
  }

  /**
   * Re-verifies referenced artifacts on disk and atomically commits the attempt result (§8.7).
   * Guarantees zero PASS rows on missing evidence (409) or DB ENOSPC/SQLITE_FULL (507).
   */
  commitVerifiedAttemptResult(input: CommitQaAttemptResultInput): void {
    assertSafeSegment(input.requestId, "requestId");
    assertValidPlatform(input.platform);
    assertValidAttempt(input.attempt);
    if (!SHA256_HEX_RE.test(input.resultSha256)) {
      throw badRequest("Invalid resultSha256");
    }

    if (input.verdict === "PASS" || input.verdict === "FAIL") {
      if (!input.summaryJson || input.summaryJson.trim().length === 0) {
        throw conflict(`${input.verdict} requires summary_json evidence`, "evidence_missing");
      }
      if (input.artifactIds.length === 0) {
        throw conflict(`${input.verdict} requires verified report artifacts`, "evidence_missing");
      }
    }

    this.verifyArtifactsForReport(
      input.requestId,
      input.platform,
      input.attempt,
      input.artifactIds,
    );

    const updatedAt = new Date(this.now()).toISOString();
    try {
      this.db.transaction((tx) => {
        const existing = tx
          .select({
            requestId: qaAttempts.requestId,
            resultSha256: qaAttempts.resultSha256,
          })
          .from(qaAttempts)
          .where(
            and(
              eq(qaAttempts.requestId, input.requestId),
              eq(qaAttempts.platform, input.platform),
              eq(qaAttempts.attempt, input.attempt),
            ),
          )
          .get();

        if (!existing) {
          throw notFound(
            `QA attempt not found: ${input.requestId}/${input.platform}/${input.attempt}`,
          );
        }
        if (existing.resultSha256 !== null) {
          if (existing.resultSha256 === input.resultSha256) return;
          throw conflict("QA attempt result already recorded with a different digest");
        }

        tx.update(qaAttempts)
          .set({
            state: "reported",
            verdict: input.verdict,
            code: input.code,
            builtCommitSha: input.builtCommitSha,
            artifactSha256: input.artifactSha256,
            installedSha256: input.installedSha256,
            appQaRunId: input.appQaRunId,
            deviceId: input.deviceId,
            deviceName: input.deviceName,
            osVersion: input.osVersion,
            requiredTestIdsJson: JSON.stringify(input.requiredTestIds),
            testsJson: JSON.stringify(input.tests),
            summaryJson: input.summaryJson,
            resultSha256: input.resultSha256,
            failedStep: input.failedStep,
            updatedAt,
          })
          .where(
            and(
              eq(qaAttempts.requestId, input.requestId),
              eq(qaAttempts.platform, input.platform),
              eq(qaAttempts.attempt, input.attempt),
            ),
          )
          .run();
      });
    } catch (error) {
      if (isEnospcError(error)) {
        throw insufficientStorage("Insufficient storage while committing QA attempt result");
      }
      throw error;
    }
  }

  /**
   * Startup cleanup (§8.7): removes all orphan temp files and any unreferenced files older than
   * `orphanMaxAgeMs` (default 1 hour).
   */
  cleanupOrphans(): QaArtifactCleanupReport {
    const removedTempFiles: string[] = [];
    const removedOrphanFiles: string[] = [];
    const keptRecentOrphans: string[] = [];

    const requestsDir = join(this.artifactRootDir, "requests");
    if (!existsSync(requestsDir)) {
      return { removedTempFiles, removedOrphanFiles, keptRecentOrphans };
    }

    const committedPaths = new Set(
      this.db
        .select({ relativePath: qaArtifacts.relativePath })
        .from(qaArtifacts)
        .all()
        .map((row) => row.relativePath),
    );
    const nowMs = this.now();

    const walk = (absDir: string, relDirPosix: string): void => {
      for (const entry of readdirSync(absDir, { withFileTypes: true })) {
        const entryAbs = join(absDir, entry.name);
        const entryRelPosix = posix.join(relDirPosix, entry.name);
        const stats = lstatSync(entryAbs);
        if (stats.isSymbolicLink()) continue;
        if (stats.isDirectory()) {
          walk(entryAbs, entryRelPosix);
          continue;
        }
        if (!stats.isFile()) continue;

        if (entry.name.startsWith(TEMP_FILE_PREFIX)) {
          this.fsOps.unlinkQuiet(entryAbs);
          removedTempFiles.push(entryRelPosix);
          continue;
        }

        if (committedPaths.has(entryRelPosix)) continue;

        const ageMs = nowMs - stats.mtimeMs;
        if (ageMs >= this.limits.orphanMaxAgeMs) {
          this.fsOps.unlinkQuiet(entryAbs);
          removedOrphanFiles.push(entryRelPosix);
        } else {
          keptRecentOrphans.push(entryRelPosix);
        }
      }
    };

    walk(requestsDir, "requests");
    return { removedTempFiles, removedOrphanFiles, keptRecentOrphans };
  }

  private getArtifactRow(
    requestId: string,
    platform: QaPlatform,
    attempt: number,
    artifactId: string,
  ): QaStoredArtifactRecord | undefined {
    return this.db
      .select()
      .from(qaArtifacts)
      .where(
        and(
          eq(qaArtifacts.requestId, requestId),
          eq(qaArtifacts.platform, platform),
          eq(qaArtifacts.attempt, attempt),
          eq(qaArtifacts.artifactId, artifactId),
        ),
      )
      .get();
  }

  private assertAttemptExists(requestId: string, platform: QaPlatform, attempt: number): void {
    const row = this.db
      .select({ requestId: qaAttempts.requestId })
      .from(qaAttempts)
      .where(
        and(
          eq(qaAttempts.requestId, requestId),
          eq(qaAttempts.platform, platform),
          eq(qaAttempts.attempt, attempt),
        ),
      )
      .get();
    if (!row) {
      throw notFound(`QA attempt not found: ${requestId}/${platform}/${attempt}`);
    }
  }

  private enforceStorageLimits(
    requestId: string,
    platform: QaPlatform,
    attempt: number,
    incomingBytes: number,
  ): void {
    if (incomingBytes > this.limits.maxFileBytes) {
      throw payloadTooLarge(
        `Artifact size ${incomingBytes} exceeds single-file limit of ${this.limits.maxFileBytes} bytes`,
        "artifact_too_large",
      );
    }

    const jobSumRow = this.db
      .select({ total: sql<number>`COALESCE(SUM(${qaArtifacts.bytes}), 0)` })
      .from(qaArtifacts)
      .where(
        and(
          eq(qaArtifacts.requestId, requestId),
          eq(qaArtifacts.platform, platform),
          eq(qaArtifacts.attempt, attempt),
        ),
      )
      .get();
    if ((jobSumRow?.total ?? 0) + incomingBytes > this.limits.maxJobBytes) {
      throw insufficientStorage(
        `Attempt artifacts exceed per-job limit of ${this.limits.maxJobBytes} bytes`,
      );
    }

    const totalSumRow = this.db
      .select({ total: sql<number>`COALESCE(SUM(${qaArtifacts.bytes}), 0)` })
      .from(qaArtifacts)
      .get();
    if ((totalSumRow?.total ?? 0) + incomingBytes > this.limits.maxTotalBytes) {
      throw insufficientStorage(
        `Total QA evidence exceeds limit of ${this.limits.maxTotalBytes} bytes`,
      );
    }

    mkdirSync(this.artifactRootDir, { recursive: true });
    const freeBytes = this.getFreeBytes(this.artifactRootDir);
    if (freeBytes < this.limits.minFreeBytes) {
      throw insufficientStorage(
        `Data volume free space (${freeBytes} bytes) is below safety floor (${this.limits.minFreeBytes} bytes)`,
      );
    }
  }

  private prepareConfinedTargetDir(
    requestId: string,
    platform: QaPlatform,
    attempt: number,
    artifactId: string,
  ): { readonly targetDir: string; readonly finalPath: string } {
    mkdirSync(this.artifactRootDir, { recursive: true });
    const canonicalRoot = realpathSync.native(this.artifactRootDir);
    const targetDir = join(canonicalRoot, "requests", requestId, platform, String(attempt));
    mkdirSync(targetDir, { recursive: true });
    const canonicalTargetDir = realpathSync.native(targetDir);
    if (!isInsideRoot(canonicalRoot, canonicalTargetDir)) {
      throw badRequest("Target artifact directory escapes QA artifact root");
    }
    const finalPath = join(canonicalTargetDir, artifactId);
    if (!isInsideRoot(canonicalTargetDir, finalPath)) {
      throw badRequest("Target artifact path escapes attempt directory");
    }
    return { targetDir: canonicalTargetDir, finalPath };
  }

  private readVerifiedFileBytes(row: QaStoredArtifactRecord): Buffer {
    const canonicalRoot = realpathSync.native(this.artifactRootDir);
    const absPath = resolve(canonicalRoot, row.relativePath);
    if (!existsSync(absPath)) {
      throw conflict(`Artifact file missing on disk: ${row.artifactId}`, "evidence_missing");
    }
    const canonicalTarget = realpathSync.native(absPath);
    if (!isInsideRoot(canonicalRoot, canonicalTarget)) {
      throw conflict(`Artifact path escapes root: ${row.artifactId}`, "evidence_missing");
    }
    const stats = statSync(canonicalTarget);
    if (!stats.isFile()) {
      throw conflict(`Artifact is not a regular file: ${row.artifactId}`, "evidence_missing");
    }
    const bytes = readFileSync(canonicalTarget);
    if (bytes.byteLength !== row.bytes) {
      throw conflict(
        `Artifact size mismatch on disk for ${row.artifactId} (expected ${row.bytes}, actual ${bytes.byteLength})`,
        "evidence_missing",
      );
    }
    if (computeSha256(bytes) !== row.sha256) {
      throw conflict(`Artifact SHA-256 mismatch on disk for ${row.artifactId}`, "evidence_missing");
    }
    return bytes;
  }
}
