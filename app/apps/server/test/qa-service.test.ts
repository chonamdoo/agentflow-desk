import { createHash } from "node:crypto";
import {
  appendFileSync,
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { QaRequest } from "@codeden/contracts";
import { Hono } from "hono";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ProjectionDb } from "../src/af/projection-db";
import type { AfCall } from "../src/af/routes-table";
import { openDatabase } from "../src/db/client";
import { EventStore } from "../src/events/store";
import { setRequestMobileSession } from "../src/network/ingress";
import { PushDispatcher } from "../src/push/push-dispatcher";
import type { ApprovalPush } from "../src/push/push-message";
import type { PushSender, PushSendOutcome } from "../src/push/push-sender";
import { PushTokenStore } from "../src/push/push-store";
import {
  buildAppQaRunArgs,
  createAppQaCliExecutor,
  formatAppQaRunId,
  PINNED_APP_QA_SHA,
  parseAppQaRunSummary,
  QaArtifactStore,
  type QaP0ExecutionHandle,
  type QaP0Executor,
  QaP0LocalRunner,
  QaService,
  type QaSuiteCatalog,
  verifyQaReportBinding,
} from "../src/qa";
import { createQaRoutes } from "../src/routes/qa";
import { startServer } from "../src/server";

const COMMIT_PR = "c".repeat(40);
const COMMIT_OTHER = "d".repeat(40);
const ARTIFACT_SHA = "3".repeat(64);
const MISMATCH_SHA = "4".repeat(64);
const PROJECT_ID = "proj-mobile";
const AF_RUN = "run-0197-qa";
const AF_RUN_NO_PR = "run-0197-no-pr";

function sha256(buf: Buffer | string): string {
  return createHash("sha256").update(buf).digest("hex");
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
          requiredTestIds: ["launch-app", "home-visible"],
        },
        ios: {
          appId: "com.agentflow.mobile.ios",
          deviceId: "sim-iphone-16-qa",
          deviceName: "iPhone 16 QA",
          requiredTestIds: ["launch-app", "home-visible"],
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
              origin: "card:qa-1",
              request_id: "af-req-1",
              attempt: { task: "t1", n: 1 },
              waiting_on: "none",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              card_state: "WORKING",
              worktree: join(dir, "wt-qa-1"),
            },
            {
              run: AF_RUN_NO_PR,
              desired: "live" as const,
              intent_pending: false,
              origin: "card:qa-2",
              request_id: "af-req-2",
              attempt: { task: "t1", n: 1 },
              waiting_on: "none",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              card_state: "WORKING",
              worktree: join(dir, "wt-qa-2"),
            },
          ],
          cards: [
            {
              key: "card:qa-1",
              origin: "card:qa-1",
              title: "QA Card",
              provider: "codex",
              host: "local",
              request_id: "af-req-1",
              run: AF_RUN,
              card_state: "WORKING",
            },
            {
              key: "card:qa-2",
              origin: "card:qa-2",
              title: "No PR Card",
              provider: "codex",
              host: "local",
              request_id: "af-req-2",
              run: AF_RUN_NO_PR,
              card_state: "WORKING",
            },
          ],
          prs: [
            {
              run: AF_RUN,
              sha: COMMIT_PR,
              url: "https://example.test/pr/135",
              merged: false,
            },
          ],
        },
      },
    ],
  };
}

function seedProjectionDb(dir: string): ProjectionDb {
  const pdb = new ProjectionDb(join(dir, "projection.db"));
  pdb.applySnapshot(makeBoardSnapshot(dir));
  return pdb;
}

class RecordingPushSender implements PushSender {
  readonly sent: Array<{ token: string; push: ApprovalPush }> = [];
  constructor(
    readonly platform: "apns" | "fcm",
    private readonly outcome: PushSendOutcome = "sent",
  ) {}
  async send(token: string, push: ApprovalPush): Promise<PushSendOutcome> {
    this.sent.push({ token, push });
    return this.outcome;
  }
}

