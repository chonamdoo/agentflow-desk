import {
  appendFileSync,
  chmodSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  type HealthResponse,
  type HostMode,
  HostResumeResponse,
  HostStatusResponse,
  type QaRequest,
  type Snapshot,
} from "@codeden/contracts";
import { Hono } from "hono";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ProjectionDb } from "../src/af/projection-db";
import type { AfCall } from "../src/af/routes-table";
import { openDatabase } from "../src/db/client";
import { projects, sessions } from "../src/db/schema";
import {
  BOOT_HOLD_ENABLED_STARTUP_STEPS,
  HostModeError,
  NORMAL_ONLY_STARTUP_STEPS,
  readHostMode,
  resolveStartupHostMode,
  runServerStartupPhases,
  type ServerStartupTargets,
} from "../src/host";
import { setRequestMobileSession } from "../src/network/ingress";
import type { QaP0ExecutionHandle, QaP0Executor, QaSuiteCatalog } from "../src/qa";
import { createHostRoutes } from "../src/routes/host";
import { startServer } from "../src/server";
import { SessionService } from "../src/services/sessions/session-service";

const COMMIT_SHA = "a".repeat(40);
const PROJECT_ID = "proj-host-mode";
const AF_RUN = "run-0197-host";

function makeQaCatalog(): QaSuiteCatalog {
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
              origin: "card:host-1",
              request_id: "af-req-host-1",
              attempt: { task: "t1", n: 1 },
              waiting_on: "none",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              card_state: "WORKING",
              worktree: join(dir, "wt-host-1"),
            },
          ],
          cards: [
            {
              key: "card:host-1",
              origin: "card:host-1",
              title: "Host Mode Card",
              provider: "codex",
              host: "local",
              request_id: "af-req-host-1",
              run: AF_RUN,
              card_state: "WORKING",
            },
          ],
          prs: [
            {
              run: AF_RUN,
              sha: COMMIT_SHA,
              url: "https://example.test/pr/135",
              merged: false,
            },
          ],
        },
      },
    ],
    global: { hold: null, roles: [] },
  };
}

function writeModeFile(dir: string, content: string): string {
  const modeFile = join(dir, "mode");
  writeFileSync(modeFile, content, "utf8");
  return modeFile;
}

