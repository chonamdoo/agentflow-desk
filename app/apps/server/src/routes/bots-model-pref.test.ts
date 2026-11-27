import { createHash } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { BotStore } from "../bots/core/bot-store";
import { createBotPlatformWiring } from "../bots/p45-wiring/adapters";
import {
  type BotModelExecutor,
  type BotModelExecutionRequest,
  executeBotRunLive,
} from "../bots/runtime/bot-live-run";
import { openDatabase } from "../db/client";
import { runnerPort, singleRunner } from "../services/runner-port";
import { resolveBotRouteActor } from "./api";
import { createBotsRoutes } from "./bots";

const tempDirs: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

const LOOPBACK_ENV = { incoming: { socket: { remoteAddress: "127.0.0.1" } } };

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("bot model & harness preference persistence and live execution", () => {
  it("persists agentHarness and model via PATCH and forwards them on executeBotRunLive unless expectedBinding is set", async () => {
    const homeDir = makeTempDir("afdesk-bot-model-pref-");
    const opened = openDatabase(":memory:");
    const db = opened.client;
    try {
      const botPlatform = createBotPlatformWiring({
        db,
        homeDir,
        afInvoker: async () => ({ code: 0, stdout: "{}", stderr: "" }),
        resolveRepoPath: () => homeDir,
        runners: singleRunner(runnerPort(() => undefined)),
      });
      const routes = createBotsRoutes({
        db,
        botPlatform,
        resolveActor: resolveBotRouteActor,
      });
      const botStore = new BotStore(db, { skipSchemaInit: true });
      const created = botStore.createBot({
        botId: "bot-pref-1",
        slug: "bot-pref-1",
        displayName: "Model Pref Bot",
        kind: "specialist",
        role: "research",
        soulSha256: sha256Hex("soul-pref-1"),
        autonomyLevel: 1,
        execTier: 1,
      });

      const patchRes = await routes.request(
        `/${created.bot.botId}`,
        {
          method: "PATCH",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ agentHarness: "claude", model: "opus" }),
        },
        LOOPBACK_ENV,
      );
      expect(patchRes.status).toBe(200);
      const patchedBody = (await patchRes.json()) as {
        bot: { providerPreference: { harness: string; model: string | null } | null };
      };
      expect(patchedBody.bot.providerPreference).toEqual({
        harness: "claude",
        model: "opus",
      });

      const capturedRequests: BotModelExecutionRequest[] = [];
      const executor: BotModelExecutor = {
        execute: async (req) => {
          capturedRequests.push(req);
          return JSON.stringify({
            title: "Model Pref Output",
            summary: "Completed run with preferred model",
            citations: [{ sourceSha256: sha256Hex("pref-src"), quote: "ok" }],
          });
        },
      };

      const runWithoutExpected = await executeBotRunLive({
        db,
        botId: created.bot.botId,
        prompt: "Summarize workspace status cleanly",
        actorId: "owner-1",
        modelExecutor: executor,
      });
      expect(runWithoutExpected.ok).toBe(true);
      expect(capturedRequests).toHaveLength(1);
      expect(capturedRequests[0]?.preferredHarness).toBe("claude");
      expect(capturedRequests[0]?.preferredModel).toBe("opus");

      const runWithExpected = await executeBotRunLive({
        db,
        botId: created.bot.botId,
        prompt: "Honor explicit expectedBinding over preference",
        actorId: "owner-1",
        expectedBinding: { providerId: "codex", harness: "codex", model: "gpt-5.4" },
        modelExecutor: executor,
      });
      expect(runWithExpected.ok).toBe(true);
      expect(capturedRequests).toHaveLength(2);
      expect(capturedRequests[1]?.preferredHarness).toBeUndefined();
      expect(capturedRequests[1]?.preferredModel).toBeUndefined();
      expect(capturedRequests[1]?.expectedBinding).toEqual({
        providerId: "codex",
        harness: "codex",
        model: "gpt-5.4",
      });

      const clearRes = await routes.request(
        `/${created.bot.botId}`,
        {
          method: "PATCH",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ agentHarness: null, model: null }),
        },
        LOOPBACK_ENV,
      );
      expect(clearRes.status).toBe(200);
      const clearedBody = (await clearRes.json()) as {
        bot: { providerPreference: { harness: string; model: string | null } | null };
      };
      expect(clearedBody.bot.providerPreference).toBeNull();
    } finally {
      opened.close();
    }
  });
});
