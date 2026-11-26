import { createHash } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  rmSync,
  utimesSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { and, eq } from "drizzle-orm";
import { afterEach, describe, expect, it } from "vitest";
import { openDatabase } from "../src/db/client";
import { qaArtifacts, qaAttempts, qaRequests } from "../src/db/schema";
import { QaArtifactStore } from "../src/qa";
import { ServiceError } from "../src/services/errors";

const VALID_COMMIT = "1".repeat(40);
const VALID_PAYLOAD_SHA = "2".repeat(64);
const TS = "2026-11-27T05:10:00.000Z";

function sha256(buf: Buffer | Uint8Array): string {
  return createHash("sha256").update(buf).digest("hex");
}

function seedAttempt(
  db: ReturnType<typeof openDatabase>["db"],
  requestId = "req-art-1",
  platform: "android" | "ios" = "android",
  attempt = 1,
): void {
  db.insert(qaRequests)
    .values({
      requestId,
      projectId: "proj-mobile",
      afRun: "af-run-art-1",
      cardKey: "card:art-1",
      afRequestId: null,
      commitSha: VALID_COMMIT,
      suiteId: "smoke-mobile",
      suiteVersion: "v1",
      requiredPlatformsJson: JSON.stringify([platform]),
      payloadSha256: VALID_PAYLOAD_SHA,
      state: "approved",
      requestedBy: "desktop_owner:local",
      approvedBy: "desktop_owner:local",
      approvedAt: TS,
      createdAt: TS,
      updatedAt: TS,
    })
    .onConflictDoNothing()
    .run();

  db.insert(qaAttempts)
    .values({
      requestId,
      platform,
      attempt,
      cause: "initial",
      state: "running",
      createdAt: TS,
      updatedAt: TS,
    })
    .onConflictDoNothing()
    .run();
}

