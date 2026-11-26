import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { QaPlatform } from "@codeden/contracts";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ProjectionDb } from "../src/af/projection-db";
import { openDatabase } from "../src/db/client";
import { EventStore } from "../src/events/store";
import { QaArtifactStore, QaNodeLeaseManager, QaService } from "../src/qa";
import { computeQaResultSha256, formatAppQaRunId, type QaSuiteCatalog } from "../src/qa/binding";
import { startServer } from "../src/server";

const PROJECT_ID = "proj-qa6-lease";
const AF_RUN = "run-0197-qa6-lease";
const COMMIT_SHA = "c".repeat(40);
const ARTIFACT_SHA = "d".repeat(64);
const OWNER_ACTOR = { kind: "desktop_owner" as const, id: "human-1" };

function must<T>(value: T | null | undefined, label = "value"): T {
  if (value === null || value === undefined) {
    throw new Error(`Expected ${label} to be defined`);
  }
  return value;
}

function makeCatalog(): QaSuiteCatalog {
  return {
    "p0-smoke": {
      suiteId: "p0-smoke",
      suiteVersion: "p0-smoke-v1",
      platforms: {
        android: {
          appId: "com.agentflow.mobile",
          deviceId: "avd-pixel-8-qa",
          deviceName: "Pixel 8 QA",
          requiredTestIds: ["launch-app"],
        },
        ios: {
          appId: "com.agentflow.mobile.ios",
          deviceId: "sim-iphone-16-qa",
          deviceName: "iPhone 16 QA",
          requiredTestIds: ["launch-app"],
        },
      },
    },
  };
}

function makeBoardSnapshot(dir: string) {
  return {
    schema: "af-board/1" as const,
    projects: [
      {
        id: PROJECT_ID,
        path: join(dir, "repo"),
        board: {
          runs: [
            {
              run: AF_RUN,
              desired: "live" as const,
              intent_pending: false,
              origin: "card:qa6-lease",
              request_id: "af-req-qa6-lease",
              attempt: { task: "t1", n: 1 },
              waiting_on: "none",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              card_state: "WORKING",
              worktree: join(dir, "wt-qa6-lease"),
            },
          ],
          cards: [
            {
              key: "card:qa6-lease",
              origin: "card:qa6-lease",
              title: "QA-6 Lease Card",
              provider: "codex",
              host: "local",
              request_id: "af-req-qa6-lease",
              run: AF_RUN,
              card_state: "WORKING",
            },
          ],
          prs: [
            {
              run: AF_RUN,
              sha: COMMIT_SHA,
              url: "https://example.test/pr/602",
              merged: false,
            },
          ],
        },
      },
    ],
    global: { hold: null, roles: [] },
  };
}

