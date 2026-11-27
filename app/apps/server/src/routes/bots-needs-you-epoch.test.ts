import { createHash } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { BotStore } from "../bots/core/bot-store";
import { createBotPlatformWiring } from "../bots/p45-wiring/adapters";
import { BotRunRuntime, computeNeedsYouResumePayloadSha256 } from "../bots/runtime/run-fsm";
import { openDatabase } from "../db/client";
import { EventStore } from "../events/store";
import { createBotRealtimeBroadcaster } from "../realtime/bot-events";
import { runnerPort, singleRunner } from "../services/runner-port";
import { resolveBotRouteActor } from "./api";
import { createBotsRoutes } from "./bots";

const tempDirs: string[] = [];
const LOOPBACK_ENV = { incoming: { socket: { remoteAddress: "127.0.0.1" } } };

function makeTempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "afdesk-bots-epoch-"));
  tempDirs.push(dir);
  return dir;
}

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function createHarness() {
  const homeDir = makeTempDir();
  const opened = openDatabase(":memory:");
  const db = opened.client;
  const botPlatform = createBotPlatformWiring({
    db,
    homeDir,
    afInvoker: async () => ({ code: 0, stdout: "{}", stderr: "" }),
    resolveRepoPath: () => homeDir,
    runners: singleRunner(runnerPort(() => undefined)),
  });
  const broadcaster = createBotRealtimeBroadcaster({
    hub: { broadcastBotEvent: () => undefined },
    store: new EventStore(opened.db),
  });
  const routes = createBotsRoutes({
    db,
    botPlatform,
    broadcaster,
    resolveActor: resolveBotRouteActor,
  });
  return { db, routes, close: () => opened.close() };
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("NEEDS_YOU policy epoch consistency", () => {
  it("excludes stale-epoch NEEDS_YOU runs from GET /approvals and allows cancel even when bot epoch advanced", async () => {
    const h = createHarness();
    try {
      const botStore = new BotStore(h.db, { skipSchemaInit: true });
      const created = botStore.createBot({
        botId: "bot-epoch-1",
        slug: "bot-epoch-1",
        displayName: "Epoch Test Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-epoch-1"),
        autonomyLevel: 1,
        execTier: 1,
      });

      const runtime = new BotRunRuntime(h.db, {
        vault: { get: () => null },
        skipSchemaInit: true,
        approvalConsumer: { consume: () => ({ consumed: false, reason: "test" }) },
      });
      const run = runtime.createRun({
        runId: "run-epoch-1",
        botId: created.bot.botId,
        domain: "inbox",
        chainId: "chain-epoch-1",
        rootPrincipal: "owner",
        taint: false,
        authorityCeiling: 1,
        policyEpoch: 1,
      });
      runtime.transitionRun(run.runId, "RUNNING");
      const needsYouRun = runtime.transitionRun(run.runId, "NEEDS_YOU", {
        reasonCode: "missing_info",
      });
      expect(needsYouRun.policyEpoch).toBe(1);

      const approvalsBefore = await h.routes.request("/approvals", undefined, LOOPBACK_ENV);
      expect(approvalsBefore.status).toBe(200);
      const beforeJson = (await approvalsBefore.json()) as {
        cards: Array<{ runId?: string; policyEpoch: number }>;
      };
      expect(beforeJson.cards.some((c) => c.runId === run.runId)).toBe(true);

      h.db.prepare("UPDATE bots SET policy_epoch = 2 WHERE bot_id = ?").run(created.bot.botId);

      const approvalsAfterMismatch = await h.routes.request("/approvals", undefined, LOOPBACK_ENV);
      expect(approvalsAfterMismatch.status).toBe(200);
      const mismatchJson = (await approvalsAfterMismatch.json()) as {
        cards: Array<{ runId?: string }>;
      };
      expect(mismatchJson.cards.some((c) => c.runId === run.runId)).toBe(false);

      const payloadSha256 = computeNeedsYouResumePayloadSha256({
        runId: needsYouRun.runId,
        to: "RUNNING",
        lastEventSeq: needsYouRun.lastEventSeq,
        lastEventSha256: needsYouRun.lastEventSha256,
      });

      const resumeRes = await h.routes.request(
        "/tickets/dispatch",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            kind: "answer",
            cardId: `needs_you:${needsYouRun.runId}`,
            approvalId: `needs_you:${needsYouRun.runId}`,
            botId: created.bot.botId,
            runId: needsYouRun.runId,
            selectedOption: "continue",
            payloadSha256,
            policyEpoch: 1,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(resumeRes.status).toBe(409);

      const cancelRes = await h.routes.request(
        "/tickets/dispatch",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            kind: "answer",
            cardId: `needs_you:${needsYouRun.runId}`,
            approvalId: `needs_you:${needsYouRun.runId}`,
            botId: created.bot.botId,
            runId: needsYouRun.runId,
            selectedOption: "cancel",
            payloadSha256,
            policyEpoch: 1,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(cancelRes.status).toBe(200);
      const cancelJson = (await cancelRes.json()) as { nextState: string };
      expect(cancelJson.nextState).toBe("CANCELLED");
    } finally {
      h.close();
    }
  });

  it("cancels superseded NEEDS_YOU runs when PATCH /:botId bumps policy epoch", async () => {
    const h = createHarness();
    try {
      const botStore = new BotStore(h.db, { skipSchemaInit: true });
      const created = botStore.createBot({
        botId: "bot-epoch-2",
        slug: "bot-epoch-2",
        displayName: "Epoch Bump Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-epoch-2"),
        autonomyLevel: 0,
        execTier: 1,
      });

      const runtime = new BotRunRuntime(h.db, {
        vault: { get: () => null },
        skipSchemaInit: true,
        approvalConsumer: { consume: () => ({ consumed: false, reason: "test" }) },
      });
      const run = runtime.createRun({
        runId: "run-epoch-2",
        botId: created.bot.botId,
        domain: "inbox",
        chainId: "chain-epoch-2",
        rootPrincipal: "owner",
        taint: false,
        authorityCeiling: 1,
        policyEpoch: 1,
      });
      runtime.transitionRun(run.runId, "RUNNING");
      runtime.transitionRun(run.runId, "NEEDS_YOU", { reasonCode: "missing_info" });

      const patchRes = await h.routes.request(
        `/${created.bot.botId}`,
        {
          method: "PATCH",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ autonomyLevel: 2 }),
        },
        LOOPBACK_ENV,
      );
      expect(patchRes.status).toBe(200);

      const updatedRow = h.db
        .prepare("SELECT state FROM bot_runs WHERE run_id = ?")
        .get(run.runId) as { readonly state: string };
      expect(updatedRow.state).toBe("CANCELLED");
    } finally {
      h.close();
    }
  });
});