describe("QA service, routes, P0-b local runner, and qa.result push (§8.1-§8.9)", () => {
  const tempDirs: string[] = [];
  const cleanups: Array<() => void> = [];

  afterEach(() => {
    for (const fn of cleanups.splice(0).reverse()) fn();
    for (const dir of tempDirs.splice(0)) rmSync(dir, { recursive: true, force: true });
  });

  function setupHarness(opts?: {
    dispatchEnabled?: boolean;
    executor?: QaP0Executor;
    reapProcessGroup?: (pgid: number) => void;
    existingDir?: string;
  }) {
    const dir = opts?.existingDir ?? mkdtempSync(join(tmpdir(), "qa-service-"));
    if (!opts?.existingDir) tempDirs.push(dir);
    const dbPath = join(dir, "agentflow.db");
    const artifactRootDir = join(dir, "qa-evidence");
    const journalDir = join(dir, "qa-journal");
    mkdirSync(artifactRootDir, { recursive: true });
    mkdirSync(journalDir, { recursive: true });

    const database = openDatabase(dbPath);
    const projectionDb = opts?.existingDir
      ? new ProjectionDb(join(dir, "projection.db"))
      : seedProjectionDb(dir);
    const eventStore = new EventStore(database.db);
    const artifactStore = new QaArtifactStore({
      db: database.db,
      artifactRootDir,
      getFreeBytes: () => 10 * 1024 * 1024 * 1024,
    });

    let dispatchEnabled = opts?.dispatchEnabled ?? true;
    const dispatched: Array<{ requestId: string; platform: "android" | "ios"; attempt: number }> =
      [];

    let runner: QaP0LocalRunner | undefined;
    const service = new QaService({
      db: database.db,
      artifactStore,
      getProjectionDb: () => projectionDb,
      catalog: makeCatalog(),
      eventStore,
      dispatchEnabled: () => dispatchEnabled,
      onDispatchRequested: (target) => {
        dispatched.push(target);
        runner?.enqueue(target);
      },
      onCancelRunning: (target) => {
        void runner?.cancelRunning(target);
      },
    });

    if (opts?.executor) {
      runner = new QaP0LocalRunner({
        service,
        artifactStore,
        journalDir,
        executor: opts.executor,
        reapProcessGroup: opts.reapProcessGroup,
      });
    }

    const app = new Hono().route(
      "/api/qa",
      createQaRoutes({
        service,
        artifactStore,
        resolveActor: () => ({ kind: "desktop_owner", id: "local-human" }),
      }),
    );

    cleanups.push(() => {
      runner?.stop();
      projectionDb.close();
      database.close();
    });

    return {
      dir,
      dbPath,
      artifactRootDir,
      journalDir,
      database,
      projectionDb,
      eventStore,
      artifactStore,
      service,
      runner,
      app,
      dispatched,
      setDispatchEnabled: (value: boolean) => {
        dispatchEnabled = value;
      },
    };
  }

  it("derives commitSha strictly from af projection prs[].sha, enforces request_id idempotency, and rejects runs without PR", async () => {
    const { app, service } = setupHarness();

    const noPrRes = await app.request("/api/qa/requests", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        requestId: "req-no-pr",
        projectId: PROJECT_ID,
        afRun: AF_RUN_NO_PR,
        suiteId: "p0-smoke",
        requiredPlatforms: ["android"],
      }),
    });
    expect(noPrRes.status).toBe(409);
    const noPrBody = (await noPrRes.json()) as { error: { code: string } };
    expect(noPrBody.error.code).toBe("pr_commit_missing");

    const createRes = await app.request("/api/qa/requests", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        requestId: "req-idem-1",
        projectId: PROJECT_ID,
        afRun: AF_RUN,
        suiteId: "p0-smoke",
        requiredPlatforms: ["android", "ios"],
        commitSha: COMMIT_OTHER,
      }),
    });
    expect(createRes.status).toBe(200);
    const created = (await createRes.json()) as QaRequest;
    expect(created.commitSha).toBe(COMMIT_PR);
    expect(created.state).toBe("draft");
    expect(created.cardKey).toBe("card:qa-1");
    expect(created.afRequestId).toBe("af-req-1");
    expect(created.isAfRunDone).toBe(false);

    const replayRes = await app.request("/api/qa/requests", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        requestId: "req-idem-1",
        projectId: PROJECT_ID,
        afRun: AF_RUN,
        suiteId: "p0-smoke",
        requiredPlatforms: ["ios", "android"],
      }),
    });
    expect(replayRes.status).toBe(200);
    const replayed = (await replayRes.json()) as QaRequest;
    expect(replayed.payloadSha256).toBe(created.payloadSha256);

    const conflictRes = await app.request("/api/qa/requests", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        requestId: "req-idem-1",
        projectId: PROJECT_ID,
        afRun: AF_RUN,
        suiteId: "p0-smoke",
        requiredPlatforms: ["android"],
      }),
    });
    expect(conflictRes.status).toBe(409);

    const botDraft = service.createRequest(
      {
        requestId: "req-bot-draft",
        projectId: PROJECT_ID,
        afRun: AF_RUN,
        suiteId: "p0-smoke",
        requiredPlatforms: ["android"],
      },
      { kind: "bot", id: "pm-bot-1" },
    );
    expect(botDraft.state).toBe("draft");
    expect(() =>
      service.approveRequest(botDraft.requestId, botDraft.payloadSha256, {
        kind: "bot",
        id: "pm-bot-1",
      }),
    ).toThrow(/Only human owners/);
  });

  it("makes double approve idempotent (equals 1 approve), rejects payload hash mismatch, and honors boot-hold dispatch gate", async () => {
    const { app, dispatched, setDispatchEnabled, service } = setupHarness({
      dispatchEnabled: false,
    });

    const createRes = await app.request("/api/qa/requests", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        requestId: "req-double-approve",
        projectId: PROJECT_ID,
        afRun: AF_RUN,
        suiteId: "p0-smoke",
        requiredPlatforms: ["android", "ios"],
      }),
    });
    const created = (await createRes.json()) as QaRequest;

    const badHashRes = await app.request(`/api/qa/requests/${created.requestId}/approve`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ expectedPayloadSha256: "f".repeat(64) }),
    });
    expect(badHashRes.status).toBe(409);
    const badHashBody = (await badHashRes.json()) as { error: { code: string } };
    expect(badHashBody.error.code).toBe("payload_mismatch");

    const firstApprove = await app.request(`/api/qa/requests/${created.requestId}/approve`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ expectedPayloadSha256: created.payloadSha256 }),
    });
    expect(firstApprove.status).toBe(200);
    const approved1 = (await firstApprove.json()) as QaRequest;
    expect(approved1.state).toBe("approved");
    expect(approved1.attempts).toHaveLength(2);
    expect(approved1.attempts.every((a) => a.attempt === 1 && a.state === "queued")).toBe(true);
    expect(dispatched).toHaveLength(0);

    const secondApprove = await app.request(`/api/qa/requests/${created.requestId}/approve`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ expectedPayloadSha256: created.payloadSha256 }),
    });
    expect(secondApprove.status).toBe(200);
    const approved2 = (await secondApprove.json()) as QaRequest;
    expect(approved2.attempts).toHaveLength(2);
    expect(approved2.approvedAt).toBe(approved1.approvedAt);
    expect(dispatched).toHaveLength(0);

    setDispatchEnabled(true);
    const queuedCount = service.drainQueuedDispatch();
    expect(queuedCount).toBe(2);
    expect(dispatched).toHaveLength(2);
  });

  it("denies mobile:readonly and qa:node scopes with 403 on approve/create/cancel/rerun while allowing mobile:standard", async () => {
    const { service, artifactStore } = setupHarness();
    const app = new Hono().route(
      "/api/qa",
      createQaRoutes({
        service,
        artifactStore,
      }),
    );

    const draft = service.createRequest(
      {
        requestId: "req-scope-1",
        projectId: PROJECT_ID,
        afRun: AF_RUN,
        suiteId: "p0-smoke",
        requiredPlatforms: ["android"],
      },
      { kind: "desktop_owner", id: "local-human" },
    );

    const makeScopedRequest = (
      path: string,
      method: string,
      scope: "mobile:readonly" | "mobile:standard" | "qa:node",
      body?: unknown,
    ) => {
      const req = new Request(`http://localhost${path}`, {
        method,
        headers: body ? { "content-type": "application/json" } : undefined,
        body: body ? JSON.stringify(body) : undefined,
      });
      setRequestMobileSession(req, { id: `sess-${scope}`, scope });
      return app.fetch(req);
    };

    const unauthRes = await app.request("/api/qa/requests");
    expect(unauthRes.status).toBe(401);

    const roRead = await makeScopedRequest("/api/qa/requests", "GET", "mobile:readonly");
    expect(roRead.status).toBe(200);

    const roCreate = await makeScopedRequest("/api/qa/requests", "POST", "mobile:readonly", {
      requestId: "req-ro-create",
      projectId: PROJECT_ID,
      afRun: AF_RUN,
      suiteId: "p0-smoke",
      requiredPlatforms: ["android"],
    });
    expect(roCreate.status).toBe(403);
    expect(((await roCreate.json()) as { error: { code: string } }).error.code).toBe(
      "mobile_scope_denied",
    );

    const roApprove = await makeScopedRequest(
      `/api/qa/requests/${draft.requestId}/approve`,
      "POST",
      "mobile:readonly",
      { expectedPayloadSha256: draft.payloadSha256 },
    );
    expect(roApprove.status).toBe(403);
    expect(((await roApprove.json()) as { error: { code: string } }).error.code).toBe(
      "mobile_scope_denied",
    );

    const qaNodeRead = await makeScopedRequest("/api/qa/requests", "GET", "qa:node");
    expect(qaNodeRead.status).toBe(403);

    const stdApprove = await makeScopedRequest(
      `/api/qa/requests/${draft.requestId}/approve`,
      "POST",
      "mobile:standard",
      { expectedPayloadSha256: draft.payloadSha256 },
    );
    expect(stdApprove.status).toBe(200);

    const roCancel = await makeScopedRequest(
      `/api/qa/requests/${draft.requestId}/jobs/android/1/cancel`,
      "POST",
      "mobile:readonly",
      {},
    );
    expect(roCancel.status).toBe(403);

    const roRerun = await makeScopedRequest(
      `/api/qa/requests/${draft.requestId}/jobs/android/rerun`,
      "POST",
      "mobile:readonly",
      {},
    );
    expect(roRerun.status).toBe(403);
  });

  it("handles queued cancel immediately, delays running cancel until child is reaped, and preserves immutable attempts on rerun", async () => {
    let releaseCancel!: () => void;
    let cancelCalled = false;
    let runningStarted!: () => void;
    const runningReady = new Promise<void>((resolve) => {
      runningStarted = resolve;
    });

    const executor: QaP0Executor = {
      start: () => {
        runningStarted();
        return {
          pid: 42424,
          pgid: 42424,
          cancel: async () => {
            cancelCalled = true;
            await new Promise<void>((resolve) => {
              releaseCancel = resolve;
            });
          },
          result: new Promise(() => {}),
        };
      },
    };
    const reapedPgids: number[] = [];
    const { app, service } = setupHarness({
      executor,
      reapProcessGroup: (pgid) => {
        reapedPgids.push(pgid);
      },
    });

    const draft = service.createRequest(
      {
        requestId: "req-cancel-1",
        projectId: PROJECT_ID,
        afRun: AF_RUN,
        suiteId: "p0-smoke",
        requiredPlatforms: ["android", "ios"],
      },
      { kind: "desktop_owner", id: "local-human" },
    );
    service.approveRequest(draft.requestId, draft.payloadSha256, {
      kind: "desktop_owner",
      id: "local-human",
    });

    await runningReady;

    const cancelQueued = await app.request(
      `/api/qa/requests/${draft.requestId}/jobs/ios/1/cancel`,
      { method: "POST", body: "{}" },
    );
    expect(cancelQueued.status).toBe(200);
    const iosCancelled = (await cancelQueued.json()) as { state: string };
    expect(iosCancelled.state).toBe("cancelled");

    const cancelRunning = await app.request(
      `/api/qa/requests/${draft.requestId}/jobs/android/1/cancel`,
      { method: "POST", body: "{}" },
    );
    expect(cancelRunning.status).toBe(200);
    const androidStopping = (await cancelRunning.json()) as {
      state: string;
      cancelRequestedAt: string | null;
    };
    expect(androidStopping.state).toBe("running");
    expect(androidStopping.cancelRequestedAt).not.toBeNull();
    expect(cancelCalled).toBe(true);

    releaseCancel();
    await vi.waitFor(() => {
      const attempt = service.getAttempt(draft.requestId, "android", 1);
      expect(attempt.state).toBe("cancelled");
    });
    expect(reapedPgids).toContain(42424);

    const rerunRes = await app.request(`/api/qa/requests/${draft.requestId}/jobs/ios/rerun`, {
      method: "POST",
      body: "{}",
    });
    expect(rerunRes.status).toBe(200);
    const attempt2 = (await rerunRes.json()) as { attempt: number; state: string; cause: string };
    expect(attempt2.attempt).toBe(2);
    expect(attempt2.cause).toBe("human_rerun");
    expect(service.getAttempt(draft.requestId, "ios", 1).state).toBe("cancelled");
  });

  it("reconciles unfinished P0-b journal on server restart with 0 re-executions and reaps recorded pgid", async () => {
    let execCountRun1 = 0;
    let startedResolve!: () => void;
    const startedPromise = new Promise<void>((resolve) => {
      startedResolve = resolve;
    });

    const hangingExecutor: QaP0Executor = {
      start: () => {
        execCountRun1 += 1;
        startedResolve();
        return {
          pid: 55100,
          pgid: 55100,
          cancel: () => {},
          result: new Promise(() => {}),
        };
      },
    };

    const run1 = setupHarness({
      executor: hangingExecutor,
      reapProcessGroup: () => {},
    });
    const req = run1.service.createRequest(
      {
        requestId: "req-restart-1",
        projectId: PROJECT_ID,
        afRun: AF_RUN,
        suiteId: "p0-smoke",
        requiredPlatforms: ["android"],
      },
      { kind: "desktop_owner", id: "local-human" },
    );
    run1.service.approveRequest(req.requestId, req.payloadSha256, {
      kind: "desktop_owner",
      id: "local-human",
    });

    await startedPromise;
    await vi.waitFor(() => {
      expect(run1.service.getAttempt(req.requestId, "android", 1).state).toBe("running");
    });
    expect(execCountRun1).toBe(1);

    const savedDir = run1.dir;
    run1.runner?.stop();
    run1.projectionDb.close();
    run1.database.close();

    let execCountRun2 = 0;
    const reapedOnRestart: number[] = [];
    const restartExecutor: QaP0Executor = {
      start: () => {
        execCountRun2 += 1;
        throw new Error("Runner must NOT re-execute interrupted attempt on restart");
      },
    };
    const run2 = setupHarness({
      existingDir: savedDir,
      executor: restartExecutor,
      reapProcessGroup: (pgid) => {
        reapedOnRestart.push(pgid);
      },
    });
    const reconciled = await run2.runner?.reconcileOnStartup();
    expect(reconciled).toBe(1);
    expect(execCountRun2).toBe(0);
    expect(reapedOnRestart).toEqual([55100]);

    const afterRestart = run2.service.getAttempt(req.requestId, "android", 1);
    expect(afterRestart.state).toBe("reported");
    expect(afterRestart.result?.status).toBe("BLOCKED");
    expect(afterRestart.result?.code).toBe("interrupted");

    run2.runner?.enqueue({ requestId: req.requestId, platform: "android", attempt: 1 });
    await new Promise((r) => setTimeout(r, 30));
    expect(execCountRun2).toBe(0);
  });

  it("completes a full cycle via startServer with fake runner, pins app-qa SHA, serves scoped artifacts, and records 0 write calls in <home>/af-calls.jsonl", async () => {
    const homeDir = mkdtempSync(join(tmpdir(), "qa-full-server-"));
    tempDirs.push(homeDir);
    const afCallsPath = join(homeDir, "af-calls.jsonl");
    writeFileSync(afCallsPath, "", "utf8");
    const projectionDb = seedProjectionDb(homeDir);
    const seenConfigs: Array<{ appQaSha: string; appQaRunId: string; commitSha: string }> = [];
    const summaryBytes = Buffer.from(
      JSON.stringify({
        $schema: "app-qa/summary/v2",
        kind: "smoke",
        runId: formatAppQaRunId("req-full-cycle", "android", 1),
        devices: [{ platform: "android", id: "avd-pixel-8-qa", name: "Pixel 8 QA" }],
        counts: { PASS: 2, FAIL: 0 },
        qaCounts: { PASS: 2, FAIL: 0, BLOCKED: 0, INCONCLUSIVE: 0, NOT_RUN: 0, SKIPPED: 0 },
        tests: [
          { id: "launch-app", qaStatus: "PASS", verdict: "PASS", durationMs: 900 },
          { id: "home-visible", qaStatus: "PASS", verdict: "PASS", durationMs: 400 },
        ],
      }),
      "utf8",
    );
    const reportBytes = Buffer.from("<html><body>QA Report</body></html>", "utf8");

    const fakeExecutor: QaP0Executor = {
      start: (job): QaP0ExecutionHandle => {
        seenConfigs.push({
          appQaSha: job.appQaSha,
          appQaRunId: job.appQaRunId,
          commitSha: job.commitSha,
        });
        return {
          cancel: () => {},
          result: Promise.resolve({
            status: "PASS",
            code: null,
            builtCommitSha: job.commitSha,
            artifactSha256: ARTIFACT_SHA,
            installedSha256: ARTIFACT_SHA,
            appQaRunId: job.appQaRunId,
            deviceId: "avd-pixel-8-qa",
            deviceName: "Pixel 8 QA",
            osVersion: "Android 15",
            requiredTestIds: ["launch-app", "home-visible"],
            tests: [
              { id: "launch-app", status: "PASS", durationMs: 900 },
              { id: "home-visible", status: "PASS", durationMs: 400 },
            ],
            summaryJson: summaryBytes.toString("utf8"),
            failedStep: null,
            artifacts: [
              { artifactId: "summary.json", kind: "summary_json", bytes: summaryBytes },
              { artifactId: "report.html", kind: "report", bytes: reportBytes },
            ],
          }),
        };
      },
    };

    const loggedCalls: AfCall[] = [];
    const afInvoker = async (call: AfCall) => {
      loggedCalls.push(call);
      appendFileSync(
        afCallsPath,
        `${JSON.stringify({ kind: call.kind, argv: call.argv })}\n`,
        "utf8",
      );
      if (call.argv[0] === "host") {
        return { code: 0, stdout: "test-host-id\n", stderr: "", timedOut: false };
      }
      if (call.argv[0] === "state-root") {
        return { code: 0, stdout: `${homeDir}\n`, stderr: "", timedOut: false };
      }
      return {
        code: 0,
        stdout: JSON.stringify(makeBoardSnapshot(homeDir)),
        stderr: "",
        timedOut: false,
      };
    };

    const token = "qa-test-install-token";
    const server = await startServer({
      port: 0,
      dataDir: homeDir,
      token,
      runner: false,
      checkSetupOnStart: false,
      secrets: "memory",
      github: { sync: false },
      projectionDb,
      afInvoker,
      qa: {
        executor: fakeExecutor,
        catalog: makeCatalog(),
      },
    });

    try {
      await vi.waitFor(() => {
        expect(projectionDb.getBoardMeta(PROJECT_ID)?.prs[0]?.sha).toBe(COMMIT_PR);
      });
      const callsBeforeQa = loggedCalls.length;
      const authHeaders = {
        authorization: `Bearer ${token}`,
        "content-type": "application/json",
      };

      const createRes = await fetch(`${server.url}/api/qa/requests`, {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({
          requestId: "req-full-cycle",
          projectId: PROJECT_ID,
          afRun: AF_RUN,
          suiteId: "p0-smoke",
          requiredPlatforms: ["android"],
        }),
      });
      expect(createRes.status).toBe(200);
      const created = (await createRes.json()) as QaRequest;
      expect(created.commitSha).toBe(COMMIT_PR);

      const approveRes = await fetch(`${server.url}/api/qa/requests/${created.requestId}/approve`, {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({ expectedPayloadSha256: created.payloadSha256 }),
      });
      expect(approveRes.status).toBe(200);

      await vi.waitFor(async () => {
        const latestRes = await fetch(`${server.url}/api/qa/requests/${created.requestId}`, {
          headers: { authorization: `Bearer ${token}` },
        });
        const latestReq = (await latestRes.json()) as QaRequest;
        const attempt = latestReq.attempts.find((a) => a.platform === "android" && a.attempt === 1);
        expect(attempt?.state).toBe("reported");
        expect(attempt?.result?.status).toBe("PASS");
      });

      expect(seenConfigs).toEqual([
        {
          appQaSha: PINNED_APP_QA_SHA,
          appQaRunId: formatAppQaRunId(created.requestId, "android", 1),
          commitSha: COMMIT_PR,
        },
      ]);

      const artRes = await fetch(
        `${server.url}/api/qa/requests/${created.requestId}/jobs/android/1/artifacts/report.html`,
        { headers: { authorization: `Bearer ${token}` } },
      );
      expect(artRes.status).toBe(200);
      expect(artRes.headers.get("cache-control")).toBe("private, no-store");
      expect(artRes.headers.get("x-content-type-options")).toBe("nosniff");
      expect(artRes.headers.get("x-content-sha256")).toBe(sha256(reportBytes));
      expect(await artRes.text()).toBe("<html><body>QA Report</body></html>");

      const wrongAttemptArt = await fetch(
        `${server.url}/api/qa/requests/${created.requestId}/jobs/android/2/artifacts/report.html`,
        { headers: { authorization: `Bearer ${token}` } },
      );
      expect(wrongAttemptArt.status).toBe(404);

      const qaEvents = server.store.listAfter(0).filter((e) => e.type === "qa.result");
      expect(qaEvents).toHaveLength(0);

      expect(existsSync(afCallsPath)).toBe(true);
      const rawLog = readFileSync(afCallsPath, "utf8").trim();
      const recordedEntries =
        rawLog.length === 0
          ? []
          : rawLog.split("\n").map((line) => JSON.parse(line) as { kind: string; argv: string[] });
      const writeCalls = recordedEntries.filter((entry) => entry.kind !== "read");
      expect(recordedEntries.length).toBeGreaterThanOrEqual(callsBeforeQa);
      expect(writeCalls).toEqual([]);
      expect(loggedCalls.filter((call) => call.kind !== "read")).toEqual([]);
    } finally {
      await server.close();
      projectionDb.close();
    }
  });

  it("spawns app-qa CLI with QA-0 flags (--platform, --device, --run-id, --result-json) and parses app-qa/summary/v2 RunSummary", async () => {
    const dir = mkdtempSync(join(tmpdir(), "qa-cli-exec-"));
    tempDirs.push(dir);
    const fakeBin = join(dir, "fake-app-qa.mjs");
    const argvOut = join(dir, "captured-argv.json");
    const resultJsonPath = join(dir, "result.json");
    const reportPath = join(dir, "report.html");
    writeFileSync(reportPath, "<html><body>Smoke Report</body></html>", "utf8");

    const script = `#!/usr/bin/env node
import { writeFileSync } from "node:fs";
const args = process.argv.slice(2);
writeFileSync(${JSON.stringify(argvOut)}, JSON.stringify(args), "utf8");
const resultIdx = args.indexOf("--result-json");
const runIdIdx = args.indexOf("--run-id");
const summary = {
  $schema: "app-qa/summary/v2",
  kind: "smoke",
  runId: args[runIdIdx + 1],
  startedAt: "2026-11-27T05:00:00.000Z",
  finishedAt: "2026-11-27T05:00:02.000Z",
  durationMs: 2000,
  platform: "android",
  devices: [{ platform: "android", id: "avd-agentflow-qa", name: "AgentFlow Android QA AVD" }],
  counts: { PASS: 1, FAIL: 0, ERROR: 0, INCONCLUSIVE: 0, SKIP: 0 },
  qaCounts: { PASS: 1, FAIL: 0, BLOCKED: 0, INCONCLUSIVE: 0, NOT_RUN: 0, SKIPPED: 0 },
  tests: [
    {
      id: "agentflow-launch-smoke",
      platform: "android",
      deviceId: "avd-agentflow-qa",
      deviceName: "AgentFlow Android QA AVD",
      verdict: "PASS",
      code: null,
      qaStatus: "PASS",
      reason: "",
      durationMs: 850,
      steps: [],
    },
  ],
  reportPath: "report.html",
  junitPath: null,
};
writeFileSync(args[resultIdx + 1], JSON.stringify(summary), "utf8");
`;
    writeFileSync(fakeBin, script, "utf8");
    chmodSync(fakeBin, 0o755);

    const job = {
      requestId: "req-cli-1",
      projectId: PROJECT_ID,
      afRun: AF_RUN,
      platform: "android" as const,
      attempt: 1,
      commitSha: COMMIT_PR,
      suiteId: "p0-smoke",
      suiteVersion: "p0-smoke-v1",
      appQaRunId: formatAppQaRunId("req-cli-1", "android", 1),
      appQaSha: PINNED_APP_QA_SHA,
      appId: "com.agentflow.mobile",
      deviceId: "avd-agentflow-qa",
      deviceName: "AgentFlow Android QA AVD",
      requiredTestIds: ["agentflow-launch-smoke"],
      resultJsonPath,
    };

    const expectedArgs = buildAppQaRunArgs(job, "tests/smoke/agentflow-launch.e2e.yaml");
    expect(expectedArgs).not.toContain("--app-id");
    expect(expectedArgs).not.toContain("--device-id");
    expect(expectedArgs).toEqual([
      "run",
      "tests/smoke/agentflow-launch.e2e.yaml",
      "--platform",
      "android",
      "--run-id",
      job.appQaRunId,
      "--result-json",
      resultJsonPath,
      "--device",
      "android:avd-agentflow-qa",
    ]);

    const executor = createAppQaCliExecutor({
      appQaBin: fakeBin,
      suiteFileFor: () => "tests/smoke/agentflow-launch.e2e.yaml",
      buildMetadataFor: () => ({
        builtCommitSha: COMMIT_PR,
        artifactSha256: ARTIFACT_SHA,
        installedSha256: ARTIFACT_SHA,
        osVersion: "Android 15",
      }),
    });

    const handle = executor.start(job);
    const output = await handle.result;

    const capturedArgs = JSON.parse(readFileSync(argvOut, "utf8")) as string[];
    expect(capturedArgs).toEqual(expectedArgs);
    expect(output.status).toBe("PASS");
    expect(output.appQaRunId).toBe(job.appQaRunId);
    expect(output.deviceId).toBe("avd-agentflow-qa");
    expect(output.tests).toEqual([
      { id: "agentflow-launch-smoke", status: "PASS", message: "", durationMs: 850 },
    ]);
    expect(output.artifacts.map((a) => a.artifactId).sort()).toEqual([
      "report.html",
      "summary.json",
    ]);

    const verified = verifyQaReportBinding(
      {
        requestId: job.requestId,
        platform: job.platform,
        attempt: job.attempt,
        expectedCommitSha: COMMIT_PR,
        expectedSuiteVersion: "p0-smoke-v1",
        expectedAppQaRunId: job.appQaRunId,
        catalogRequiredTestIds: ["agentflow-launch-smoke"],
        allowedDeviceIds: ["avd-agentflow-qa"],
      },
      output,
    );
    expect(verified.verdict).toBe("PASS");

    const inconclusiveParsed = parseAppQaRunSummary(
      JSON.stringify({
        $schema: "app-qa/summary/v2",
        runId: job.appQaRunId,
        qaCounts: { PASS: 0, FAIL: 0, INCONCLUSIVE: 1 },
        tests: [
          {
            id: "agentflow-launch-smoke",
            verdict: "INCONCLUSIVE",
            qaStatus: "INCONCLUSIVE",
            reason: "OCR unavailable",
            durationMs: 300,
          },
        ],
      }),
      job,
    );
    expect(inconclusiveParsed.status).toBe("BLOCKED");
  });

  it("enforces first-recorded-result-wins, rejects missing evidence with 409, and emits qa.result + push on FAIL/BLOCKED/unknown only", async () => {
    const { database, service, artifactStore, eventStore } = setupHarness({
      dispatchEnabled: false,
    });

    const apns = new RecordingPushSender("apns");
    const fcm = new RecordingPushSender("fcm");
    const pushStore = new PushTokenStore(database.client);
    pushStore.upsert({ deviceId: "dev-ios", platform: "apns", token: "ios-tok-1" });
    pushStore.upsert({ deviceId: "dev-and", platform: "fcm", token: "and-tok-1" });

    const dispatcher = new PushDispatcher({
      db: database.client,
      store: pushStore,
      senders: [apns, fcm],
      liveDeviceIds: () => new Set(["dev-ios", "dev-and"]),
    });
    const detach = dispatcher.attachEventStore(eventStore);
    cleanups.push(detach);

    const req = service.createRequest(
      {
        requestId: "req-push-1",
        projectId: PROJECT_ID,
        afRun: AF_RUN,
        suiteId: "p0-smoke",
        requiredPlatforms: ["android", "ios"],
      },
      { kind: "desktop_owner", id: "local-human" },
    );
    service.approveRequest(req.requestId, req.payloadSha256, {
      kind: "desktop_owner",
      id: "local-human",
    });

    expect(() =>
      service.reportAttemptResult({
        requestId: req.requestId,
        platform: "android",
        attempt: 1,
        status: "PASS",
        builtCommitSha: COMMIT_PR,
        artifactSha256: ARTIFACT_SHA,
        installedSha256: ARTIFACT_SHA,
        appQaRunId: formatAppQaRunId(req.requestId, "android", 1),
        deviceId: "avd-pixel-8-qa",
        deviceName: "Pixel 8 QA",
        osVersion: "Android 15",
        requiredTestIds: ["launch-app", "home-visible"],
        tests: [
          { id: "launch-app", status: "PASS" },
          { id: "home-visible", status: "PASS" },
        ],
        summaryJson: '{"status":"PASS"}',
        artifactIds: ["missing-artifact.json"],
      }),
    ).toThrow(/evidence_missing|missing/i);

    const failSummary = Buffer.from('{"status":"FAIL"}', "utf8");
    artifactStore.storeArtifact({
      requestId: req.requestId,
      platform: "android",
      attempt: 1,
      artifactId: "summary.json",
      kind: "summary_json",
      bytes: failSummary,
    });

    const failReport = service.reportAttemptResult({
      requestId: req.requestId,
      platform: "android",
      attempt: 1,
      status: "FAIL",
      builtCommitSha: COMMIT_PR,
      artifactSha256: ARTIFACT_SHA,
      installedSha256: ARTIFACT_SHA,
      appQaRunId: formatAppQaRunId(req.requestId, "android", 1),
      deviceId: "avd-pixel-8-qa",
      deviceName: "Pixel 8 QA",
      osVersion: "Android 15",
      requiredTestIds: ["launch-app", "home-visible"],
      tests: [
        { id: "launch-app", status: "PASS" },
        { id: "home-visible", status: "FAIL", message: "missing" },
      ],
      failedStep: "home-visible",
      summaryJson: failSummary.toString("utf8"),
      artifactIds: ["summary.json"],
      resultSha256: "a".repeat(64),
    });
    expect(failReport.deduplicated).toBe(false);
    expect(failReport.attempt.result?.status).toBe("FAIL");

    const sameReplay = service.reportAttemptResult({
      requestId: req.requestId,
      platform: "android",
      attempt: 1,
      status: "FAIL",
      builtCommitSha: COMMIT_PR,
      artifactSha256: ARTIFACT_SHA,
      installedSha256: ARTIFACT_SHA,
      appQaRunId: formatAppQaRunId(req.requestId, "android", 1),
      deviceId: "avd-pixel-8-qa",
      deviceName: "Pixel 8 QA",
      osVersion: "Android 15",
      requiredTestIds: ["launch-app", "home-visible"],
      tests: [
        { id: "launch-app", status: "PASS" },
        { id: "home-visible", status: "FAIL", message: "missing" },
      ],
      failedStep: "home-visible",
      summaryJson: failSummary.toString("utf8"),
      artifactIds: ["summary.json"],
      resultSha256: "a".repeat(64),
    });
    expect(sameReplay.deduplicated).toBe(true);

    expect(() =>
      service.reportAttemptResult({
        requestId: req.requestId,
        platform: "android",
        attempt: 1,
        status: "PASS",
        builtCommitSha: COMMIT_PR,
        artifactSha256: ARTIFACT_SHA,
        installedSha256: ARTIFACT_SHA,
        appQaRunId: formatAppQaRunId(req.requestId, "android", 1),
        deviceId: "avd-pixel-8-qa",
        deviceName: "Pixel 8 QA",
        osVersion: "Android 15",
        requiredTestIds: ["launch-app", "home-visible"],
        tests: [
          { id: "launch-app", status: "PASS" },
          { id: "home-visible", status: "PASS" },
        ],
        summaryJson: failSummary.toString("utf8"),
        artifactIds: ["summary.json"],
        resultSha256: "b".repeat(64),
      }),
    ).toThrow(/already recorded/);

    service.reportAttemptResult({
      requestId: req.requestId,
      platform: "ios",
      attempt: 1,
      status: "PASS",
      builtCommitSha: COMMIT_PR,
      artifactSha256: ARTIFACT_SHA,
      installedSha256: MISMATCH_SHA,
      appQaRunId: formatAppQaRunId(req.requestId, "ios", 1),
      deviceId: "sim-iphone-16-qa",
      deviceName: "iPhone 16 QA",
      osVersion: "iOS 18.2",
      requiredTestIds: ["launch-app", "home-visible"],
      tests: [
        { id: "launch-app", status: "PASS" },
        { id: "home-visible", status: "PASS" },
      ],
      artifactIds: [],
    });

    const rerunIos = service.rerunPlatform(req.requestId, "ios", {
      kind: "desktop_owner",
      id: "local-human",
    });
    service.markAttemptUnknown(req.requestId, "ios", rerunIos.attempt, "lease_expired");

    const passRerun = service.rerunPlatform(req.requestId, "android", {
      kind: "desktop_owner",
      id: "local-human",
    });
    const passSummary = Buffer.from('{"status":"PASS"}', "utf8");
    artifactStore.storeArtifact({
      requestId: req.requestId,
      platform: "android",
      attempt: passRerun.attempt,
      artifactId: "summary.json",
      kind: "summary_json",
      bytes: passSummary,
    });
    service.reportAttemptResult({
      requestId: req.requestId,
      platform: "android",
      attempt: passRerun.attempt,
      status: "PASS",
      builtCommitSha: COMMIT_PR,
      artifactSha256: ARTIFACT_SHA,
      installedSha256: ARTIFACT_SHA,
      appQaRunId: formatAppQaRunId(req.requestId, "android", passRerun.attempt),
      deviceId: "avd-pixel-8-qa",
      deviceName: "Pixel 8 QA",
      osVersion: "Android 15",
      requiredTestIds: ["launch-app", "home-visible"],
      tests: [
        { id: "launch-app", status: "PASS" },
        { id: "home-visible", status: "PASS" },
      ],
      summaryJson: passSummary.toString("utf8"),
      artifactIds: ["summary.json"],
    });

    await vi.waitFor(() => {
      expect(apns.sent).toHaveLength(3);
      expect(fcm.sent).toHaveLength(3);
    });

    const statuses = apns.sent.map((entry) => entry.push.data?.status);
    expect(statuses).toEqual(["FAIL", "BLOCKED", "unknown"]);
    expect(apns.sent[0]?.push.data).toEqual({
      kind: "qa.result",
      afRun: AF_RUN,
      requestId: req.requestId,
      platform: "android",
      status: "FAIL",
      failedStep: "home-visible",
      evidencePath: `/api/qa/requests/${req.requestId}/jobs/android/1/artifacts/summary.json`,
    });

    const qaEvents = eventStore.listAfter(0).filter((e) => e.type === "qa.result");
    expect(qaEvents).toHaveLength(3);
  });
});