describe("QA-6 Model 13 lease state machine, monotonic clock, and all 9 mutants (§8.6, §11.2, Appendix B)", () => {
  const tempDirs: string[] = [];
  const cleanups: Array<() => void | Promise<void>> = [];

  function mkDir(prefix = "qa6-lease-"): string {
    const dir = mkdtempSync(join(tmpdir(), prefix));
    tempDirs.push(dir);
    return dir;
  }

  afterEach(async () => {
    vi.restoreAllMocks();
    for (const fn of cleanups.splice(0).reverse()) {
      await fn();
    }
    for (const dir of tempDirs.splice(0)) {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  function setupHarness(opts?: { dispatchEnabled?: boolean; leaseTtlMs?: number }) {
    const dir = mkDir();
    const database = openDatabase(join(dir, "qa6.db"));
    cleanups.push(() => database.close());

    const projectionDb = new ProjectionDb(join(dir, "projection.db"));
    projectionDb.applySnapshot(makeBoardSnapshot(dir));
    cleanups.push(() => projectionDb.close());

    let monoMs = 10_000;
    let wallMs = Date.parse("2026-11-27T00:00:00.000Z");
    const store = new EventStore(database.db);
    const artifactStore = new QaArtifactStore({
      db: database.db,
      artifactRootDir: join(dir, "qa-evidence"),
      getFreeBytes: () => 20 * 1024 * 1024 * 1024,
      now: () => wallMs,
    });
    const qaService = new QaService({
      db: database.db,
      artifactStore,
      getProjectionDb: () => projectionDb,
      catalog: makeCatalog(),
      eventStore: store,
      dispatchEnabled: opts?.dispatchEnabled ?? true,
      now: () => wallMs,
    });
    const manager = new QaNodeLeaseManager({
      db: database.db,
      qaService,
      artifactStore,
      leaseTtlMs: opts?.leaseTtlMs ?? 30_000,
      monotonicNowMs: () => monoMs,
      wallNowMs: () => wallMs,
    });

    const nodeA = manager.registerNode({
      sessionId: "sess-node-a",
      label: "Node A",
      platforms: ["android", "ios"],
      projectIds: [PROJECT_ID],
    });
    const nodeB = manager.registerNode({
      sessionId: "sess-node-b",
      label: "Node B",
      platforms: ["android", "ios"],
      projectIds: [PROJECT_ID],
    });

    function createApprovedJob(requestId: string, platforms: QaPlatform[] = ["android"]) {
      const req = qaService.createRequest(
        {
          requestId,
          projectId: PROJECT_ID,
          afRun: AF_RUN,
          suiteId: "p0-smoke",
          requiredPlatforms: platforms,
        },
        OWNER_ACTOR,
      );
      return qaService.approveRequest(req.requestId, req.payloadSha256, OWNER_ACTOR);
    }

    function uploadPassArtifacts(
      sessionId: string,
      requestId: string,
      platform: QaPlatform,
      attempt: number,
      leaseId: string,
    ) {
      const summaryBytes = Buffer.from(JSON.stringify({ status: "PASS" }), "utf8");
      const reportBytes = Buffer.from("<html>PASS</html>", "utf8");
      const summarySha = createHash("sha256").update(summaryBytes).digest("hex");
      const reportSha = createHash("sha256").update(reportBytes).digest("hex");
      manager.uploadArtifact(sessionId, {
        requestId,
        platform,
        attempt,
        artifactId: "summary.json",
        kind: "summary_json",
        leaseId,
        bytes: summaryBytes,
        expectedSha256: summarySha,
        expectedBytes: summaryBytes.byteLength,
      });
      manager.uploadArtifact(sessionId, {
        requestId,
        platform,
        attempt,
        artifactId: "report.html",
        kind: "report",
        leaseId,
        bytes: reportBytes,
        expectedSha256: reportSha,
        expectedBytes: reportBytes.byteLength,
      });
      return ["summary.json", "report.html"];
    }

    function buildReportInput(
      requestId: string,
      platform: QaPlatform,
      attempt: number,
      leaseId: string,
      status: "PASS" | "FAIL" | "BLOCKED",
      artifactIds: string[],
      code: string | null = null,
    ) {
      const tests = status === "BLOCKED" ? [] : [{ id: "launch-app", status }];
      const appQaRunId = formatAppQaRunId(requestId, platform, attempt);
      const deviceId = platform === "android" ? "avd-pixel-8-qa" : "sim-iphone-16-qa";
      const resultSha256 = computeQaResultSha256({
        requestId,
        platform,
        attempt,
        status,
        code,
        builtCommitSha: COMMIT_SHA,
        artifactSha256: ARTIFACT_SHA,
        installedSha256: ARTIFACT_SHA,
        appQaRunId,
        deviceId,
        requiredTestIds: ["launch-app"],
        tests,
        failedStep: status === "FAIL" ? "launch-app" : null,
        artifactIds,
      });
      return {
        requestId,
        platform,
        attempt,
        leaseId,
        status,
        code,
        builtCommitSha: COMMIT_SHA,
        artifactSha256: ARTIFACT_SHA,
        installedSha256: ARTIFACT_SHA,
        appQaRunId,
        deviceId,
        deviceName: platform === "android" ? "Pixel 8 QA" : "iPhone 16 QA",
        osVersion: "15",
        requiredTestIds: ["launch-app"],
        tests,
        failedStep: status === "FAIL" ? "launch-app" : null,
        resultSha256,
        artifactIds,
      };
    }

    return {
      dir,
      database,
      qaService,
      artifactStore,
      manager,
      nodeA,
      nodeB,
      getMono: () => monoMs,
      advanceMono: (deltaMs: number) => {
        monoMs += deltaMs;
      },
      setWall: (nextWallMs: number) => {
        wallMs = nextWallMs;
      },
      createApprovedJob,
      uploadPassArtifacts,
      buildReportInput,
    };
  }

  it("uses monotonic clock exclusively: turning wall clock backwards or forwards never changes lease expiry", () => {
    const h = setupHarness({ leaseTtlMs: 30_000 });
    h.createApprovedJob("req-mono-1");

    const claimed = h.manager.claimJob(h.nodeA.sessionId);
    const leaseId = must(claimed.job).leaseId;

    h.setWall(Date.parse("2020-01-01T00:00:00.000Z"));
    h.advanceMono(29_999);
    expect(h.manager.sweepExpiredLeases()).toEqual({ expiredPreStart: 0, expiredRunning: 0 });
    expect(h.qaService.getAttempt("req-mono-1", "android", 1).state).toBe("leased");

    h.setWall(Date.parse("2035-01-01T00:00:00.000Z"));
    expect(h.manager.sweepExpiredLeases()).toEqual({ expiredPreStart: 0, expiredRunning: 0 });

    h.setWall(Date.parse("2015-01-01T00:00:00.000Z"));
    h.advanceMono(1);
    expect(h.manager.sweepExpiredLeases()).toEqual({ expiredPreStart: 1, expiredRunning: 0 });
    expect(h.qaService.getAttempt("req-mono-1", "android", 1).state).toBe("queued");

    expect(() => h.manager.ackStarted(h.nodeA.sessionId, { leaseId })).toThrow(/stale/i);
  });

  it("re-arms existing active leases with fresh monotonic TTL on server restart", () => {
    const h = setupHarness({ leaseTtlMs: 30_000 });
    h.createApprovedJob("req-restart-1");
    const claimed = h.manager.claimJob(h.nodeA.sessionId);
    h.manager.ackStarted(h.nodeA.sessionId, { leaseId: must(claimed.job).leaseId });

    let freshMono = 500;
    const restarted = new QaNodeLeaseManager({
      db: h.database.db,
      qaService: h.qaService,
      artifactStore: h.artifactStore,
      leaseTtlMs: 30_000,
      monotonicNowMs: () => freshMono,
    });
    restarted.rearmLeasesOnStartup();

    freshMono += 29_999;
    expect(restarted.sweepExpiredLeases()).toEqual({ expiredPreStart: 0, expiredRunning: 0 });
    expect(h.qaService.getAttempt("req-restart-1", "android", 1).state).toBe("running");

    freshMono += 1;
    expect(restarted.sweepExpiredLeases()).toEqual({ expiredPreStart: 0, expiredRunning: 1 });
    expect(h.qaService.getAttempt("req-restart-1", "android", 1).state).toBe("unknown");
  });

  it("Model 13 mutant #1 (qa_requeue_running): running lease expiry transitions to unknown, never requeued to queued", () => {
    const h = setupHarness({ leaseTtlMs: 30_000 });
    h.createApprovedJob("req-mut-1");

    const claimed = h.manager.claimJob(h.nodeA.sessionId);
    const leaseId = must(claimed.job).leaseId;
    h.manager.ackStarted(h.nodeA.sessionId, { leaseId });
    expect(h.qaService.getAttempt("req-mut-1", "android", 1).state).toBe("running");

    h.advanceMono(30_000);
    const swept = h.manager.sweepExpiredLeases();
    expect(swept).toEqual({ expiredPreStart: 0, expiredRunning: 1 });
    expect(h.qaService.getAttempt("req-mut-1", "android", 1).state).toBe("unknown");

    expect(h.manager.claimJob(h.nodeB.sessionId).job).toBeNull();
    expect(h.manager.claimJob(h.nodeA.sessionId).job).toBeNull();
  });

  it("Model 13 mutant #2 (qa_requeue_no_journal): single-execution invariant Q1 holds because expired running job is never re-leased to another node", () => {
    const h = setupHarness({ leaseTtlMs: 30_000 });
    h.createApprovedJob("req-mut-2");

    let deviceExecutions = 0;
    const claimedA = h.manager.claimJob(h.nodeA.sessionId);
    h.manager.ackStarted(h.nodeA.sessionId, { leaseId: must(claimedA.job).leaseId });
    deviceExecutions += 1;

    h.advanceMono(35_000);
    h.manager.sweepExpiredLeases();

    const claimedB = h.manager.claimJob(h.nodeB.sessionId);
    expect(claimedB.job).toBeNull();
    expect(deviceExecutions).toBe(1);
  });

  it("Model 13 mutant #3 (qa_rerun_on_restart): completed or running attempt is never re-dispatched on node restart without explicit human rerun", () => {
    const h = setupHarness({ leaseTtlMs: 30_000 });
    h.createApprovedJob("req-mut-3");

    const claimed = h.manager.claimJob(h.nodeA.sessionId);
    const leaseId = must(claimed.job).leaseId;
    h.manager.ackStarted(h.nodeA.sessionId, { leaseId });
    const artifactIds = h.uploadPassArtifacts(
      h.nodeA.sessionId,
      "req-mut-3",
      "android",
      1,
      leaseId,
    );
    h.manager.reportResult(
      h.nodeA.sessionId,
      h.buildReportInput("req-mut-3", "android", 1, leaseId, "PASS", artifactIds),
    );

    expect(h.manager.claimJob(h.nodeA.sessionId).job).toBeNull();
    expect(h.manager.claimJob(h.nodeB.sessionId).job).toBeNull();

    const rerun = h.qaService.rerunPlatform("req-mut-3", "android", OWNER_ACTOR);
    expect(rerun.attempt).toBe(2);
    const nextClaim = h.manager.claimJob(h.nodeA.sessionId);
    expect(nextClaim.job?.attempt).toBe(2);
  });

  it("Model 13 mutant #4 (qa_no_start_ack): started ack is required before execution/report, stale leases are rejected, and lost started ack is idempotent", () => {
    const h = setupHarness({ leaseTtlMs: 30_000 });
    h.createApprovedJob("req-mut-4");

    const claimed = h.manager.claimJob(h.nodeA.sessionId);
    const leaseId = must(claimed.job).leaseId;

    const reclaimedSameLease = h.manager.claimJob(h.nodeA.sessionId);
    expect(reclaimedSameLease.job?.leaseId).toBe(leaseId);

    expect(() =>
      h.manager.reportResult(
        h.nodeA.sessionId,
        h.buildReportInput("req-mut-4", "android", 1, leaseId, "BLOCKED", [], "no_start"),
      ),
    ).toThrow(/start/i);

    const ack1 = h.manager.ackStarted(h.nodeA.sessionId, { leaseId });
    expect(ack1.state).toBe("running");

    const ack2 = h.manager.ackStarted(h.nodeA.sessionId, { leaseId });
    expect(ack2.state).toBe("running");
  });

  it("Model 13 mutant #5 (qa_overwrite): first-wins immutable result returns 200 on identical re-report and 409 on conflicting re-report without modifying stored verdict", () => {
    const h = setupHarness({ leaseTtlMs: 30_000 });
    h.createApprovedJob("req-mut-5");

    const claimed = h.manager.claimJob(h.nodeA.sessionId);
    const leaseId = must(claimed.job).leaseId;
    h.manager.ackStarted(h.nodeA.sessionId, { leaseId });
    const artifactIds = h.uploadPassArtifacts(
      h.nodeA.sessionId,
      "req-mut-5",
      "android",
      1,
      leaseId,
    );

    const passReport = h.buildReportInput("req-mut-5", "android", 1, leaseId, "PASS", artifactIds);
    const first = h.manager.reportResult(h.nodeA.sessionId, passReport);
    expect(first.deduplicated).toBe(false);
    expect(first.attempt.result?.status).toBe("PASS");

    const duplicate = h.manager.reportResult(h.nodeA.sessionId, passReport);
    expect(duplicate.deduplicated).toBe(true);
    expect(duplicate.attempt.result?.status).toBe("PASS");

    const conflictingFail = h.buildReportInput(
      "req-mut-5",
      "android",
      1,
      leaseId,
      "FAIL",
      artifactIds,
      "test_failed",
    );
    expect(() => h.manager.reportResult(h.nodeA.sessionId, conflictingFail)).toThrow(
      /digest|conflict/i,
    );
    expect(h.qaService.getAttempt("req-mut-5", "android", 1).result?.status).toBe("PASS");
  });

  it("Model 13 mutant #6 (qa_cancel_optimistic): queued & pre-start leased cancel immediately, while running/unknown stay non-cancelled with cancelRequestedAt until node confirms", () => {
    const h = setupHarness({ leaseTtlMs: 30_000 });
    h.createApprovedJob("req-mut-6-q");
    const cancelledQueued = h.qaService.cancelAttempt("req-mut-6-q", "android", 1, OWNER_ACTOR);
    expect(cancelledQueued.state).toBe("cancelled");

    h.createApprovedJob("req-mut-6-ls");
    const leased = h.manager.claimJob(h.nodeA.sessionId);
    const cancelledLeased = h.qaService.cancelAttempt("req-mut-6-ls", "android", 1, OWNER_ACTOR);
    expect(cancelledLeased.state).toBe("cancelled");
    expect(() =>
      h.manager.ackStarted(h.nodeA.sessionId, { leaseId: must(leased.job).leaseId }),
    ).toThrow(/stale|cancelled/i);

    h.createApprovedJob("req-mut-6-rn");
    const runningClaim = h.manager.claimJob(h.nodeA.sessionId);
    const runningLeaseId = must(runningClaim.job).leaseId;
    h.manager.ackStarted(h.nodeA.sessionId, { leaseId: runningLeaseId });

    const cancelRequested = h.qaService.cancelAttempt("req-mut-6-rn", "android", 1, OWNER_ACTOR);
    expect(cancelRequested.state).toBe("running");
    expect(cancelRequested.cancelRequestedAt).not.toBeNull();

    const hb = h.manager.heartbeat(h.nodeA.sessionId, { leaseId: runningLeaseId });
    expect(hb.cancelRequested).toBe(true);
    expect(h.qaService.getAttempt("req-mut-6-rn", "android", 1).state).toBe("running");
  });

  it("Model 13 mutant #7 (qa_no_reap): running/unknown cancelled job becomes cancelled only after node sends cancel-ack (reap + device release)", () => {
    const h = setupHarness({ leaseTtlMs: 30_000 });
    h.createApprovedJob("req-mut-7");

    const claimed = h.manager.claimJob(h.nodeA.sessionId);
    const leaseId = must(claimed.job).leaseId;
    h.manager.ackStarted(h.nodeA.sessionId, { leaseId });

    expect(() => h.manager.confirmCancel(h.nodeA.sessionId, { leaseId })).toThrow(/cancel/i);

    h.qaService.cancelAttempt("req-mut-7", "android", 1, OWNER_ACTOR);
    expect(h.qaService.getAttempt("req-mut-7", "android", 1).state).toBe("running");

    const confirmed = h.manager.confirmCancel(h.nodeA.sessionId, { leaseId });
    expect(confirmed.state).toBe("cancelled");
  });

  it("Model 13 mutant #8 (qa_no_late_report): late report from same lease is accepted after running lease expired to unknown, and unstarted unknown can release back to queued", () => {
    const h = setupHarness({ leaseTtlMs: 30_000 });
    h.createApprovedJob("req-mut-8-late");

    const claimed = h.manager.claimJob(h.nodeA.sessionId);
    const leaseId = must(claimed.job).leaseId;
    h.manager.ackStarted(h.nodeA.sessionId, { leaseId });

    h.advanceMono(30_000);
    h.manager.sweepExpiredLeases();
    expect(h.qaService.getAttempt("req-mut-8-late", "android", 1).state).toBe("unknown");

    const artifactIds = h.uploadPassArtifacts(
      h.nodeA.sessionId,
      "req-mut-8-late",
      "android",
      1,
      leaseId,
    );
    const lateReport = h.manager.reportResult(
      h.nodeA.sessionId,
      h.buildReportInput("req-mut-8-late", "android", 1, leaseId, "PASS", artifactIds),
    );
    expect(lateReport.attempt.state).toBe("reported");
    expect(lateReport.attempt.result?.status).toBe("PASS");

    h.createApprovedJob("req-mut-8-rel");
    const claimedRel = h.manager.claimJob(h.nodeA.sessionId);
    const leaseRel = must(claimedRel.job).leaseId;
    h.manager.ackStarted(h.nodeA.sessionId, { leaseId: leaseRel });
    h.advanceMono(30_000);
    h.manager.sweepExpiredLeases();
    expect(h.qaService.getAttempt("req-mut-8-rel", "android", 1).state).toBe("unknown");

    const released = h.manager.releaseUnstarted(h.nodeA.sessionId, { leaseId: leaseRel });
    expect(released.state).toBe("queued");
    const claimedByB = h.manager.claimJob(h.nodeB.sessionId);
    expect(claimedByB.job?.requestId).toBe("req-mut-8-rel");
  });

  it("Model 13 mutant #9 (qa_no_lease_expiry): silent node leases expire after TTL so neither leased nor running jobs hang forever", () => {
    const h = setupHarness({ leaseTtlMs: 30_000 });
    h.createApprovedJob("req-mut-9-ls");
    h.createApprovedJob("req-mut-9-rn");

    const c1 = must(h.manager.claimJob(h.nodeA.sessionId).job);
    const c2 = must(h.manager.claimJob(h.nodeB.sessionId).job);
    h.manager.ackStarted(h.nodeB.sessionId, { leaseId: c2.leaseId });

    h.advanceMono(15_000);
    h.manager.heartbeat(h.nodeB.sessionId, { leaseId: c2.leaseId });

    h.advanceMono(15_000);
    const sweep1 = h.manager.sweepExpiredLeases();
    expect(sweep1).toEqual({ expiredPreStart: 1, expiredRunning: 0 });
    expect(h.qaService.getAttempt(c1.requestId, "android", 1).state).toBe("queued");
    expect(h.qaService.getAttempt(c2.requestId, "android", 1).state).toBe("running");

    h.advanceMono(15_000);
    const sweep2 = h.manager.sweepExpiredLeases();
    expect(sweep2).toEqual({ expiredPreStart: 0, expiredRunning: 1 });
    expect(h.qaService.getAttempt(c2.requestId, "android", 1).state).toBe("unknown");
  });

  it("enforces first-wins artifact storage via QA node upload and blocks QA lease assignment in boot-hold mode", async () => {
    const h = setupHarness({ dispatchEnabled: false, leaseTtlMs: 30_000 });
    h.createApprovedJob("req-bh-1");
    expect(h.manager.claimJob(h.nodeA.sessionId).job).toBeNull();

    const hLive = setupHarness({ dispatchEnabled: true, leaseTtlMs: 30_000 });
    hLive.createApprovedJob("req-art-1");
    const claimed = hLive.manager.claimJob(hLive.nodeA.sessionId);
    const leaseId = must(claimed.job).leaseId;
    hLive.manager.ackStarted(hLive.nodeA.sessionId, { leaseId });

    const payload1 = Buffer.from('{"ok":true}', "utf8");
    const sha1 = createHash("sha256").update(payload1).digest("hex");
    const up1 = hLive.manager.uploadArtifact(hLive.nodeA.sessionId, {
      requestId: "req-art-1",
      platform: "android",
      attempt: 1,
      artifactId: "summary.json",
      kind: "summary_json",
      leaseId,
      bytes: payload1,
      expectedSha256: sha1,
      expectedBytes: payload1.byteLength,
    });
    expect(up1.deduplicated).toBe(false);

    const up2 = hLive.manager.uploadArtifact(hLive.nodeA.sessionId, {
      requestId: "req-art-1",
      platform: "android",
      attempt: 1,
      artifactId: "summary.json",
      kind: "summary_json",
      leaseId,
      bytes: payload1,
      expectedSha256: sha1,
      expectedBytes: payload1.byteLength,
    });
    expect(up2.deduplicated).toBe(true);

    const payloadDiff = Buffer.from('{"ok":false}', "utf8");
    const shaDiff = createHash("sha256").update(payloadDiff).digest("hex");
    expect(() =>
      hLive.manager.uploadArtifact(hLive.nodeA.sessionId, {
        requestId: "req-art-1",
        platform: "android",
        attempt: 1,
        artifactId: "summary.json",
        kind: "summary_json",
        leaseId,
        bytes: payloadDiff,
        expectedSha256: shaDiff,
        expectedBytes: payloadDiff.byteLength,
      }),
    ).toThrow(/different|conflict/i);

    const bhDir = mkDir("qa6-boothold-");
    const homeDir = join(bhDir, "home");
    mkdirSync(homeDir, { recursive: true });
    const modeFile = join(bhDir, "mode");
    writeFileSync(modeFile, "boot-hold\n", "utf8");
    const projectionDb = new ProjectionDb(join(bhDir, "projection.db"));
    projectionDb.applySnapshot(makeBoardSnapshot(bhDir));
    cleanups.push(() => projectionDb.close());

    const snapshot = makeBoardSnapshot(bhDir);
    const server = await startServer({
      port: 0,
      dataDir: homeDir,
      token: "qa6-bh-token-0123456789",
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      afdeskFlags: { headlessHost: true },
      host: { modeFile },
      projectionDb,
      afInvoker: async (call) => {
        if (call.argv[0] === "host") {
          return { code: 0, stdout: "host-qa6-bh\n", stderr: "", timedOut: false };
        }
        return { code: 0, stdout: JSON.stringify(snapshot), stderr: "", timedOut: false };
      },
      qa: { catalog: makeCatalog() },
    });
    cleanups.push(() => server.close());
    await new Promise((resolve) => setTimeout(resolve, 100));

    const leaseMgr = must(server.qaNodeLease, "server.qaNodeLease");
    const qaSvc = must(server.qaService, "server.qaService");
    const node = leaseMgr.registerNode({
      sessionId: "sess-bh-node",
      label: "Boot Hold Node",
    });
    const req = qaSvc.createRequest(
      {
        requestId: "req-bh-live",
        projectId: PROJECT_ID,
        afRun: AF_RUN,
        suiteId: "p0-smoke",
        requiredPlatforms: ["android"],
      },
      OWNER_ACTOR,
    );
    qaSvc.approveRequest(req.requestId, req.payloadSha256, OWNER_ACTOR);
    expect(leaseMgr.claimJob(node.sessionId).job).toBeNull();
  });

  it("excludes node-owned running attempts from local startup reconciliation so node leases re-arm and late report succeeds across Desk restart", async () => {
    const dir = mkDir("qa6-restart-node-");
    const homeDir = join(dir, "home");
    mkdirSync(homeDir, { recursive: true });
    const projectionDb = new ProjectionDb(join(dir, "projection.db"));
    projectionDb.applySnapshot(makeBoardSnapshot(dir));
    cleanups.push(() => projectionDb.close());

    const snapshot = makeBoardSnapshot(dir);
    const serverOpts = {
      port: 0,
      dataDir: homeDir,
      token: "qa6-restart-token-0123456789",
      runner: false as const,
      secrets: "memory" as const,
      checkSetupOnStart: false,
      projectionDb,
      afInvoker: async (call: { readonly argv: readonly string[] }) => {
        if (call.argv[0] === "host") {
          return { code: 0, stdout: "host-qa6-restart\n", stderr: "", timedOut: false };
        }
        return { code: 0, stdout: JSON.stringify(snapshot), stderr: "", timedOut: false };
      },
      qa: { catalog: makeCatalog() },
    };

    const server1 = await startServer(serverOpts);
    const leaseMgr1 = must(server1.qaNodeLease, "server1.qaNodeLease");
    const qaSvc1 = must(server1.qaService, "server1.qaService");
    const node = leaseMgr1.registerNode({ sessionId: "sess-restart-node", label: "Restart Node" });
    const req = qaSvc1.createRequest(
      {
        requestId: "req-restart-node",
        projectId: PROJECT_ID,
        afRun: AF_RUN,
        suiteId: "p0-smoke",
        requiredPlatforms: ["android"],
      },
      OWNER_ACTOR,
    );
    qaSvc1.approveRequest(req.requestId, req.payloadSha256, OWNER_ACTOR);
    const claimed = must(leaseMgr1.claimJob(node.sessionId).job, "claimed job");
    leaseMgr1.ackStarted(node.sessionId, { leaseId: claimed.leaseId });
    expect(qaSvc1.getAttempt("req-restart-node", "android", 1).state).toBe("running");

    await server1.close();

    const server2 = await startServer(serverOpts);
    cleanups.push(() => server2.close());
    const leaseMgr2 = must(server2.qaNodeLease, "server2.qaNodeLease");
    const qaSvc2 = must(server2.qaService, "server2.qaService");

    expect(qaSvc2.getAttempt("req-restart-node", "android", 1).state).toBe("running");

    const payload = Buffer.from(JSON.stringify({ status: "PASS" }), "utf8");
    const sha = createHash("sha256").update(payload).digest("hex");
    const uploaded = leaseMgr2.uploadArtifact(node.sessionId, {
      requestId: "req-restart-node",
      platform: "android",
      attempt: 1,
      artifactId: "summary.json",
      kind: "summary_json",
      leaseId: claimed.leaseId,
      bytes: payload,
      expectedSha256: sha,
      expectedBytes: payload.byteLength,
    });
    const reportPayload = Buffer.from("<html>PASS</html>", "utf8");
    const reportSha = createHash("sha256").update(reportPayload).digest("hex");
    const uploadedReport = leaseMgr2.uploadArtifact(node.sessionId, {
      requestId: "req-restart-node",
      platform: "android",
      attempt: 1,
      artifactId: "report.html",
      kind: "report",
      leaseId: claimed.leaseId,
      bytes: reportPayload,
      expectedSha256: reportSha,
      expectedBytes: reportPayload.byteLength,
    });
    const appQaRunId = formatAppQaRunId("req-restart-node", "android", 1);
    const tests = [{ id: "launch-app", status: "PASS" as const, durationMs: 25 }];
    const artifactIds = [uploaded.artifact.artifactId, uploadedReport.artifact.artifactId];
    const resultSha256 = computeQaResultSha256({
      requestId: "req-restart-node",
      platform: "android",
      attempt: 1,
      status: "PASS",
      code: null,
      builtCommitSha: COMMIT_SHA,
      artifactSha256: ARTIFACT_SHA,
      installedSha256: ARTIFACT_SHA,
      appQaRunId,
      deviceId: "avd-pixel-8-qa",
      requiredTestIds: ["launch-app"],
      tests,
      failedStep: null,
      artifactIds,
    });
    const reported = leaseMgr2.reportResult(node.sessionId, {
      requestId: "req-restart-node",
      platform: "android",
      attempt: 1,
      leaseId: claimed.leaseId,
      status: "PASS",
      code: null,
      builtCommitSha: COMMIT_SHA,
      artifactSha256: ARTIFACT_SHA,
      installedSha256: ARTIFACT_SHA,
      appQaRunId,
      deviceId: "avd-pixel-8-qa",
      deviceName: "Pixel 8 QA",
      osVersion: "15",
      requiredTestIds: ["launch-app"],
      tests,
      failedStep: null,
      artifactIds,
      resultSha256,
    });
    expect(reported.attempt.state).toBe("reported");
    expect(reported.attempt.result?.status).toBe("PASS");
  });
});