describe("CD-3 host mode file validation and startup gate (§7.4)", () => {
  const tempDirs: string[] = [];

  afterEach(() => {
    vi.restoreAllMocks();
    for (const dir of tempDirs.splice(0)) {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  function mkDir(prefix = "host-mode-"): string {
    const dir = mkdtempSync(join(tmpdir(), prefix));
    tempDirs.push(dir);
    return dir;
  }

  it("returns normal without reading a mode file when headlessHost is false", () => {
    const missingFile = join(mkDir(), "does-not-exist");
    const resolved = resolveStartupHostMode({
      headlessHost: false,
      modeFile: missingFile,
    });
    expect(resolved).toEqual({
      mode: "normal",
      headlessHost: false,
      modeFile: null,
    });
  });

  it("refuses startup when headlessHost is true and mode file is missing, empty, invalid, unreadable, quarantine, or adopting", async () => {
    const dir = mkDir();
    const missing = join(dir, "missing-mode");
    expect(() => readHostMode(missing)).toThrow(HostModeError);
    await expect(
      startServer({
        port: 0,
        dataDir: join(dir, "home-missing"),
        token: "test-token-missing-mode",
        runner: false,
        secrets: "memory",
        afdeskFlags: { headlessHost: true },
        host: { modeFile: missing },
      }),
    ).rejects.toThrow(HostModeError);

    for (const badContent of ["", "   \n", "invalid-mode\n", "quarantine\n", "adopting\n"]) {
      const subDir = mkDir();
      const modeFile = writeModeFile(subDir, badContent);
      await expect(
        startServer({
          port: 0,
          dataDir: join(subDir, "home"),
          token: "test-token-bad-mode",
          runner: false,
          secrets: "memory",
          afdeskFlags: { headlessHost: true },
          host: { modeFile },
        }),
      ).rejects.toThrow(HostModeError);
    }

    if (process.platform !== "win32" && process.getuid?.() !== 0) {
      const unreadableDir = mkDir();
      const unreadableFile = writeModeFile(unreadableDir, "boot-hold\n");
      chmodSync(unreadableFile, 0o000);
      try {
        expect(() => readHostMode(unreadableFile)).toThrow(HostModeError);
      } finally {
        chmodSync(unreadableFile, 0o600);
      }
    }
  });

  it("allows startup only for normal and boot-hold when headlessHost is true", () => {
    const dir = mkDir();
    const bootHoldFile = writeModeFile(dir, "boot-hold\n");
    expect(resolveStartupHostMode({ headlessHost: true, modeFile: bootHoldFile }).mode).toBe(
      "boot-hold",
    );

    const normalFile = writeModeFile(mkDir(), "normal\n");
    expect(resolveStartupHostMode({ headlessHost: true, modeFile: normalFile }).mode).toBe(
      "normal",
    );
  });
});

describe("CD-3 boot-hold startup allowlist and exhaustive spy verification (§7.4)", () => {
  const EXPECTED_BOOT_HOLD_ALLOWLIST = [
    "extensionHostInit",
    "readBootEstop",
    "afStart",
    "afInboxBridge",
    "subscribeUpdateEvents",
    "afPrepareHost",
    "tailscaleRecoverPendingCleanup",
    "httpListen",
    "writeServerLock",
    "startHomeRunner",
  ] as const;

  const EXPECTED_BLOCKED_ROWS = [
    "recoverBotPlatformOnBoot",
    "markEstopMediaEffects",
    "reconcileInFlightMediaEffects",
    "reconcileUncertainMediaRuns",
    "wireBotTriggerQueueDrain",
    "imagesRefresh",
    "lifecycleStart",
    "orchestrationStart",
    "githubStart",
    "redetectorStart",
    "usageStart",
    "prObserverStart",
    "automationsStart",
    "factoryStart",
    "worktreeCleanupStart",
    "unwatchedApprovalsStart",
    "generatedImagesStart",
    "prFeedbackStart",
    "autoRetryStart",
    "checksLoopStart",
    "inboxSettlerStart",
    "botRunDriverStart",
    "updatesStart",
    "discoverBotMcpEndpoints",
    "searchBackfillStart",
    "setupStatusRefresh",
    "afRuntimeStart",
    "sandboxesReattach",
    "qaStartup",
  ] as const;

  function createRecordingTargets() {
    const called: string[] = [];
    const afInboxObservePrCalls: boolean[] = [];

    const base: ServerStartupTargets = {
      extensionHostInit: async () => {
        called.push("extensionHostInit");
      },
      readBootEstop: () => {
        called.push("readBootEstop");
        return false;
      },
      recoverBotPlatformOnBoot: () => {
        called.push("recoverBotPlatformOnBoot");
        return { estopActive: false, mediaRestoreReconcile: false };
      },
      markEstopMediaEffects: () => {
        called.push("markEstopMediaEffects");
      },
      reconcileInFlightMediaEffects: async () => {
        called.push("reconcileInFlightMediaEffects");
      },
      reconcileUncertainMediaRuns: () => {
        called.push("reconcileUncertainMediaRuns");
      },
      wireBotTriggerQueueDrain: () => {
        called.push("wireBotTriggerQueueDrain");
      },
      afStart: () => {
        called.push("afStart");
        return undefined;
      },
      imagesRefresh: () => {
        called.push("imagesRefresh");
      },
      lifecycleStart: () => {
        called.push("lifecycleStart");
      },
      orchestrationStart: () => {
        called.push("orchestrationStart");
      },
      githubStart: () => {
        called.push("githubStart");
      },
      redetectorStart: () => {
        called.push("redetectorStart");
      },
      usageStart: () => {
        called.push("usageStart");
      },
      afInboxBridge: ({ observePr }) => {
        called.push("afInboxBridge");
        afInboxObservePrCalls.push(observePr);
        if (observePr) {
          called.push("prObserverStart");
        }
      },
      automationsStart: () => {
        called.push("automationsStart");
      },
      factoryStart: () => {
        called.push("factoryStart");
      },
      worktreeCleanupStart: () => {
        called.push("worktreeCleanupStart");
      },
      unwatchedApprovalsStart: () => {
        called.push("unwatchedApprovalsStart");
      },
      generatedImagesStart: () => {
        called.push("generatedImagesStart");
      },
      prFeedbackStart: () => {
        called.push("prFeedbackStart");
      },
      autoRetryStart: () => {
        called.push("autoRetryStart");
      },
      checksLoopStart: () => {
        called.push("checksLoopStart");
      },
      inboxSettlerStart: () => {
        called.push("inboxSettlerStart");
      },
      botRunDriverStart: () => {
        called.push("botRunDriverStart");
      },
      subscribeUpdateEvents: () => {
        called.push("subscribeUpdateEvents");
      },
      updatesStart: () => {
        called.push("updatesStart");
      },
      qaStartup: async () => {
        called.push("qaStartup");
      },
      afPrepareHost: async () => {
        called.push("afPrepareHost");
      },
      tailscaleRecoverPendingCleanup: async () => {
        called.push("tailscaleRecoverPendingCleanup");
      },
      httpListen: async () => {
        called.push("httpListen");
      },
      writeServerLock: () => {
        called.push("writeServerLock");
      },
      discoverBotMcpEndpoints: () => {
        called.push("discoverBotMcpEndpoints");
      },
      searchBackfillStart: () => {
        called.push("searchBackfillStart");
      },
      setupStatusRefresh: () => {
        called.push("setupStatusRefresh");
      },
      startHomeRunner: async () => {
        called.push("startHomeRunner");
      },
      afRuntimeStart: () => {
        called.push("afRuntimeStart");
      },
      sandboxesReattach: () => {
        called.push("sandboxesReattach");
      },
    };

    const proxy = new Proxy(base, {
      get(target, prop, receiver) {
        return Reflect.get(target, prop, receiver);
      },
    });

    return { targets: proxy, called, afInboxObservePrCalls };
  }

  it("calls the EXACT §7.4 enabled allowlist in boot-hold and zero extra methods", async () => {
    const { targets, called, afInboxObservePrCalls } = createRecordingTargets();
    await runServerStartupPhases("boot-hold", targets, {
      automationsEnabled: true,
      factoryEnabled: true,
      selfUpdateEnabled: true,
      dockerBackendEnabled: true,
      checkSetupOnStart: true,
      observePrInNormal: true,
    });

    expect(new Set(called)).toEqual(new Set(EXPECTED_BOOT_HOLD_ALLOWLIST));
    expect(called).toEqual([...EXPECTED_BOOT_HOLD_ALLOWLIST]);
    expect(afInboxObservePrCalls).toEqual([false]);
    expect(new Set(BOOT_HOLD_ENABLED_STARTUP_STEPS)).toEqual(new Set(EXPECTED_BOOT_HOLD_ALLOWLIST));
  });

  for (const blockedStep of EXPECTED_BLOCKED_ROWS) {
    it(`blocks §7.4 row '${blockedStep}' in boot-hold`, async () => {
      const { targets, called } = createRecordingTargets();
      await runServerStartupPhases("boot-hold", targets, {
        automationsEnabled: true,
        factoryEnabled: true,
        selfUpdateEnabled: true,
        dockerBackendEnabled: true,
        checkSetupOnStart: true,
        observePrInNormal: true,
      });
      expect(called).not.toContain(blockedStep);
    });
  }

  it("runs normal-only steps when mode is normal", async () => {
    const { targets, called, afInboxObservePrCalls } = createRecordingTargets();
    await runServerStartupPhases("normal", targets, {
      automationsEnabled: true,
      factoryEnabled: true,
      selfUpdateEnabled: true,
      dockerBackendEnabled: true,
      checkSetupOnStart: true,
      observePrInNormal: true,
    });
    expect(afInboxObservePrCalls).toEqual([true]);
    for (const step of NORMAL_ONLY_STARTUP_STEPS) {
      if (step === "markEstopMediaEffects") continue;
      expect(called).toContain(step);
    }
    expect(called).not.toContain("readBootEstop");
  });
});

describe("CD-3 end-to-end boot-hold server behavior, queued session DB, 409 guard, and resume (§7.4)", () => {
  const tempDirs: string[] = [];
  const cleanups: Array<() => Promise<void> | void> = [];

  afterEach(async () => {
    vi.restoreAllMocks();
    for (const fn of cleanups.splice(0).reverse()) {
      await fn();
    }
    for (const dir of tempDirs.splice(0)) {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  function mkDir(prefix = "host-e2e-"): string {
    const dir = mkdtempSync(join(tmpdir(), prefix));
    tempDirs.push(dir);
    return dir;
  }

  it("boots in boot-hold with a queued session in SQLite DB and calls startQueued 0 times, 0 non-human af writes, 0 outbound fetch", async () => {
    const dir = mkDir();
    const homeDir = join(dir, "home");
    mkdirSync(homeDir, { recursive: true });
    const modeFile = writeModeFile(dir, "boot-hold\n");
    const dbPath = join(homeDir, "agentflow.db");
    const afCallsPath = join(homeDir, "af-calls.jsonl");
    const nowIso = new Date().toISOString();

    const seedDb = openDatabase(dbPath);
    seedDb.db
      .insert(projects)
      .values({
        id: "proj-queued",
        kind: "local",
        name: "Queued Project",
        slug: "queued-project",
        path: join(dir, "repo"),
        isGitRepo: true,
        defaultBranch: "main",
        createdAt: nowIso,
        updatedAt: nowIso,
      })
      .run();
    seedDb.db
      .insert(sessions)
      .values({
        id: "sess-queued-1",
        projectId: "proj-queued",
        role: "agent",
        startedBy: { kind: "user" },
        purpose: "Should not auto-start in boot-hold",
        workKey: "task:queued-1",
        scope: { projectId: "proj-queued" },
        provider: "codex",
        autonomy: "supervised",
        status: "queued",
        cwd: join(dir, "repo"),
        worktreePath: join(dir, "repo"),
        title: "Queued Before Reboot",
        startMeta: {
          workspaceMode: "repo_root",
          workspaceFallback: null,
          forced: null,
          queuedBehind: [],
          pending: { workspace: { mode: "repo_root" }, input: { text: "hello", attachments: [] } },
        },
        createdAt: nowIso,
        updatedAt: nowIso,
      })
      .run();
    seedDb.close();

    writeFileSync(afCallsPath, "", "utf8");
    const projectionDb = new ProjectionDb(join(dir, "projection.db"));
    projectionDb.applySnapshot(makeBoardSnapshot(dir));
    cleanups.push(() => projectionDb.close());

    const afInvoker = async (call: AfCall) => {
      appendFileSync(
        afCallsPath,
        `${JSON.stringify({ kind: call.kind, human: call.human ?? false, argv: call.argv })}\n`,
        "utf8",
      );
      if (call.argv[0] === "host") {
        return { code: 0, stdout: "host-test-id\n", stderr: "", timedOut: false };
      }
      if (call.argv[0] === "state-root") {
        return { code: 0, stdout: `${homeDir}\n`, stderr: "", timedOut: false };
      }
      return {
        code: 0,
        stdout: JSON.stringify(makeBoardSnapshot(dir)),
        stderr: "",
        timedOut: false,
      };
    };

    const startQueuedSpy = vi.spyOn(SessionService.prototype, "startQueued");
    const originalFetch = globalThis.fetch;
    const outboundRequests: string[] = [];
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
      const reqUrl =
        typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      if (!reqUrl.startsWith("http://127.0.0.1:")) {
        outboundRequests.push(reqUrl);
      }
      return originalFetch(input, init);
    });

    const qaStarted: string[] = [];
    const qaExecutor: QaP0Executor = {
      start: (job): QaP0ExecutionHandle => {
        qaStarted.push(`${job.requestId}:${job.platform}:${job.attempt}`);
        return {
          cancel: () => {},
          result: new Promise(() => {}),
        };
      },
    };

    const token = "boot-hold-install-token-0123456789";
    const server = await startServer({
      port: 0,
      dataDir: homeDir,
      token,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: true,
      github: { sync: true },
      afdeskFlags: {
        headlessHost: true,
        automations: true,
        factory: true,
        selfUpdate: true,
        dockerBackend: true,
      },
      afInvoker,
      projectionDb,
      host: { modeFile },
      qa: {
        catalog: makeQaCatalog(),
        executor: qaExecutor,
      },
    });
    cleanups.push(() => server.close());

    await new Promise((resolve) => setTimeout(resolve, 120));

    expect(startQueuedSpy).toHaveBeenCalledTimes(0);
    expect(outboundRequests).toEqual([]);
    fetchSpy.mockRestore();

    const lines = readFileSync(afCallsPath, "utf8")
      .split("\n")
      .filter((line) => line.trim().length > 0)
      .map((line) => JSON.parse(line) as { kind: string; human: boolean; argv: string[] });
    const nonHumanWrites = lines.filter((entry) => entry.kind === "write" && !entry.human);
    expect(nonHumanWrites).toEqual([]);

    const authHeaders = {
      authorization: `Bearer ${token}`,
      "content-type": "application/json",
    };

    const healthRes = await fetch(`${server.url}/api/health`);
    expect(healthRes.status).toBe(200);
    const health = (await healthRes.json()) as HealthResponse;
    expect(health.ok).toBe(true);
    expect(health.hostMode).toBe("boot-hold");
    expect(typeof health.instanceId).toBe("string");
    expect(health.instanceId?.length).toBeGreaterThan(0);

    const snapRes = await fetch(`${server.url}/api/snapshot`, { headers: authHeaders });
    expect(snapRes.status).toBe(200);
    const snap = (await snapRes.json()) as Snapshot;
    expect(snap.hostMode).toBe("boot-hold");

    const statusRes = await fetch(`${server.url}/api/host/status`, { headers: authHeaders });
    expect(statusRes.status).toBe(200);
    const statusBody = HostStatusResponse.parse(await statusRes.json());
    expect(statusBody).toEqual({
      mode: "boot-hold",
      headlessHost: true,
      canResume: true,
      instanceId: health.instanceId,
    });

    const startSessionRes = await fetch(`${server.url}/api/sessions`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({
        projectId: "proj-queued",
        input: { text: "start new work" },
      }),
    });
    expect(startSessionRes.status).toBe(409);
    expect(await startSessionRes.json()).toMatchObject({
      error: { code: "host_boot_hold" },
    });

    const afStartRes = await fetch(`${server.url}/api/af/start`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({
        project: PROJECT_ID,
        title: "Blocked card start",
        task: "Do not start in boot-hold",
      }),
    });
    expect(afStartRes.status).toBe(409);
    expect(await afStartRes.json()).toMatchObject({
      error: { code: "host_boot_hold" },
    });

    const botRunRes = await fetch(`${server.url}/api/bots/bot-1/runs`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ prompt: "run bot" }),
    });
    expect(botRunRes.status).toBe(409);
    expect(await botRunRes.json()).toMatchObject({
      error: { code: "host_boot_hold" },
    });

    const botMsgRes = await fetch(`${server.url}/api/bots/bot-1/messages`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ prompt: "message bot" }),
    });
    expect(botMsgRes.status).toBe(409);
    expect(await botMsgRes.json()).toMatchObject({
      error: { code: "host_boot_hold" },
    });

    const sendQueuedSessionRes = await fetch(`${server.url}/api/sessions/sess-queued-1/messages`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ input: { text: "resume existing session" } }),
    });
    expect(sendQueuedSessionRes.status).toBe(409);
    expect(await sendQueuedSessionRes.json()).toMatchObject({
      error: { code: "host_boot_hold" },
    });

    const compactSessionRes = await fetch(`${server.url}/api/sessions/sess-queued-1/compact`, {
      method: "POST",
      headers: authHeaders,
    });
    expect(compactSessionRes.status).toBe(409);
    expect(await compactSessionRes.json()).toMatchObject({
      error: { code: "host_boot_hold" },
    });

    const sendNowRes = await fetch(
      `${server.url}/api/sessions/sess-queued-1/queue/msg-1/send-now`,
      {
        method: "POST",
        headers: authHeaders,
      },
    );
    expect(sendNowRes.status).toBe(409);
    expect(await sendNowRes.json()).toMatchObject({
      error: { code: "host_boot_hold" },
    });

    const orchestratorMsgRes = await fetch(
      `${server.url}/api/orchestration/orchestrator/messages`,
      {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({ input: { text: "wake orchestrator" } }),
      },
    );
    expect(orchestratorMsgRes.status).toBe(409);
    expect(await orchestratorMsgRes.json()).toMatchObject({
      error: { code: "host_boot_hold" },
    });

    const stopSessionRes = await fetch(`${server.url}/api/sessions/sess-queued-1/stop`, {
      method: "POST",
      headers: authHeaders,
    });
    expect(stopSessionRes.status).not.toBe(409);

    const abortRes = await fetch(`${server.url}/api/af/abort-run`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ project: PROJECT_ID, run: AF_RUN }),
    });
    expect(abortRes.status).toBe(200);

    const pauseRes = await fetch(`${server.url}/api/af/pause`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ project: PROJECT_ID, run: AF_RUN }),
    });
    expect(pauseRes.status).toBe(200);

    const holdRes = await fetch(`${server.url}/api/af/hold-global`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ mode: "pause" }),
    });
    expect(holdRes.status).toBe(200);

    const createQaRes = await fetch(`${server.url}/api/qa/requests`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({
        requestId: "qa-boot-hold-1",
        projectId: PROJECT_ID,
        afRun: AF_RUN,
        suiteId: "p0-smoke",
        requiredPlatforms: ["android"],
      }),
    });
    expect(createQaRes.status).toBe(200);
    const createdQa = (await createQaRes.json()) as QaRequest;

    const approveQaRes = await fetch(`${server.url}/api/qa/requests/qa-boot-hold-1/approve`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ expectedPayloadSha256: createdQa.payloadSha256 }),
    });
    expect(approveQaRes.status).toBe(200);
    const approvedQa = (await approveQaRes.json()) as QaRequest;
    expect(approvedQa.state).toBe("approved");
    await new Promise((resolve) => setTimeout(resolve, 60));
    expect(qaStarted).toEqual([]);
  });

  it("resumes from boot-hold via injectable helper, broadcasts host.mode_changed, triggers graceful exit, and restarts into normal mode", async () => {
    const dir = mkDir();
    const homeDir = join(dir, "home");
    mkdirSync(homeDir, { recursive: true });
    const modeFile = writeModeFile(dir, "boot-hold\n");
    const token = "resume-test-install-token-0123456789";

    const helperCalls: string[] = [];
    let shutdownExitCode: number | undefined;
    let shutdownDone!: () => void;
    const shutdownPromise = new Promise<void>((resolve) => {
      shutdownDone = resolve;
    });

    const server1 = await startServer({
      port: 0,
      dataDir: homeDir,
      token,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      afdeskFlags: { headlessHost: true },
      host: {
        modeFile,
        resumeHelper: async () => {
          helperCalls.push("resume");
          writeFileSync(modeFile, "normal\n", "utf8");
        },
      },
      onShutdownRequest: (exitCode) => {
        shutdownExitCode = exitCode;
        shutdownDone();
      },
    });
    cleanups.push(() => server1.close());

    const receivedEvents: Array<{ type: string; payload: unknown }> = [];
    const unsubscribe = server1.store.subscribe((events) => {
      for (const e of events) {
        receivedEvents.push({ type: e.type, payload: e.payload });
      }
    });

    const resumeRes = await fetch(`${server1.url}/api/host/resume`, {
      method: "POST",
      headers: {
        authorization: `Bearer ${token}`,
        "content-type": "application/json",
      },
      body: JSON.stringify({}),
    });
    expect(resumeRes.status).toBe(200);
    const resumeBody = HostResumeResponse.parse(await resumeRes.json());
    expect(resumeBody).toEqual({ ok: true, mode: "normal", restarting: true });
    expect(helperCalls).toEqual(["resume"]);

    const modeChanged = receivedEvents.find((e) => e.type === "host.mode_changed");
    expect(modeChanged).toBeDefined();
    expect(modeChanged?.payload).toMatchObject({ mode: "normal" });

    unsubscribe();
    await shutdownPromise;
    expect(shutdownExitCode).toBe(0);

    const server2 = await startServer({
      port: 0,
      dataDir: homeDir,
      token,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      afdeskFlags: { headlessHost: true },
      host: { modeFile },
    });
    cleanups.push(() => server2.close());

    const status2 = await fetch(`${server2.url}/api/host/status`, {
      headers: { authorization: `Bearer ${token}` },
    });
    expect(status2.status).toBe(200);
    const body2 = HostStatusResponse.parse(await status2.json());
    expect(body2.mode).toBe("normal");
    expect(body2.canResume).toBe(false);

    const secondResume = await fetch(`${server2.url}/api/host/resume`, {
      method: "POST",
      headers: { authorization: `Bearer ${token}` },
      body: JSON.stringify({}),
    });
    expect(secondResume.status).toBe(409);
  });

  it("keeps boot-hold mode and returns 502 if resumeHelper fails without exiting", async () => {
    const dir = mkDir();
    const homeDir = join(dir, "home");
    const modeFile = writeModeFile(dir, "boot-hold\n");
    const token = "resume-fail-install-token-0123456789";
    let shutdownCalled = false;

    const server = await startServer({
      port: 0,
      dataDir: homeDir,
      token,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      afdeskFlags: { headlessHost: true },
      host: {
        modeFile,
        resumeHelper: async () => {
          throw new Error("hostctl denied");
        },
      },
      onShutdownRequest: () => {
        shutdownCalled = true;
      },
    });
    cleanups.push(() => server.close());

    const res = await fetch(`${server.url}/api/host/resume`, {
      method: "POST",
      headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
      body: JSON.stringify({}),
    });
    expect(res.status).toBe(502);
    expect(await res.json()).toMatchObject({ error: { code: "host_resume_failed" } });
    expect(server.hostMode).toBe("boot-hold");
    expect(shutdownCalled).toBe(false);
  });

  it("enforces actor permissions on GET /api/host/status and POST /api/host/resume (readonly and qa:node -> 403)", async () => {
    let mode: HostMode = "boot-hold";
    const app = new Hono().route(
      "/api/host",
      createHostRoutes({
        getStatus: () => ({
          mode,
          headlessHost: true,
          canResume: mode === "boot-hold",
          instanceId: "inst-acl-test",
        }),
        resume: async () => {
          mode = "normal";
          return { ok: true, mode: "normal", restarting: true };
        },
      }),
    );

    const makeReq = (
      path: string,
      method: "GET" | "POST",
      scope?: "mobile:standard" | "mobile:readonly" | "qa:node" | "desktop:attach",
    ) => {
      const req = new Request(`http://127.0.0.1:4317${path}`, {
        method,
        headers: method === "POST" ? { "content-type": "application/json" } : {},
        body: method === "POST" ? "{}" : undefined,
      });
      if (scope) {
        setRequestMobileSession(req, {
          id: `sess-${scope}`,
          scope,
          boundHost: "host.ts.net",
        });
      }
      return req;
    };

    expect((await app.fetch(makeReq("/api/host/status", "GET", "mobile:readonly"))).status).toBe(
      200,
    );
    expect((await app.fetch(makeReq("/api/host/status", "GET", "qa:node"))).status).toBe(403);

    const roResume = await app.fetch(makeReq("/api/host/resume", "POST", "mobile:readonly"));
    expect(roResume.status).toBe(403);
    expect(await roResume.json()).toMatchObject({ error: { code: "mobile_scope_denied" } });

    const qaResume = await app.fetch(makeReq("/api/host/resume", "POST", "qa:node"));
    expect(qaResume.status).toBe(403);
    expect(await qaResume.json()).toMatchObject({ error: { code: "mobile_scope_denied" } });

    const mobileOwnerResume = await app.fetch(
      makeReq("/api/host/resume", "POST", "mobile:standard"),
    );
    expect(mobileOwnerResume.status).toBe(200);
  });

  it("preserves existing server behavior when headlessHost is false", async () => {
    const dir = mkDir();
    const homeDir = join(dir, "home");
    const token = "non-headless-token-0123456789";

    const server = await startServer({
      port: 0,
      dataDir: homeDir,
      token,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
    });
    cleanups.push(() => server.close());

    const healthRes = await fetch(`${server.url}/api/health`);
    expect(healthRes.status).toBe(200);
    const health = (await healthRes.json()) as HealthResponse;
    expect(health.hostMode).toBe("normal");

    const statusRes = await fetch(`${server.url}/api/host/status`, {
      headers: { authorization: `Bearer ${token}` },
    });
    expect(statusRes.status).toBe(200);
    expect(await statusRes.json()).toMatchObject({
      mode: "normal",
      headlessHost: false,
      canResume: false,
    });
  });
});
