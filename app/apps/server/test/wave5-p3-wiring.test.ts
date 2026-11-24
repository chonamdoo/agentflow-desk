import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afActionChoiceKey, afActionKey } from "@codeden/contracts";
import { Hono } from "hono";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfConflictTracker } from "../src/af/conflict";
import { AfProgressLoop } from "../src/af/progress-loop";
import { type AfBoardAllSnapshot, ProjectionDb, projectionDbPath } from "../src/af/projection-db";
import {
  Projector,
  type ProjectorCall,
  type ProjectorResult,
  type WatchProcess,
} from "../src/af/projector";
import { DEFAULT_AFDESK_FLAGS } from "../src/afdesk-flags";
import { ChannelPairingStore } from "../src/channels/pairing-store";
import { SignedWebhookIngress, signWebhookPayload } from "../src/channels/webhook-ingress";
import {
  ComputerCommitGate,
  computeBrowserTargetBinding,
  createComputerCommitTool,
} from "../src/mcp/tools/computer-commit-gate";
import { channelGatewayRoutes } from "../src/routes/channels";
import { remoteImageRoutes } from "../src/routes/remote-image";
import { errorResponse } from "../src/routes/validate";
import { startServer } from "../src/server";
import { startHarness } from "./support/harness";

const tempDirs: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  vi.useRealTimers();
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

function makeFakeSecret(prefix: string): string {
  return `${prefix}${"A1b2C3d4E5f6G7h8I9j0K1l2M3n4"}`;
}

function makeBoardSnapshot(projectPath: string, runCount = 1): AfBoardAllSnapshot {
  const runs = Array.from({ length: runCount }, (_, i) => ({
    run: `run-${i + 1}`,
    desired: "live" as const,
    intent_pending: false,
    origin: `card:c-${i + 1}`,
    request_id: `req-${i + 1}`,
    attempt: { task: "t1", n: 1 },
    waiting_on: "none",
    scope: { frozen: false, leaves: [] },
    cleanup: { pending: [], recovery: [] },
    lock: { held: false },
    card_state: "IDLE" as const,
    host: "local-host",
    worktree: join(projectPath, `wt-${i + 1}`),
    waiting: {
      kind: "controller" as const,
      since: 1_700_000_000,
      retry_at: null,
      retries: 0,
      argv: ["continue", "--run", `run-${i + 1}`],
    },
  }));
  const cards = runs.map((r, i) => ({
    key: `card:c-${i + 1}`,
    origin: `card:c-${i + 1}`,
    title: `Card ${i + 1}`,
    provider: "claude",
    host: "local-host",
    request_id: `req-${i + 1}`,
    run: r.run,
    card_state: "IDLE" as const,
  }));
  return {
    schema: "af-board/1",
    projects: [
      {
        id: "proj-wave5",
        path: projectPath,
        board: { schema: "af-board/1", cards, runs },
      },
    ],
  };
}

function makeRetroReport() {
  return {
    format: "af-retro/1" as const,
    read_only: true as const,
    run: null,
    runs_analyzed: 2,
    outcomes: {
      done: 1,
      aborted: 1,
      active: 0,
      blocked_events: 0,
      task_failures: 1,
      provider_errors: 0,
    },
    verify: {
      total: 2,
      green: 1,
      failed: 1,
      error: 0,
      unavailable: 0,
      incomplete: 0,
      invalid: 0,
      flaky: 0,
      contract_broken: 0,
      test_first: 0,
      failing_gates: { lint: 1 },
    },
    review: {
      total: 1,
      approve: 1,
      request_changes: 0,
      rework_renders: 0,
      limit_reached: 0,
      unavailable: 0,
      ungrounded_findings: 0,
      partial_or_failed_coverage: 0,
      max_request_changes_per_run: 0,
    },
    cost: {
      calls: 2,
      usd: 0.42,
      known_usd: 0.42,
      usd_missing: 0,
      effort_drift_calls: 0,
      effort_unknown_calls: 0,
      model_drift_calls: 0,
    },
    skills: {
      renders: 1,
      budget_over_renders: 0,
      truncated_renders: 0,
      total_render_bytes: 512,
      total_skill_bytes: 128,
      skipped_skill_events: 0,
      skill_reads: 1,
      full_reads: 1,
      partial_reads: 0,
      duplicate_reads: 0,
      top_read_files: [],
    },
    runs: [
      {
        run: "run-1",
        status: "done" as const,
        composition: "default",
        verify_total: 1,
        verify_failed: 0,
        verify_error: 0,
        verify_unavailable: 0,
        verify_incomplete: 0,
        verify_invalid: 0,
        verify_flaky: 0,
        review_request_changes: 0,
        rework_renders: 0,
        calls: 1,
        known_usd: 0.21,
        usd_missing: 0,
        effort_drift_calls: 0,
        skill_reads: 1,
        duplicate_skill_reads: 0,
        budget_over_renders: 0,
      },
      {
        run: "run-2",
        status: "aborted" as const,
        composition: "default",
        verify_total: 1,
        verify_failed: 1,
        verify_error: 0,
        verify_unavailable: 0,
        verify_incomplete: 0,
        verify_invalid: 0,
        verify_flaky: 0,
        review_request_changes: 0,
        rework_renders: 0,
        calls: 1,
        known_usd: 0.21,
        usd_missing: 0,
        effort_drift_calls: 0,
        skill_reads: 0,
        duplicate_skill_reads: 0,
        budget_over_renders: 0,
      },
    ],
    recommendations: [
      {
        severity: "medium" as const,
        category: "verify",
        code: "verify_lint_drift",
        targetSurface: "gates",
        evidence: "1/2 runs failed lint check",
        action: "Add deterministic pre-commit lint gate",
      },
    ],
  };
}