describe("QA artifact upload, durability, quotas, idempotency, cleanup, and ENOSPC (§8.7)", () => {
  const tempDirs: string[] = [];

  afterEach(() => {
    for (const dir of tempDirs.splice(0)) {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  function setup(opts?: {
    freeBytes?: number;
    maxFileBytes?: number;
    maxJobBytes?: number;
    maxTotalBytes?: number;
    minFreeBytes?: number;
    orphanMaxAgeMs?: number;
    nowMs?: number;
  }) {
    const dir = mkdtempSync(join(tmpdir(), "qa-artifacts-"));
    tempDirs.push(dir);
    const dbPath = join(dir, "agentflow.db");
    const artifactRootDir = join(dir, "qa-evidence");
    mkdirSync(artifactRootDir, { recursive: true });
    const database = openDatabase(dbPath);
    seedAttempt(database.db);

    const store = new QaArtifactStore({
      db: database.db,
      artifactRootDir,
      limits: {
        ...(opts?.maxFileBytes !== undefined ? { maxFileBytes: opts.maxFileBytes } : {}),
        ...(opts?.maxJobBytes !== undefined ? { maxJobBytes: opts.maxJobBytes } : {}),
        ...(opts?.maxTotalBytes !== undefined ? { maxTotalBytes: opts.maxTotalBytes } : {}),
        ...(opts?.minFreeBytes !== undefined ? { minFreeBytes: opts.minFreeBytes } : {}),
        ...(opts?.orphanMaxAgeMs !== undefined ? { orphanMaxAgeMs: opts.orphanMaxAgeMs } : {}),
      },
      getFreeBytes: () => opts?.freeBytes ?? 10 * 1024 * 1024 * 1024,
      now: () => opts?.nowMs ?? Date.parse(TS),
    });

    return { dir, dbPath, artifactRootDir, database, store };
  }

  it("writes temp file -> fsync -> verifies sha256/bytes -> atomic rename -> dir fsync -> DB insert in order", () => {
    const { database, artifactRootDir } = setup();
    const events: string[] = [];
    const bytes = Buffer.from(
      '{"status":"PASS","tests":[{"id":"launch","status":"PASS"}]}',
      "utf8",
    );
    const digest = sha256(bytes);

    try {
      const store = new QaArtifactStore({
        db: database.db,
        artifactRootDir,
        getFreeBytes: () => 10 * 1024 * 1024 * 1024,
        onLifecycleStep: (step) => events.push(step),
      });

      const res = store.storeArtifact({
        requestId: "req-art-1",
        platform: "android",
        attempt: 1,
        artifactId: "summary.json",
        kind: "summary_json",
        bytes,
        expectedSha256: digest,
        expectedBytes: bytes.length,
      });

      expect(res.status).toBe(200);
      expect(res.deduplicated).toBe(false);
      expect(res.artifact.sha256).toBe(digest);
      expect(res.artifact.bytes).toBe(bytes.length);
      expect(res.artifact.relativePath).toBe("requests/req-art-1/android/1/summary.json");

      expect(events).toEqual([
        "temp_write_and_fsync",
        "verify_digest",
        "atomic_rename",
        "dir_fsync",
        "db_insert",
      ]);

      const read = store.readArtifact("req-art-1", "android", 1, "summary.json");
      expect(read.bytes.equals(bytes)).toBe(true);
      expect(read.artifact.sha256).toBe(digest);
    } finally {
      database.close();
    }
  });

  it("returns 200 without overwrite on identical re-upload and 409 conflict on different content", () => {
    const { database, store, artifactRootDir } = setup();
    try {
      const original = Buffer.from("report-v1-content", "utf8");
      const first = store.storeArtifact({
        requestId: "req-art-1",
        platform: "android",
        attempt: 1,
        artifactId: "report.html",
        kind: "report",
        bytes: original,
        expectedSha256: sha256(original),
      });
      expect(first.status).toBe(200);
      expect(first.deduplicated).toBe(false);

      const second = store.storeArtifact({
        requestId: "req-art-1",
        platform: "android",
        attempt: 1,
        artifactId: "report.html",
        kind: "report",
        bytes: original,
        expectedSha256: sha256(original),
      });
      expect(second.status).toBe(200);
      expect(second.deduplicated).toBe(true);
      expect(second.artifact.sha256).toBe(sha256(original));

      const different = Buffer.from("report-v2-tampered", "utf8");
      let caught: unknown;
      try {
        store.storeArtifact({
          requestId: "req-art-1",
          platform: "android",
          attempt: 1,
          artifactId: "report.html",
          kind: "report",
          bytes: different,
          expectedSha256: sha256(different),
        });
      } catch (err) {
        caught = err;
      }
      expect(caught).toBeInstanceOf(ServiceError);
      expect((caught as ServiceError).status).toBe(409);

      const read = store.readArtifact("req-art-1", "android", 1, "report.html");
      expect(read.bytes.equals(original)).toBe(true);
      const dirFiles = readdirSync(join(artifactRootDir, "requests/req-art-1/android/1"));
      expect(dirFiles).toEqual(["report.html"]);
    } finally {
      database.close();
    }
  });

  it("rejects with 507 when free disk space is below 2GB floor and enforces single-file, job, and total limits", () => {
    const lowDisk = setup({
      freeBytes: 2 * 1024 * 1024 * 1024 - 1,
    });
    try {
      const payload = Buffer.from("small-payload", "utf8");
      let err: unknown;
      try {
        lowDisk.store.storeArtifact({
          requestId: "req-art-1",
          platform: "android",
          attempt: 1,
          artifactId: "small.txt",
          kind: "log",
          bytes: payload,
        });
      } catch (e) {
        err = e;
      }
      expect(err).toBeInstanceOf(ServiceError);
      expect((err as ServiceError).status).toBe(507);
      expect((err as ServiceError).code).toBe("insufficient_storage");
      expect(lowDisk.database.db.select().from(qaArtifacts).all()).toHaveLength(0);
    } finally {
      lowDisk.database.close();
    }

    const capped = setup({
      maxFileBytes: 100,
      maxJobBytes: 150,
      maxTotalBytes: 200,
      minFreeBytes: 1024,
      freeBytes: 1024 * 1024,
    });
    try {
      seedAttempt(capped.database.db, "req-art-2", "ios", 1);

      let fileTooLargeErr: unknown;
      try {
        capped.store.storeArtifact({
          requestId: "req-art-1",
          platform: "android",
          attempt: 1,
          artifactId: "too-big.bin",
          kind: "screenshot",
          bytes: Buffer.alloc(101, 1),
        });
      } catch (e) {
        fileTooLargeErr = e;
      }
      expect(fileTooLargeErr).toBeInstanceOf(ServiceError);
      expect([413, 507]).toContain((fileTooLargeErr as ServiceError).status);

      capped.store.storeArtifact({
        requestId: "req-art-1",
        platform: "android",
        attempt: 1,
        artifactId: "a1.bin",
        kind: "screenshot",
        bytes: Buffer.alloc(90, 2),
      });

      let jobCapErr: unknown;
      try {
        capped.store.storeArtifact({
          requestId: "req-art-1",
          platform: "android",
          attempt: 1,
          artifactId: "a2.bin",
          kind: "screenshot",
          bytes: Buffer.alloc(70, 3),
        });
      } catch (e) {
        jobCapErr = e;
      }
      expect(jobCapErr).toBeInstanceOf(ServiceError);
      expect((jobCapErr as ServiceError).status).toBe(507);

      capped.store.storeArtifact({
        requestId: "req-art-2",
        platform: "ios",
        attempt: 1,
        artifactId: "b1.bin",
        kind: "screenshot",
        bytes: Buffer.alloc(80, 4),
      });

      let totalCapErr: unknown;
      try {
        capped.store.storeArtifact({
          requestId: "req-art-2",
          platform: "ios",
          attempt: 1,
          artifactId: "b2.bin",
          kind: "screenshot",
          bytes: Buffer.alloc(40, 5),
        });
      } catch (e) {
        totalCapErr = e;
      }
      expect(totalCapErr).toBeInstanceOf(ServiceError);
      expect((totalCapErr as ServiceError).status).toBe(507);
    } finally {
      capped.database.close();
    }
  });

  it("cleans up orphan temp files immediately and unreferenced files older than 1 hour on restart", () => {
    const nowMs = Date.parse("2026-11-27T10:00:00.000Z");
    const { database, store, artifactRootDir } = setup({ nowMs });
    try {
      const committedBytes = Buffer.from("committed-evidence", "utf8");
      store.storeArtifact({
        requestId: "req-art-1",
        platform: "android",
        attempt: 1,
        artifactId: "committed.json",
        kind: "summary_json",
        bytes: committedBytes,
      });

      const attemptDir = join(artifactRootDir, "requests/req-art-1/android/1");
      const orphanTemp = join(attemptDir, ".tmp-crashed-upload-1234");
      const oldOrphan = join(attemptDir, "orphan-old.png");
      const freshOrphan = join(attemptDir, "orphan-recent.png");

      writeFileSync(orphanTemp, "partial-bytes");
      writeFileSync(oldOrphan, "stale-orphan");
      writeFileSync(freshOrphan, "recent-orphan");

      const twoHoursAgo = new Date(nowMs - 2 * 60 * 60 * 1000);
      const tenMinutesAgo = new Date(nowMs - 10 * 60 * 1000);
      utimesSync(orphanTemp, tenMinutesAgo, tenMinutesAgo);
      utimesSync(oldOrphan, twoHoursAgo, twoHoursAgo);
      utimesSync(freshOrphan, tenMinutesAgo, tenMinutesAgo);

      const restartedStore = new QaArtifactStore({
        db: database.db,
        artifactRootDir,
        now: () => nowMs,
      });
      const report = restartedStore.cleanupOrphans();

      expect(report.removedTempFiles).toContain(
        "requests/req-art-1/android/1/.tmp-crashed-upload-1234",
      );
      expect(report.removedOrphanFiles).toContain("requests/req-art-1/android/1/orphan-old.png");
      expect(report.keptRecentOrphans).toContain("requests/req-art-1/android/1/orphan-recent.png");

      expect(existsSync(orphanTemp)).toBe(false);
      expect(existsSync(oldOrphan)).toBe(false);
      expect(existsSync(freshOrphan)).toBe(true);
      expect(existsSync(join(attemptDir, "committed.json"))).toBe(true);
    } finally {
      database.close();
    }
  });

  it("handles ENOSPC on file write with 507 and on DB write with zero PASS rows and no partial commit", () => {
    const { database, artifactRootDir } = setup();
    try {
      const enospcWriteStore = new QaArtifactStore({
        db: database.db,
        artifactRootDir,
        getFreeBytes: () => 10 * 1024 * 1024 * 1024,
        fsOps: {
          writeTempAndSync: (tempPath) => {
            writeFileSync(tempPath, "partial");
            const err = Object.assign(new Error("ENOSPC: no space left on device"), {
              code: "ENOSPC",
            });
            throw err;
          },
        },
      });

      let writeErr: unknown;
      try {
        enospcWriteStore.storeArtifact({
          requestId: "req-art-1",
          platform: "android",
          attempt: 1,
          artifactId: "summary.json",
          kind: "summary_json",
          bytes: Buffer.from('{"ok":true}', "utf8"),
        });
      } catch (e) {
        writeErr = e;
      }
      expect(writeErr).toBeInstanceOf(ServiceError);
      expect((writeErr as ServiceError).status).toBe(507);
      expect((writeErr as ServiceError).code).toBe("insufficient_storage");
      expect(database.db.select().from(qaArtifacts).all()).toHaveLength(0);

      const attemptDir = join(artifactRootDir, "requests/req-art-1/android/1");
      if (existsSync(attemptDir)) {
        expect(readdirSync(attemptDir)).toEqual([]);
      }

      const normalStore = new QaArtifactStore({
        db: database.db,
        artifactRootDir,
        getFreeBytes: () => 10 * 1024 * 1024 * 1024,
      });
      const summaryBytes = Buffer.from('{"status":"PASS"}', "utf8");
      const reportBytes = Buffer.from("<html>report</html>", "utf8");
      normalStore.storeArtifact({
        requestId: "req-art-1",
        platform: "android",
        attempt: 1,
        artifactId: "summary.json",
        kind: "summary_json",
        bytes: summaryBytes,
      });
      normalStore.storeArtifact({
        requestId: "req-art-1",
        platform: "android",
        attempt: 1,
        artifactId: "report.html",
        kind: "report",
        bytes: reportBytes,
      });

      database.client.exec(`
        CREATE TRIGGER test_inject_enospc_qa_attempts
        BEFORE UPDATE ON qa_attempts
        BEGIN
          SELECT RAISE(ABORT, 'database or disk is full (ENOSPC)');
        END;
      `);

      let dbErr: unknown;
      try {
        normalStore.commitVerifiedAttemptResult({
          requestId: "req-art-1",
          platform: "android",
          attempt: 1,
          verdict: "PASS",
          code: null,
          builtCommitSha: VALID_COMMIT,
          artifactSha256: sha256(summaryBytes),
          installedSha256: sha256(summaryBytes),
          appQaRunId: "dq-req-art-1-android-1",
          deviceId: "emulator-5554",
          deviceName: "Pixel_8_API_35",
          osVersion: "15",
          requiredTestIds: ["smoke-launch"],
          tests: [{ id: "smoke-launch", status: "PASS" }],
          summaryJson: summaryBytes.toString("utf8"),
          resultSha256: "f".repeat(64),
          failedStep: null,
          artifactIds: ["summary.json", "report.html"],
        });
      } catch (e) {
        dbErr = e;
      }

      expect(dbErr).toBeInstanceOf(ServiceError);
      expect((dbErr as ServiceError).status).toBe(507);

      const attemptRow = database.db
        .select()
        .from(qaAttempts)
        .where(
          and(
            eq(qaAttempts.requestId, "req-art-1"),
            eq(qaAttempts.platform, "android"),
            eq(qaAttempts.attempt, 1),
          ),
        )
        .get();
      expect(attemptRow?.state).toBe("running");
      expect(attemptRow?.verdict).toBeNull();
    } finally {
      database.close();
    }
  });

  it("rejects PASS report with 409 evidence_missing when a referenced artifact is missing or altered on disk", () => {
    const { database, store, artifactRootDir } = setup();
    try {
      const summaryBytes = Buffer.from('{"status":"PASS"}', "utf8");
      store.storeArtifact({
        requestId: "req-art-1",
        platform: "android",
        attempt: 1,
        artifactId: "summary.json",
        kind: "summary_json",
        bytes: summaryBytes,
      });

      writeFileSync(
        join(artifactRootDir, "requests/req-art-1/android/1/summary.json"),
        "tampered-on-disk",
      );

      let err: unknown;
      try {
        store.commitVerifiedAttemptResult({
          requestId: "req-art-1",
          platform: "android",
          attempt: 1,
          verdict: "PASS",
          code: null,
          builtCommitSha: VALID_COMMIT,
          artifactSha256: sha256(summaryBytes),
          installedSha256: sha256(summaryBytes),
          appQaRunId: "dq-req-art-1-android-1",
          deviceId: "emulator-5554",
          deviceName: "Pixel_8_API_35",
          osVersion: "15",
          requiredTestIds: ["smoke-launch"],
          tests: [{ id: "smoke-launch", status: "PASS" }],
          summaryJson: summaryBytes.toString("utf8"),
          resultSha256: "e".repeat(64),
          failedStep: null,
          artifactIds: ["summary.json"],
        });
      } catch (e) {
        err = e;
      }

      expect(err).toBeInstanceOf(ServiceError);
      expect((err as ServiceError).status).toBe(409);
      expect((err as ServiceError).code).toBe("evidence_missing");

      const row = database.db
        .select()
        .from(qaAttempts)
        .where(
          and(
            eq(qaAttempts.requestId, "req-art-1"),
            eq(qaAttempts.platform, "android"),
            eq(qaAttempts.attempt, 1),
          ),
        )
        .get();
      expect(row?.verdict).toBeNull();
    } finally {
      database.close();
    }
  });
});
