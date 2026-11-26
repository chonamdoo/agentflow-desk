import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { QaEvidenceSubmitRequest } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { openDatabase } from "../src/db/client";
import { qaArtifacts, qaAttempts, qaEvidenceRecords, qaNodes, qaRequests } from "../src/db/schema";
import { QaEvidenceCollector } from "../src/qa-evidence";

const VALID_SHA = "a".repeat(40);
const VALID_DIGEST = "b".repeat(64);
const TS = "2026-11-27T05:00:00.000Z";

function makeSubmitRequest(
  overrides: Partial<QaEvidenceSubmitRequest> = {},
): QaEvidenceSubmitRequest {
  return {
    projectId: "proj-mobile",
    runId: "run-qa-1",
    layer: "release_build",
    hostCli: "manual_external",
    externalManualHandoff: true,
    build: {
      platform: "android",
      packageName: "com.example.agentflow",
      sourceCommitSha: VALID_SHA,
      artifactSha256: VALID_DIGEST,
      versionCode: 42,
      versionName: "1.4.2",
      buildVariant: "release",
      producer: "ci-build",
    },
    device: null,
    triage: null,
    transitions: [],
    staticPreflight: null,
    manualVerification: null,
    storeDecision: null,
    artifacts: [],
    unverifiedScopeNote: null,
    ...overrides,
  };
}