async function flushMicrotasks(): Promise<void> {
  for (let i = 0; i < 8; i += 1) {
    await Promise.resolve();
  }
}

describe("Wave 5.1–5.3 production wiring", () => {
  it("blocks SSRF destinations in remote-image routes and browser routes", async () => {
    const imgApp = new Hono()
      .onError((error, c) => errorResponse(error, c))
      .route(
        "/",
        remoteImageRoutes({
          fetchImage: async () => ({ contentType: "image/png", body: Buffer.from("ok") }),
        }),
      );

    for (const blockedUrl of [
      "http://169.254.169.254/latest/meta-data/",
      "http://127.0.0.1:8080/a.png",
      "http://localhost:4310/secret.png",
      "http://metadata.google.internal/computeMetadata/v1/",
      "http://192.168.1.10/a.png",
    ]) {
      const res = await imgApp.request("/", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ url: blockedUrl }),
      });
      expect(res.status, blockedUrl).toBe(403);
      expect(await res.json()).toMatchObject({ error: { code: "destination_blocked" } });
    }

    const h = await startHarness();
    try {
      const sessionId = await h.startFakeSession();
      for (const blockedUrl of [
        "http://169.254.169.254/latest/meta-data/",
        "http://metadata.google.internal/",
        "http://10.0.0.5/",
        "http://localhost:4310/",
        "http://127.0.0.1:6768/",
        "file:///etc/passwd",
      ]) {
        const res = await h.api("POST", `/sessions/${sessionId}/browser/navigate`, {
          url: blockedUrl,
        });
        expect(res.status, blockedUrl).toBe(403);
        expect(res.body).toMatchObject({ error: { code: "destination_blocked" } });
      }
      const reservedDevServer = await h.api("POST", `/sessions/${sessionId}/browser/dev-server`, {
        port: 4310,
      });
      expect(reservedDevServer.status).toBe(403);
      expect(reservedDevServer.body).toMatchObject({ error: { code: "destination_blocked" } });
    } finally {
      await h.close();
    }
  });

  it("enforces secret-ingress-guard across sessions, studios, channels, and webhooks", async () => {
    const webhookSecret = "wave5-webhook-signing-secret-32bytes!";
    const acceptedEvents: string[] = [];
    const webhookIngress = new SignedWebhookIngress({
      sources: [{ provider: "github", signingSecrets: [webhookSecret] }],
      onAccepted: (event) => {
        acceptedEvents.push(event.deliveryId);
      },
    });
    const deliveredCodes: string[] = [];
    const dataDir = makeTempDir("wave5-sec-");
    const server = await startServer({
      port: 0,
      dataDir,
      token: "wave5-test-token",
      runner: false,
      secrets: "memory",
      builtinProviders: false,
      checkSetupOnStart: false,
      webhookIngress,
      deliverChannelPairingCode: (delivery) => {
        deliveredCodes.push(delivery.confirmationCode);
      },
    });
    const api = async (
      method: string,
      path: string,
      body?: unknown,
      extraHeaders?: Record<string, string>,
    ) => {
      const res = await fetch(`${server.url}/api${path}`, {
        method,
        headers: {
          authorization: "Bearer wave5-test-token",
          ...(body !== undefined ? { "content-type": "application/json" } : {}),
          ...extraHeaders,
        },
        body:
          body !== undefined ? (typeof body === "string" ? body : JSON.stringify(body)) : undefined,
      });
      return { status: res.status, body: await res.json().catch(() => null) };
    };

    try {
      const secretToken = makeFakeSecret("ghp_");

      const sessionReject = await api("POST", "/sessions", {
        projectId: "proj-wave5",
        provider: "fake",
        input: { text: `Here is my token ${secretToken}` },
      });
      expect(sessionReject.status).toBe(400);
      expect(sessionReject.body).toMatchObject({
        error: {
          code: "plaintext_secret_rejected",
          message: "Use Vault instead of plaintext chat",
        },
      });

      const studioReject = await api("POST", "/studios", {
        name: "Ops Studio",
        category: "research_ops",
        description: `key=${secretToken}`,
      });
      expect(studioReject.status).toBe(400);
      expect(studioReject.body).toMatchObject({
        error: { code: "plaintext_secret_rejected" },
      });

      const reqPair = await api("POST", "/channels/pairings/request", {
        provider: "telegram",
        senderId: "user-42",
        displayName: "Operator",
        requestedScopes: ["board:read"],
      });
      expect(reqPair.status).toBe(201);
      const pairingId = (reqPair.body as { pending: { pairingId: string } }).pending.pairingId;
      expect(deliveredCodes).toHaveLength(1);

      const confirmedWithoutHuman = await api("POST", "/channels/pairings/confirm", {
        pairingId,
        confirmationCode: deliveredCodes[0],
      });
      expect(confirmedWithoutHuman.status).toBe(400);

      const confirmed = await api("POST", "/channels/pairings/confirm", {
        pairingId,
        confirmationCode: deliveredCodes[0],
        confirmedHuman: true,
      });
      expect(confirmed.status).toBe(201);
      const channelToken = (confirmed.body as { token: string }).token;

      const channelReject = await api(
        "POST",
        "/channels/inbound",
        {
          provider: "telegram",
          channelId: "chat-1",
          senderId: "user-42",
          messageId: "msg-secret-1",
          text: `/status ${secretToken}`,
        },
        { "x-channel-token": channelToken },
      );
      expect(channelReject.status).toBe(400);
      expect(channelReject.body).toMatchObject({
        error: { code: "plaintext_secret_rejected" },
      });

      const nowSec = Math.floor(Date.now() / 1_000);
      const secretPayload = JSON.stringify({ action: "opened", note: secretToken });
      const badSig = signWebhookPayload({
        secret: webhookSecret,
        provider: "github",
        timestampSec: nowSec,
        deliveryId: "deliv-secret-1",
        eventType: "issues",
        rawBody: secretPayload,
      });
      const webhookReject = await api("POST", "/webhooks/github", secretPayload, {
        "x-webhook-timestamp": String(nowSec),
        "x-webhook-delivery-id": "deliv-secret-1",
        "x-webhook-event": "issues",
        "x-webhook-signature": badSig,
      });
      expect(webhookReject.status).toBe(400);
      expect(webhookReject.body).toMatchObject({
        error: { code: "plaintext_secret_rejected" },
      });
      expect(acceptedEvents).toHaveLength(0);

      const cleanPayload = JSON.stringify({ action: "opened", issue: 99 });
      const cleanSig = signWebhookPayload({
        secret: webhookSecret,
        provider: "github",
        timestampSec: nowSec,
        deliveryId: "deliv-clean-1",
        eventType: "issues",
        rawBody: cleanPayload,
      });
      const webhookAccept = await api("POST", "/webhooks/github", cleanPayload, {
        "x-webhook-timestamp": String(nowSec),
        "x-webhook-delivery-id": "deliv-clean-1",
        "x-webhook-event": "issues",
        "x-webhook-signature": cleanSig,
      });
      expect(webhookAccept.status).toBe(202);
      expect(acceptedEvents).toEqual(["deliv-clean-1"]);
    } finally {
      await server.close();
    }
  });

  it("mounts studios, usage/breakdown, files/walkthrough, retro/proposals, precheck/power-gate, fail-closed webhooks, and computer_browser_step", async () => {
    const dataDir = makeTempDir("wave5-routes-");
    const repoDir = makeTempDir("wave5-repo-");
    const retroCalls: string[][] = [];
    const server = await startServer({
      port: 0,
      dataDir,
      token: "wave5-routes-token",
      runner: false,
      secrets: "memory",
      builtinProviders: false,
      checkSetupOnStart: false,
      afdeskFlags: { automations: true },
      afInvoker: {
        af: async (call) => {
          if (call.argv[0] === "retro") {
            retroCalls.push(call.argv);
            return {
              code: 0,
              stdout: JSON.stringify(makeRetroReport()),
              stderr: "",
              timedOut: false,
            };
          }
          return { code: 0, stdout: "{}", stderr: "", timedOut: false };
        },
      },
    });
    const api = async (method: string, path: string, body?: unknown) => {
      const res = await fetch(`${server.url}/api${path}`, {
        method,
        headers: {
          authorization: "Bearer wave5-routes-token",
          ...(body !== undefined ? { "content-type": "application/json" } : {}),
        },
        body: body !== undefined ? JSON.stringify(body) : undefined,
      });
      return { status: res.status, body: await res.json().catch(() => null) };
    };

    try {
      expect(
        server.services.tools.list("agent").some((t) => t.name === "computer_browser_step"),
      ).toBe(true);

      const unconfiguredWebhook = await api("POST", "/webhooks/github", { ping: true });
      expect(unconfiguredWebhook.status).toBe(403);
      expect(unconfiguredWebhook.body).toMatchObject({
        error: { code: "webhook_provider_unconfigured" },
      });

      const createdStudio = await api("POST", "/studios", {
        name: "Research Desk",
        category: "research_ops",
        description: "Automated research workflow studio",
      });
      expect(createdStudio.status).toBe(201);
      const listStudios = await api("GET", "/studios");
      expect(listStudios.status).toBe(200);
      expect((listStudios.body as { studios: unknown[] }).studios.length).toBeGreaterThanOrEqual(1);

      const breakdown = await api("POST", "/usage/breakdown", {
        groupBy: "routine",
        events: [
          {
            eventId: "e1",
            sessionId: "s1",
            routineId: "r-poll",
            triggerKind: "polling",
            intervalMs: 60_000,
            outcome: "noop",
            inputTokens: 100,
            outputTokens: 10,
            costUsd: 0.01,
            ts: "2026-11-25T00:00:00.000Z",
          },
          {
            eventId: "e2",
            sessionId: "s2",
            routineId: "r-poll",
            triggerKind: "polling",
            intervalMs: 60_000,
            outcome: "noop",
            inputTokens: 100,
            outputTokens: 10,
            costUsd: 0.01,
            ts: "2026-11-25T00:01:00.000Z",
          },
          {
            eventId: "e3",
            sessionId: "s3",
            routineId: "r-poll",
            triggerKind: "polling",
            intervalMs: 60_000,
            outcome: "noop",
            inputTokens: 100,
            outputTokens: 10,
            costUsd: 0.01,
            ts: "2026-11-25T00:02:00.000Z",
          },
        ],
      });
      expect(breakdown.status).toBe(200);
      expect(
        (breakdown.body as { churnWarnings: Array<{ code: string }> }).churnWarnings[0]?.code,
      ).toBe("polling_churn");

      const walkthrough = await api("POST", "/files/walkthrough", {
        numstat: "10\t2\tapps/server/src/security/ssrf-policy.ts\n",
      });
      expect(walkthrough.status).toBe(200);
      expect(walkthrough.body).toMatchObject({
        schema: "afdesk-diff-walkthrough/1",
        highRiskFiles: ["apps/server/src/security/ssrf-policy.ts"],
      });

      const retroPost = await api("POST", "/af/retro/proposals", {
        projectId: "proj-wave5",
        report: makeRetroReport(),
      });
      expect(retroPost.status).toBe(200);
      expect((retroPost.body as { proposals: unknown[] }).proposals).toHaveLength(1);
      expect(existsSync(join(repoDir, ".agent-flow"))).toBe(false);

      const powerGate = await api("GET", "/automations/power-gate");
      expect(powerGate.status).toBe(200);
      expect(powerGate.body).toMatchObject({ settled: false, fullWake: false });

      const validArgs = await api("POST", "/automations/precheck/validate-args", {
        args: ["--model", "claude-sonnet-4-5", "--effort", "high"],
      });
      expect(validArgs.status).toBe(200);
      expect(validArgs.body).toMatchObject({ ok: true });

      const badArgs = await api("POST", "/automations/precheck/validate-args", {
        args: ["--dangerously-skip-permissions"],
      });
      expect(badArgs.status).toBe(400);
      expect(badArgs.body).toMatchObject({ ok: false });

      const removedPrecheckExec = await api("POST", "/automations/precheck/evaluate", {
        projectId: "proj-wave5",
        command: "/bin/sh",
        args: ["-c", "echo hi"],
      });
      expect(removedPrecheckExec.status).toBe(404);

      const commitCall = await server.services.tools.call(
        "computer_browser_step",
        {
          step: {
            action: "click",
            url: "https://example.com/checkout",
            ref: "e1",
          },
        },
        {
          caller: "mcp",
          role: "agent",
          sessionId: "sess-1",
          projectId: "proj-wave5",
          signal: new AbortController().signal,
        },
      );
      expect(commitCall.isError).toBe(true);
      expect(commitCall.text.length).toBeGreaterThan(0);
      const digest = createHash("sha256").update("ok").digest("hex");
      expect(digest).toHaveLength(64);
      expect(retroCalls).toHaveLength(0);
    } finally {
      await server.close();
    }
  });

  it("projector paginates >1,000-event streams with --cursor and backs off on no-progress exit 1 (M-11)", async () => {
    vi.useFakeTimers();
    const home = makeTempDir("wave5-proj-");
    const db = new ProjectionDb(projectionDbPath(home));
    const snapshot = makeBoardSnapshot(home, 1);

    const watchCalls: ProjectorCall[] = [];
    const streams: Array<{
      emit: (line: string) => void;
      exit: (code: number, stderr?: string) => void;
    }> = [];
    const watchSpawner = (call: ProjectorCall): WatchProcess => {
      watchCalls.push(call);
      let resolveResult!: (res: ProjectorResult) => void;
      const result = new Promise<ProjectorResult>((resolve) => {
        resolveResult = resolve;
      });
      let settled = false;
      streams.push({
        emit: (line) => {
          if (!settled) call.onLine?.(line);
        },
        exit: (code, stderr = "") => {
          if (settled) return;
          settled = true;
          resolveResult({ code, stdout: "", stderr, timedOut: false });
        },
      });
      return {
        result,
        stop: () => {
          if (!settled) {
            settled = true;
            resolveResult({ code: 0, stdout: "", stderr: "", timedOut: false });
          }
        },
      };
    };

    const projector = new Projector({
      db,
      invoke: async (call) =>
        call.argv.includes("--board")
          ? { code: 0, stdout: JSON.stringify(snapshot), stderr: "", timedOut: false }
          : { code: 0, stdout: "{}", stderr: "", timedOut: false },
      watch: watchSpawner,
      cwd: home,
    });

    try {
      await projector.start();
      expect(watchCalls).toHaveLength(1);
      expect(watchCalls[0]?.argv).toEqual(["status", "--all", "--watch", "--events"]);

      streams[0]?.emit('{"seq":1000,"event":"ledger.appended"}');
      streams[0]?.exit(
        1,
        "watch event limit reached — resume with --cursor v1:1000:1000;proj-wave5/run-1=1000",
      );
      await flushMicrotasks();

      expect(watchCalls).toHaveLength(2);
      expect(watchCalls[1]?.argv).toEqual([
        "status",
        "--all",
        "--watch",
        "--events",
        "--cursor",
        "v1:1000:1000;proj-wave5/run-1=1000",
      ]);
      expect(projector.getWatchState().exitOneRestarts).toBe(1);
      expect(projector.getWatchState().consecutiveErrors).toBe(0);

      streams[1]?.emit('{"seq":1500,"event":"ledger.appended"}');
      streams[1]?.exit(
        1,
        "watch event limit reached — resume with --cursor v1:1500:1500;proj-wave5/run-1=1500",
      );
      await flushMicrotasks();
      expect(watchCalls).toHaveLength(3);
      expect(watchCalls[2]?.argv).toContain("v1:1500:1500;proj-wave5/run-1=1500");

      streams[2]?.exit(
        1,
        "watch exited early — resume with --cursor v1:1500:1500;proj-wave5/run-1=1500",
      );
      await flushMicrotasks();
      expect(watchCalls).toHaveLength(3);
      expect(projector.getWatchState().status).toBe("backoff");
      expect(projector.getWatchState().consecutiveErrors).toBe(1);

      await vi.advanceTimersByTimeAsync(1_999);
      await flushMicrotasks();
      expect(watchCalls).toHaveLength(3);

      await vi.advanceTimersByTimeAsync(1);
      await flushMicrotasks();
      expect(watchCalls).toHaveLength(4);

      streams[3]?.exit(2, "error: invalid --cursor token");
      await flushMicrotasks();
      expect(projector.getWatchState().status).toBe("backoff");
      await vi.advanceTimersByTimeAsync(4_000);
      await flushMicrotasks();
      expect(watchCalls).toHaveLength(5);
      expect(watchCalls[4]?.argv).not.toContain("--cursor");
    } finally {
      projector.stop();
      db.close();
    }
  });

  it("caps AfProgressLoop concurrent runs and AfConflictTracker worktree comparisons (F-23)", async () => {
    const dir = makeTempDir("wave5-caps-");
    const db = new ProjectionDb(projectionDbPath(dir));
    for (let i = 1; i <= 6; i += 1) {
      mkdirSync(join(dir, `wt-${i}`), { recursive: true });
    }
    db.applySnapshot(makeBoardSnapshot(dir, 6));

    const resolvers: Array<() => void> = [];
    const loop = new AfProgressLoop(
      {
        db,
        localHostId: "local-host",
        invoker: {
          af: () =>
            new Promise((resolve) => {
              resolvers.push(() => resolve({ code: 0, stdout: "", stderr: "", timedOut: false }));
            }),
        },
      },
      { maxConcurrentRuns: 2 },
    );

    const tick1 = await loop.tick();
    expect(tick1.startedControllerRuns).toHaveLength(2);
    expect(tick1.skippedRuns).toHaveLength(4);
    expect(loop.inFlightCount()).toBe(2);

    while (resolvers.length > 0) resolvers.pop()?.();
    await loop.waitForInFlight();

    const gitCalls: string[] = [];
    const tracker = new AfConflictTracker({
      db,
      maxRunsPerProject: 3,
      maxPairsPerProject: 2,
      exec: async (_cmd, _args, opts) => {
        gitCalls.push(opts?.cwd ?? "");
        return {
          code: 0,
          stdout: "shared.ts\n",
          stderr: "",
          notFound: false,
          timedOut: false,
          path: "/usr/bin/git",
        };
      },
    });
    const overlaps = await tracker.refresh();
    expect(gitCalls).toHaveLength(3);
    expect(overlaps).toHaveLength(2);
    await loop.stop();
    await tracker.stop();
    db.close();
  });

  it("isolates liveTabId per concurrent computer_browser_step call in the same session (B1)", async () => {
    const gate = new ComputerCommitGate();
    const stepA = { action: "click" as const, url: "https://example.com/a", ref: "e1" };
    const stepB = { action: "click" as const, url: "https://example.com/b", ref: "e2" };
    const reqA = gate.requestApproval(stepA, { sessionId: "sess-race" });
    const reqB = gate.requestApproval(stepB, { sessionId: "sess-race" });
    const tokA = gate.approve(reqA.approvalId).approvalToken;
    const tokB = gate.approve(reqB.approvalId).approvalToken;

    let releaseA!: () => void;
    const gateA = new Promise<void>((resolve) => {
      releaseA = resolve;
    });
    const dispatched: Array<{ url: string; liveTabId: string | undefined }> = [];

    const tool = createComputerCommitTool({
      gate,
      ssrf: { resolveAll: async () => [{ address: "93.184.216.34", family: 4 }] },
      readLiveTarget: async ({ step }) => {
        const binding = computeBrowserTargetBinding(step);
        if (step.url.endsWith("/a")) {
          await gateA;
          return { ...binding, tabId: "tab-A" };
        }
        return { ...binding, tabId: "tab-B" };
      },
      dispatchStep: async ({ step, liveTabId }) => {
        dispatched.push({ url: step.url, liveTabId });
        return "ok";
      },
    });

    const ctx = {
      services: {} as never,
      sessionId: "sess-race",
      role: "agent" as const,
      projectId: "proj-wave5",
      caller: "mcp" as const,
      signal: new AbortController().signal,
    };
    const pA = tool.handler({ step: stepA, approvalToken: tokA }, ctx);
    const pB = tool.handler({ step: stepB, approvalToken: tokB }, ctx);
    await pB;
    releaseA();
    await pA;

    expect(dispatched).toHaveLength(2);
    expect(dispatched).toEqual([
      { url: "https://example.com/b", liveTabId: "tab-B" },
      { url: "https://example.com/a", liveTabId: "tab-A" },
    ]);
  });

  it("rotates AfProgressLoop round-robin independently across multiple projects without starvation (B3)", async () => {
    const dir = makeTempDir("wave5-rr-");
    const db = new ProjectionDb(projectionDbPath(dir));
    const snapA = makeBoardSnapshot(join(dir, "a"), 2);
    const snapB = makeBoardSnapshot(join(dir, "b"), 3);
    const projA = snapA.projects[0];
    const projB = snapB.projects[0];
    if (!projA || !projB) throw new Error("expected two project snapshots");
    db.applySnapshot({
      schema: "af-board/1",
      projects: [
        { ...projA, id: "proj-a" },
        { ...projB, id: "proj-b" },
      ],
    });

    const startedOrder: string[] = [];
    const loop = new AfProgressLoop(
      {
        db,
        localHostId: "local-host",
        invoker: {
          af: async () => ({ code: 0, stdout: "", stderr: "", timedOut: false }),
        },
      },
      { maxConcurrentRuns: 1 },
    );

    for (let i = 0; i < 6; i += 1) {
      const res = await loop.tick();
      startedOrder.push(...res.startedControllerRuns);
      await loop.waitForInFlight();
    }

    expect(startedOrder).toHaveLength(6);
    expect(new Set(startedOrder)).toEqual(
      new Set(["proj-a:run-1", "proj-a:run-2", "proj-b:run-1", "proj-b:run-2", "proj-b:run-3"]),
    );
    expect(startedOrder[0]?.startsWith("proj-a:")).toBe(true);
    expect(startedOrder[1]?.startsWith("proj-b:")).toBe(true);
    expect(startedOrder[2]?.startsWith("proj-a:")).toBe(true);
    expect(startedOrder[3]?.startsWith("proj-b:")).toBe(true);

    const canReadSpy = vi
      .spyOn(db, "canReadProjectSnapshot")
      .mockImplementation((id) => id !== "proj-a");
    await loop.tick();
    await loop.waitForInFlight();
    canReadSpy.mockRestore();

    const offsets = (loop as unknown as { roundRobinOffsetByProject: Map<string, number> })
      .roundRobinOffsetByProject;
    expect(offsets.has("proj-a")).toBe(true);
    expect(offsets.has("proj-b")).toBe(true);

    db.applySnapshot({
      schema: "af-board/1",
      projects: [{ ...projA, id: "proj-a" }],
    });
    const unreadableA = vi
      .spyOn(db, "canReadProjectSnapshot")
      .mockImplementation((id) => id !== "proj-a");
    await loop.tick();
    await loop.waitForInFlight();
    unreadableA.mockRestore();
    expect(offsets.has("proj-a")).toBe(true);
    expect(offsets.has("proj-b")).toBe(false);

    await loop.stop();
    db.close();
  });

  it("executes channel approve and decide actions strictly via projected board argv and rejects unready/mismatched actions with 409", async () => {
    const dir = makeTempDir("wave5-chan-act-");
    const wtPath = join(dir, "wt-1");
    mkdirSync(wtPath, { recursive: true });
    const db = new ProjectionDb(projectionDbPath(dir));
    let activeDb: ProjectionDb | null = null;
    const afCalls: Array<{ argv: string[]; kind: string; human?: boolean }> = [];
    const deliveredCodes: string[] = [];

    const approveAction = {
      op: "approve" as const,
      approval_id: "appr-1",
      argv: ["approve", "--run", "run-1", "--id", "appr-1"],
    };
    const decideChoice = {
      label: "Proceed",
      value: "1",
      argv: [
        "decision",
        "answer",
        "--worktree",
        wtPath,
        "--run",
        "run-1",
        "--option",
        "1",
        "--if-unanswered",
        "--",
        "dec-1",
      ],
    };
    const decideAction = {
      op: "decide" as const,
      decision: "dec-1",
      choices: [decideChoice],
    };

    const app = new Hono()
      .onError((error, c) => errorResponse(error, c))
      .route(
        "/",
        channelGatewayRoutes({
          pairingStore: new ChannelPairingStore(),
          flags: DEFAULT_AFDESK_FLAGS,
          getProjectionDb: () => activeDb,
          resolveProjectPath: async (projectId) => (projectId === "proj-wave5" ? dir : undefined),
          af: async (call) => {
            afCalls.push({ argv: [...call.argv], kind: call.kind, human: call.human });
            return { code: 0, stdout: "", stderr: "", timedOut: false };
          },
          deliverPairingCode: (delivery) => {
            deliveredCodes.push(delivery.confirmationCode);
          },
        }),
      );

    try {
      const pairReq = await app.request("/pairings/request", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          provider: "telegram",
          senderId: "op-1",
          displayName: "Operator",
          requestedScopes: ["board:read", "action:approve"],
        }),
      });
      expect(pairReq.status).toBe(201);
      const pairingId = ((await pairReq.json()) as { pending: { pairingId: string } }).pending
        .pairingId;

      const localEnv = { incoming: { socket: { remoteAddress: "127.0.0.1" } } };
      const confirmReq = await app.request(
        "/pairings/confirm",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            pairingId,
            confirmationCode: deliveredCodes[0],
            confirmedHuman: true,
          }),
        },
        localEnv,
      );
      expect(confirmReq.status).toBe(201);
      const confirmed = (await confirmReq.json()) as { token: string; record: { id: string } };

      const issueTicket = async (payload: Record<string, unknown>) => {
        const res = await app.request(
          "/tickets",
          {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({
              project: "proj-wave5",
              run: "run-1",
              recordId: confirmed.record.id,
              provider: "telegram",
              channelId: "chat-1",
              ...payload,
            }),
          },
          localEnv,
        );
        expect(res.status).toBe(201);
        return ((await res.json()) as { ticket: { actionId: string } }).ticket.actionId;
      };

      const sendApprove = async (messageId: string, actionId: string) =>
        app.request("/inbound", {
          method: "POST",
          headers: {
            "content-type": "application/json",
            host: "127.0.0.1:4310",
            "x-channel-token": confirmed.token,
          },
          body: JSON.stringify({
            provider: "telegram",
            channelId: "chat-1",
            senderId: "op-1",
            messageId,
            text: `/approve ${actionId}`,
          }),
        });

      const unreadyId = await issueTicket({
        op: "approve",
        actionKey: afActionKey(approveAction),
      });
      const unreadyRes = await sendApprove("msg-unready", unreadyId);
      expect(unreadyRes.status).toBe(409);
      expect(await unreadyRes.json()).toMatchObject({ error: { code: "action_unavailable" } });
      expect(afCalls).toHaveLength(0);

      const snapshot = makeBoardSnapshot(dir, 1);
      const firstProj = snapshot.projects[0];
      const firstRun = firstProj?.board.runs[0];
      if (!firstProj || !firstRun) throw new Error("expected snapshot run");
      db.applySnapshot({
        ...snapshot,
        projects: [
          {
            ...firstProj,
            board: {
              ...firstProj.board,
              runs: [
                {
                  ...firstRun,
                  actions: [approveAction, decideAction],
                },
              ],
            },
          },
        ],
      });
      activeDb = db;

      const mismatchId = await issueTicket({
        op: "approve",
        actionKey: "approve:wrong-key",
      });
      const mismatchRes = await sendApprove("msg-mismatch", mismatchId);
      expect(mismatchRes.status).toBe(409);
      expect(await mismatchRes.json()).toMatchObject({ error: { code: "action_unavailable" } });
      expect(afCalls).toHaveLength(0);

      const validApproveId = await issueTicket({
        op: "approve",
        actionKey: afActionKey(approveAction),
      });
      const approveRes = await sendApprove("msg-approve", validApproveId);
      expect(approveRes.status).toBe(200);
      expect(afCalls).toHaveLength(1);
      expect(afCalls[0]).toEqual({
        argv: ["approve", "--run", "run-1", "--id", "appr-1"],
        kind: "write",
        human: false,
      });

      const validDecideId = await issueTicket({
        op: "decide",
        actionKey: afActionKey(decideAction),
        choiceIndex: 0,
        choiceKey: afActionChoiceKey(decideChoice),
      });
      const decideRes = await sendApprove("msg-decide", validDecideId);
      expect(decideRes.status).toBe(200);
      expect(afCalls).toHaveLength(2);
      expect(afCalls[1]).toEqual({
        argv: decideChoice.argv,
        kind: "write",
        human: false,
      });
    } finally {
      db.close();
    }
  });
});