describe("QA persistence (schema-qa & DB-backed QaEvidenceCollector)", () => {
  const tempDirs: string[] = [];

  afterEach(() => {
    for (const dir of tempDirs.splice(0)) {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  function makeTempDir(prefix: string): string {
    const dir = mkdtempSync(join(tmpdir(), prefix));
    tempDirs.push(dir);
    return dir;
  }

  it("creates all QA tables via Drizzle migrations with expected primary keys", () => {
    const dir = makeTempDir("qa-schema-");
    const dbPath = join(dir, "agentflow.db");
    const database = openDatabase(dbPath);
    try {
      const tables = (
        database.client
          .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'qa_%'")
          .all() as Array<{ name: string }>
      )
        .map((row) => row.name)
        .sort();

      expect(tables).toEqual([
        "qa_artifacts",
        "qa_attempts",
        "qa_evidence_records",
        "qa_nodes",
        "qa_requests",
      ]);

      const now = TS;
      database.db
        .insert(qaRequests)
        .values({
          requestId: "req-1",
          projectId: "proj-1",
          afRun: "af-run-1",
          cardKey: "card:1",
          afRequestId: null,
          commitSha: VALID_SHA,
          suiteId: "smoke-mobile",
          suiteVersion: "v1",
          requiredPlatformsJson: JSON.stringify(["android", "ios"]),
          payloadSha256: VALID_DIGEST,
          state: "draft",
          requestedBy: "desktop_owner:local-human",
          approvedBy: null,
          approvedAt: null,
          createdAt: now,
          updatedAt: now,
        })
        .run();

      database.db
        .insert(qaAttempts)
        .values({
          requestId: "req-1",
          platform: "android",
          attempt: 1,
          cause: "initial",
          state: "queued",
          createdAt: now,
          updatedAt: now,
        })
        .run();

      database.db
        .insert(qaArtifacts)
        .values({
          requestId: "req-1",
          platform: "android",
          attempt: 1,
          artifactId: "summary.json",
          kind: "summary_json",
          relativePath: "requests/req-1/android/1/summary.json",
          sha256: VALID_DIGEST,
          bytes: 128,
          createdAt: now,
        })
        .run();

      database.db
        .insert(qaNodes)
        .values({
          nodeId: "node-mac-1",
          sessionId: "sess-qa-node-1",
          label: "Mac Studio QA",
          platformsJson: JSON.stringify(["android", "ios"]),
          projectIdsJson: JSON.stringify(["proj-1"]),
          state: "active",
          lastSeenAt: now,
          createdAt: now,
          updatedAt: now,
        })
        .run();

      expect(database.db.select().from(qaRequests).all()).toHaveLength(1);
      expect(database.db.select().from(qaAttempts).all()).toHaveLength(1);
      expect(database.db.select().from(qaArtifacts).all()).toHaveLength(1);
      expect(database.db.select().from(qaNodes).all()).toHaveLength(1);
    } finally {
      database.close();
    }
  });

  it("persists QaEvidenceCollector records across store re-instantiation and DB restart", () => {
    const dir = makeTempDir("qa-evidence-persist-");
    const dbPath = join(dir, "agentflow.db");
    const artifactRoot = join(dir, "qa-evidence");
    mkdirSync(join(artifactRoot, "captures"), { recursive: true });

    const imgBytes = Buffer.from("\xff\xd8\xffJPEG-PERSIST-TEST", "latin1");
    const imgSha = createHash("sha256").update(imgBytes).digest("hex");
    writeFileSync(join(artifactRoot, "captures", "shot.jpg"), imgBytes);

    let evidenceId: string;
    const firstDb = openDatabase(dbPath);
    try {
      const firstStore = new QaEvidenceCollector({
        db: firstDb.db,
        artifactRootDir: artifactRoot,
      });
      const created = firstStore.submit(
        makeSubmitRequest({
          artifacts: [
            {
              artifactId: "shot-1",
              kind: "moru_screenshot_jpeg",
              relativePath: "captures/shot.jpg",
              mimeType: "image/jpeg",
              sha256: imgSha,
              sizeBytes: imgBytes.length,
              capturedAt: TS,
              humanExportApproved: false,
            },
          ],
        }),
        "desktop_owner:local-human",
        TS,
      );
      evidenceId = created.evidenceId;

      const sameSessionSecondStore = new QaEvidenceCollector({
        db: firstDb.db,
        artifactRootDir: artifactRoot,
      });
      expect(sameSessionSecondStore.getById(evidenceId)).toEqual(created);
    } finally {
      firstDb.close();
    }

    const reopenedDb = openDatabase(dbPath);
    try {
      const restartedStore = new QaEvidenceCollector({
        db: reopenedDb.db,
        artifactRootDir: artifactRoot,
      });
      const fetched = restartedStore.getById(evidenceId);
      expect(fetched).not.toBeNull();
      expect(fetched?.evidenceId).toBe(evidenceId);
      expect(fetched?.projectId).toBe("proj-mobile");
      expect(fetched?.verdict.status).toBe("observed_valid");
      expect(fetched?.verdict.isAfRunDone).toBe(false);

      const listed = restartedStore.list({ projectId: "proj-mobile", layer: "release_build" }, TS);
      expect(listed.records).toHaveLength(1);
      expect(listed.records[0]?.evidenceId).toBe(evidenceId);
      expect(listed.countsByLayer.release_build).toBe(1);

      const image = restartedStore.readImage(evidenceId, "shot-1");
      expect(image.ok).toBe(true);
      if (image.ok) {
        expect(image.bytes.equals(imgBytes)).toBe(true);
      }

      const dbRows = reopenedDb.db.select().from(qaEvidenceRecords).all();
      expect(dbRows).toHaveLength(1);
      expect(dbRows[0]?.evidenceId).toBe(evidenceId);
    } finally {
      reopenedDb.close();
    }
  });

  it("evicts oldest persisted evidence records when maxRecords is exceeded", () => {
    const dir = makeTempDir("qa-evidence-evict-");
    const dbPath = join(dir, "agentflow.db");
    const db = openDatabase(dbPath);
    try {
      const store = new QaEvidenceCollector({ db: db.db, maxRecords: 2 });
      const first = store.submit(makeSubmitRequest({ runId: "run-1" }), "desktop_owner:a", TS);
      const second = store.submit(makeSubmitRequest({ runId: "run-2" }), "desktop_owner:a", TS);
      const third = store.submit(makeSubmitRequest({ runId: "run-3" }), "desktop_owner:a", TS);

      const freshStore = new QaEvidenceCollector({ db: db.db, maxRecords: 2 });
      expect(freshStore.getById(first.evidenceId)).toBeNull();
      expect(freshStore.getById(second.evidenceId)?.runId).toBe("run-2");
      expect(freshStore.getById(third.evidenceId)?.runId).toBe("run-3");
      expect(freshStore.list().records.map((r) => r.runId)).toEqual(["run-2", "run-3"]);
    } finally {
      db.close();
    }
  });
});
